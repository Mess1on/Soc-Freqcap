// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0
//! Per-policy trial decisions only. The coordinator owns writes and restoration.
use crate::{config::Config, daemon::Input, read_small, Paths};
use sf_device::Policy;
use std::fmt::Write;

const HOLD_MS: i64 = 3000;
pub(crate) const LOW_PCT: u32 = 30;
type Stat = [Option<[u64; 8]>; 16];

fn parse(text: &str) -> Option<Stat> {
    let mut cpus = [None; 16];
    for line in text.lines() {
        let mut fields = line.split_ascii_whitespace();
        let Some(id) = fields
            .next()
            .and_then(|s| s.strip_prefix("cpu"))
            .and_then(|s| s.parse::<usize>().ok())
        else {
            continue;
        };
        let Some(row) = cpus.get_mut(id) else {
            continue;
        };
        // guest and guest_nice are already included in user and nice.
        let mut ticks = [0; 8];
        let mut n = 0;
        for (i, field) in fields.take(8).enumerate() {
            ticks[i] = field.parse().ok()?;
            n += 1;
        }
        if n < 4 || row.replace(ticks).is_some() {
            return None;
        }
    }
    cpus.iter().any(Option::is_some).then_some(cpus)
}

fn load(old: &Stat, new: &Stat, mut mask: u32, average: bool) -> Option<u32> {
    let count = mask.count_ones();
    let (mut sum, mut peak) = (0u32, 0u32);
    // A missing or reset member cannot be treated as an idle CPU.
    while mask != 0 {
        let id = mask.trailing_zeros() as usize;
        mask &= mask - 1;
        let a = old.get(id)?.as_ref()?;
        let b = new[id].as_ref()?;
        let (mut busy, mut total) = (0u128, 0u128);
        for i in 0..8 {
            let delta = u128::from(b[i].checked_sub(a[i])?);
            total += delta;
            if i != 3 && i != 4 {
                busy += delta;
            } // idle and iowait
        }
        let pct = (busy * 100).checked_div(total)? as u32;
        sum += pct;
        peak = peak.max(pct);
    }
    if average {
        sum.checked_div(count)
    } else {
        (count > 0).then_some(peak)
    }
}

fn read_stat(p: &Paths) -> Option<Stat> {
    let bytes = read_small(&p.root.join("proc/stat"), 1024 * 1024).ok()?;
    parse(std::str::from_utf8(&bytes).ok()?)
}

// A short differential complements PSI (queueing) and the slower smart FSM.
// A missing or reset member vetoes the extra step, even if its peers are idle.
#[derive(Default)]
pub(crate) struct QuietLoad {
    previous: Option<(i64, u32, Stat)>,
    peaks: Option<(Stat, Stat)>,
}

impl QuietLoad {
    pub(crate) fn clear(&mut self) { self.previous = None; self.peaks = None; }

    /// Fresh peak for any policy mask from the last accepted differential.
    pub(crate) fn peak(&self, mask: u32) -> Option<u32> {
        let (old, new) = self.peaks?;
        load(&old, &new, mask, false)
    }

    pub(crate) fn check(&mut self, p: &Paths, now: i64, mask: u32) -> Result<(), &'static str> {
        if now <= 0 || mask == 0 { self.clear(); return Err("load_unknown"); }
        let Some(stat) = read_stat(p) else { self.clear(); return Err("load_unknown"); };
        // Do not silently exclude an online CPU if related_cpus was incomplete.
        let covered = stat.iter().enumerate().all(|(i, v)| v.is_some() == (mask & (1 << i) != 0));
        if !covered { self.clear(); return Err("load_unknown"); }
        let (at, old_mask, old) = self.previous.replace((now, mask, stat)).ok_or("warmup")?;
        if old_mask != mask || !(100..=1500).contains(&now.saturating_sub(at)) {
            self.peaks = None;
            return Err("warmup");
        }
        if load(&old, &stat, mask, false).is_none() {
            self.peaks = None;
            return Err("load_unknown");
        }
        self.peaks = Some((old, stat));
        Ok(())
    }
}

// Both the high-frequency test and the one-step budget use the original cap.
pub(crate) fn step(p: &Policy, base: i64, min: i64, cur: i64) -> Result<i64, &'static str> {
    if base <= 0 || base > p.hw_max || !p.frequencies.contains(&base) {
        return Err("invalid_base");
    }
    let high = base - base / 10;
    if !(high..=p.hw_max).contains(&cur) {
        return Err("frequency");
    }
    let next = p.snap(base - 1).filter(|&v| v >= high).ok_or("no_step")?;
    if min <= 0 || min < p.hw_min || next <= min {
        return Err("floor");
    }
    Ok(next)
}

#[derive(Default, Clone, Copy)]
struct Window {
    members: u32,
    online: u32,
    base: i64,
    low_ms: i64,
    high_samples: u8,
    peak: Option<u32>,
    baseline: u32,
    target: i64,
    deadline: i64,
    retry_at: i64,
    setbacks: u8,
}

impl Window {
    fn reset_samples(&mut self) {
        self.low_ms = 0;
        self.high_samples = 0;
        self.base = 0;
    }

    fn stop(&mut self, now: i64, pressure: bool) {
        self.reset_samples();
        if self.deadline == 0 {
            return;
        }
        self.setbacks = if pressure {
            (self.setbacks + 1).min(4)
        } else {
            self.setbacks.saturating_sub(1)
        };
        self.retry_at = now.saturating_add(3000 << self.setbacks);
        self.deadline = 0;
        self.target = 0;
    }
}

#[derive(Default)]
pub(crate) struct Limiter {
    prev: Stat,
    total_us: Option<i64>,
    at: i64,
    app: Option<String>,
    mode: i32,
    windows: [Window; 16],
    proposed: bool,
    confirmed: bool,
    why: Option<&'static str>,
}

// Sample.wait is FSM dwell, not PSI. The adaptation-only stall is in ms/s.
fn some_total(text: &str) -> Option<i64> {
    let mut fields = text
        .lines()
        .next()?
        .strip_prefix("some ")?
        .split_ascii_whitespace()
        .filter_map(|v| v.strip_prefix("total="));
    let value = fields.next()?;
    if fields.next().is_some() || !value.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    value.parse().ok()
}

pub(crate) fn wait_pct(before: i64, after: i64, dt: i64) -> Option<i64> {
    if before < 0 || after < before || !(100..=2500).contains(&dt) {
        return None;
    }
    let delta = after - before;
    if delta > dt * 1100 {
        return None;
    }
    Some((delta / (dt * 10)).min(100))
}

impl Limiter {
    pub(crate) fn sample(&mut self, p: &Paths, cfg: &Config, input: &Input, policies: &[Policy]) {
        let s = &input.sample;
        if s.charging || !matches!(s.stat_power, "on" | "sensor") {
            let why = if s.charging {
                "charging"
            } else if s.stat_power == "plugged" {
                "plugged"
            } else {
                "power_unknown"
            };
            self.lost(input.now, why);
            return;
        }
        let total = read_small(&p.root.join("proc/pressure/cpu"), 1024)
            .ok()
            .and_then(|v| some_total(std::str::from_utf8(&v).ok()?));
        let Some(total) = total else {
            self.lost(input.now, "pressure");
            return;
        };
        let Some(stat) = read_stat(p) else {
            self.lost(input.now, "sample_lost");
            return;
        };
        let mode = cfg.fields.number("LIMITER_SAMPLE", 1, 3, 3);
        self.observe(stat, input, mode, policies, total);
    }

    pub(crate) fn interrupt(&mut self, now:i64) {self.lost(now,"guard");}
    pub(crate) fn reject(&mut self, index:usize,now:i64) {
        self.windows[index].stop(now,true);
        self.proposed=false;
        self.why=Some("veto");
    }
    fn lost(&mut self, now: i64, why: &'static str) {
        for w in &mut self.windows {
            w.stop(now, true);
            w.peak = None;
        }
        self.at = now;
        self.mode = 0;
        self.total_us = None;
        self.proposed = false;
        self.confirmed = false;
        self.why = Some(why);
    }

    fn observe(&mut self, stat: Stat, input: &Input, mode: i32, policies: &[Policy], total: i64) {
        let now = input.now;
        let dt = now.saturating_sub(self.at);
        let wait = self.total_us.and_then(|old| wait_pct(old, total, dt));
        let fresh = self.mode == mode && self.app == input.package && (100..=1500).contains(&dt);
        let pressure = !(0..5).contains(&input.sample.psi_pct) || !matches!(wait, Some(0..=4));
        self.proposed = false;
        self.confirmed = false;
        self.why = Some(if !fresh {
            "warmup"
        } else if pressure {
            "pressure"
        } else {
            "sample_lost"
        });
        // Linux emits per-CPU stat rows only for online CPUs. Never average in
        // offline siblings or credit a delta across a hotplug transition.
        let mut online = 0u32;
        for (id, row) in stat.iter().enumerate() {
            if row.is_some() {
                online |= 1 << id;
            }
        }
        for (id, w) in self.windows.iter_mut().enumerate() {
            w.peak = None;
            let Some(p) = policies.iter().find(|p| p.id as usize == id) else {
                w.stop(now, true);
                w.members = 0;
                continue;
            };
            let mask = p.members & online;
            let same = w.members == p.members && w.online == mask;
            w.members = p.members;
            w.online = mask;
            if !fresh || !same || pressure {
                w.stop(now, true);
                continue;
            }
            let Some(peak) = load(&self.prev, &stat, mask, false) else {
                w.stop(now, true);
                continue;
            };
            if w.deadline != 0 {
                let rebound = peak >= 55 || (peak >= 35 && peak >= w.baseline + 15);
                if rebound || now >= w.deadline {
                    w.stop(now, rebound);
                    self.why = Some(if rebound { "busy" } else { "trial_expired" });
                    continue;
                }
            } else {
                if now < w.retry_at {
                    self.why = Some("backoff");
                    continue;
                }
                let pct = if mode == 1 {
                    load(&self.prev, &stat, mask, true).unwrap_or(100)
                } else {
                    peak
                };
                if peak >= 35 || pct >= LOW_PCT {
                    w.reset_samples();
                    self.why = Some("busy");
                    continue;
                }
                if w.base > 0 {
                    w.low_ms = (w.low_ms + dt).min(HOLD_MS);
                }
                self.why = Some("warmup");
            }
            w.peak = Some(peak);
        }
        self.prev = stat;
        self.total_us = Some(total);
        self.at = now;
        self.mode = mode;
        if self.app != input.package {
            self.app.clone_from(&input.package);
        }
    }

    pub(crate) fn target(
        &mut self,
        policy: &Policy,
        base: i64,
        min: i64,
        cur: i64,
        live_max: i64,
    ) -> Option<i64> {
        let w = self.windows.get_mut(policy.id as usize)?;
        if w.members != policy.members || self.at < w.retry_at {
            return None;
        }
        if w.deadline != 0 {
            if w.base != base
                || live_max != w.target
                || cur > live_max
                || step(policy, base, min, cur) != Ok(w.target)
            {
                w.stop(self.at, true);
                self.why = Some("readback");
                return None;
            }
            self.confirmed = true;
            return Some(w.target);
        }
        // A restored base must actually be visible before crediting quiet time.
        if base <= 0 || live_max != base {
            w.reset_samples();
            self.why = Some("readback");
            return None;
        }
        if w.base != base {
            w.reset_samples();
            w.base = base;
        }
        let peak = w.peak.take()?;
        let next = match step(policy, base, min, cur) {
            Ok(next) if cur <= base && cur > next => next,
            result => {
                w.high_samples = 0;
                self.why = Some(result.err().unwrap_or("frequency"));
                return None;
            }
        };
        w.high_samples = (w.high_samples + 1).min(2);
        if w.low_ms < HOLD_MS || w.high_samples < 2 {
            return None;
        }
        w.deadline = self.at.saturating_add(6000);
        w.baseline = peak;
        w.target = next;
        self.proposed = true;
        Some(next)
    }

    pub(crate) fn status(&self, out: &mut String) {
        // sf-events observes frequency events, not reliable hardware cycle counts.
        let src = match self.mode {
            1 => "cluster",
            2 => "busiest",
            3 => "busiest_fallback",
            _ => "none",
        };
        let why = if self.confirmed {
            "matched"
        } else if self.proposed {
            "proposed"
        } else {
            self.why.unwrap_or("off")
        };
        let _ = writeln!(
            out,
            "lim={}\nlmsrc={src}\nlmwhy={why}",
            u8::from(self.confirmed)
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cluster_vs_busiest_excludes_iowait_and_guest() {
        let a = parse("cpu0 40 0 0 50 10\ncpu1 10 0 0 90").unwrap();
        let b = parse("cpu0 80 0 0 90 30 0 0 0 40\ncpu1 10 0 0 190").unwrap();
        assert_eq!(load(&a, &b, 3, true), Some(20));
        assert_eq!(load(&a, &b, 3, false), Some(40));
        assert_eq!(load(&a, &b, 7, true), None);
        assert_eq!(load(&b, &a, 3, false), None);
    }

    fn policy() -> Policy {
        Policy {
            id: 0,
            members: 1,
            tier: 0,
            hw_min: 500_000,
            hw_max: 2_000_000,
            frequencies: vec![500_000, 1_700_000, 1_800_000, 2_000_000],
            opps: String::new(),
            boost: vec![],
        }
    }

    #[test]
    fn sustained_low_load_one_step_then_withdraw() {
        let p = policy();
        let mut l = Limiter::default();
        for (i, busy) in [10usize, 20, 30, 40, 50, 140].into_iter().enumerate() {
            let mut input = Input {
                now: i as i64 * 1000,
                ..Input::default()
            };
            let stat = parse(&format!("cpu0 {busy} 0 0 {}", (i + 1) * 100 - busy)).unwrap();
            input.sample.psi_pct = 0;
            l.observe(stat, &input, 3, std::slice::from_ref(&p), 0);
            let cur = if i < 4 { 2_000_000 } else { 1_800_000 };
            assert_eq!(
                l.target(&p, 2_000_000, p.hw_min, cur, cur),
                (3..=4).contains(&i).then_some(1_800_000)
            );
        }
        assert_eq!(l.windows[0].retry_at, 11_000);
        l.lost(6000, "sample_lost");
        assert_eq!(l.windows[0].retry_at, 11_000);
        assert_eq!(step(&p, 2_000_000, 1_800_000, 2_000_000), Err("floor"));
        assert_eq!(step(&p, 2_000_000, p.hw_min, 1_700_000), Err("frequency"));
        assert_eq!(step(&p, 1_700_000, p.hw_min, 1_700_000), Err("no_step"));
    }

    #[test]
    fn short_wait_never_uses_full_or_fsm() {
        assert_eq!(some_total("some avg10=0.00\nfull total=100"), None);
        assert_eq!(wait_pct(10, 17510, 350), Some(5));
        assert_eq!(wait_pct(10, 9, 350), None);
        assert_eq!(wait_pct(0, 500000, 350), None);
    }

    #[test]
    fn cluster_peak_veto_and_fresh_base_after_expiry() {
        let mut p = policy();
        p.members = 7; // cpu2 offline
        let mut l = Limiter::default();
        let mut input = Input::default();
        input.sample.psi_pct = 0;
        let mut busy = 0;
        for i in 0..=19 {
            input.now = i * 1000;
            busy += if i == 3 { 40 } else { 10 };
            let total = (i + 1) * 100;
            let stat = parse(&format!(
                "cpu0 {busy} 0 0 {}\ncpu1 0 0 0 {total}",
                total - busy
            ))
            .unwrap();
            l.observe(stat, &input, 1, std::slice::from_ref(&p), 0);
            let live = if (7..=15).contains(&i) {
                1_800_000
            } else {
                p.hw_max
            };
            let want = (6..12).contains(&i) || i == 19;
            assert_eq!(
                l.target(&p, p.hw_max, p.hw_min, live, live),
                want.then_some(1_800_000),
                "tick {i}"
            );
            if i == 6 {
                assert!(!l.confirmed);
            }
        }
        l.lost(20_000, "sample_lost");
        assert_eq!(l.windows[0].retry_at, 26_000);
    }
}
