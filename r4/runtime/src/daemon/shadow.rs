// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0
//! Observation only. Consumes existing receipts and never returns a target
//! to the controller. A candidate is not a write, a lease, or saved energy.
use super::{receipt::Cpu, Input};
use crate::{
    limiter::{step, wait_pct, QuietLoad},
    Paths,
};
use sf_device::Policy;
use std::fmt::Write;

#[derive(Clone, Copy, Default, PartialEq, Eq)]
struct Key {
    members: u32,
    base: i64,
    min: i64,
    next: i64,
    peak: i64,
}
#[derive(Default, Clone, Copy)]
struct Track {
    key: Key,
    since: i64,
    n: u8,
    last: i64,
}
#[derive(Default, Clone, Copy)]
struct Watch {
    id: usize,
    key: Key,
    start: i64,
    load: u32,
}
// Lives only in daemon memory. Never carries a policy id, package name,
// load history or a proposed cap between sessions. Counters are not authority.
#[derive(Default)]
struct Totals {
    attempts:u64, steady:u64, rebound:u64, interrupted:u64,
    unowned:u64, no_step:u64, low:u64, frames:u64,
}
#[derive(Default)]
pub(super) struct Shadow {
    totals:Totals,
    track: [Track; 16],
    quiet: QuietLoad,
    since: i64,
    last: i64,
    last_check: i64,
    previous_psi: Option<i64>,
    watching: Option<Watch>,
    status: &'static str,
    hold_until: i64,
    attempts: u32,
    rebound: u32,
    steady: u32,
    streak: u8,
}
impl Shadow {
    pub(super) fn reset(&mut self) {
        self.clear("guard");
        *self=Self{totals:std::mem::take(&mut self.totals),..Self::default()};
    }
    fn clear(&mut self, why: &'static str) {
        self.track.fill(Track::default());
        if self.watching.take().is_some(){
            self.totals.interrupted=self.totals.interrupted.saturating_add(1);
        }
        self.status = why;
        self.last_check = 0;
        self.previous_psi = None;
        self.quiet.clear();
    }
    fn finish(&mut self, now: i64, busy: bool) {
        self.watching=None;
        if busy {
            self.totals.rebound=self.totals.rebound.saturating_add(1);
            self.rebound = self.rebound.saturating_add(1);
            self.streak = (self.streak + 1).min(3);
        } else {
            self.totals.steady=self.totals.steady.saturating_add(1);
            self.steady = self.steady.saturating_add(1);
            self.streak = 0;
        }
        self.hold_until = now.saturating_add(3000 << self.streak);
        self.clear(if busy { "rebound" } else { "observed" });
    }
    fn stop(&mut self, now: i64, why: &'static str) {
        self.clear(why);
        self.since = now;
    }
    pub(super) fn observe(
        &mut self,
        paths: &Paths,
        input: &Input,
        policies: &[Policy],
        rows: &[Cpu],
        held: u32,
        gate: Option<&'static str>,
    ) {
        let now = input.now;
        let last = std::mem::replace(&mut self.last, now);
        if let Some(reason) = gate {
            self.stop(now, reason);
            return;
        }
        if last <= 0 || now <= last || now - last > 1500 || self.since <= 0 {
            self.stop(now, "guard");
            return;
        }
        if now - self.since < 1200 {
            self.clear("guard");
            return;
        }
        if self.streak >= 3 {
            self.clear("suspended");
            return;
        }
        if policies.len() != rows.len() {
            self.stop(now, "missing");
            return;
        }
        let s = &input.sample;
        let Some(total) = s.psi_total_us.filter(|t| *t >= 0) else {
            self.stop(now, "missing");
            return;
        };
        if s.psi_pct < 0
            || s.temperature_milli < 1000
            || s.thermal_steps != 0
            || s.battery_cut != 0
            || s.psi_steps != 0
            || s.temperature_milli >= 75000
        {
            self.stop(now, "missing");
            return;
        }
        if s.psi_pct >= 5 || s.avg10x100 >= 500 || s.peak >= 55 || s.wait > 0 || s.relief_mask != 0
        {
            if self.watching.is_some() {
                self.finish(now, true)
            } else {
                self.stop(now, "pressure")
            };
            return;
        }
        if now < self.hold_until {
            self.clear("cooldown");
            return;
        }
        let mut online = 0;
        let mut domains = [None; 16];
        let mut owner = false;
        let mut fits = false;
        for (p, row) in policies.iter().zip(rows) {
            let i = p.id as usize;
            if online & p.members != 0 || p.members == 0 || p.id != row.state.id || i >= 16 {
                self.stop(now, "missing");
                return;
            }
            online |= p.members;
            if held & (1 << i) == 0
                || row.result != "matched"
                || row.state.max_khz != Some(row.goal)
            {
                continue;
            }
            owner = true;
            let (Some(min), Some(cur)) = (row.state.min_khz, row.state.cur_khz) else {
                continue;
            };
            let Ok(next) = step(p, row.goal, min, row.goal) else {
                continue;
            };
            if p.boost.contains(&next) || p.boost.contains(&row.goal) {
                continue;
            }
            fits = true;
            if cur > row.goal || cur <= next || !p.frequencies.contains(&cur) {
                continue;
            }
            domains[i] = Some(Key {
                members: p.members,
                base: row.goal,
                min,
                next,
                peak: p.hw_max,
            });
        }
        if let Some(w) = self.watching {
            if domains[w.id] != Some(w.key) || now - w.start > 2000 {
                self.stop(now, "changed");
                return;
            }
        }
        self.totals.frames=self.totals.frames.saturating_add(1);
        if domains.iter().all(Option::is_none) {
            let t=&mut self.totals;
            let c=if !owner{&mut t.unowned}else if !fits{&mut t.no_step}else{&mut t.low};
            *c=c.saturating_add(1);
            self.clear(if !owner {
                "unowned"
            } else if !fits {
                "no_step"
            } else {
                "low"
            });
            return;
        }
        // Fast intervening frames must still invalidate lost domain evidence.
        for (slot, key) in self.track.iter_mut().zip(domains.iter()) {
            if Some(slot.key) != *key {
                *slot = Track::default();
            }
        }
        if self.last_check != 0 && now - self.last_check < 300 {
            return;
        }
        let dt = now - self.last_check;
        self.last_check = now;
        let wait = self
            .previous_psi
            .replace(total)
            .and_then(|old| wait_pct(old, total, dt));
        if self.quiet.check(paths, now, online).is_err() || wait.is_none() || dt > 1500 {
            if self.watching.take().is_some(){
                self.totals.interrupted=self.totals.interrupted.saturating_add(1);
            }
            self.track.fill(Track::default());
            self.status = "warmup";
            return;
        }
        // A busy sibling may be the real critical path. Do not mistake a
        // low mean load on the selected domain for an idle application.
        let Some(peak) = self.quiet.peak(online) else {
            self.stop(now, "missing");
            return;
        };
        self.decide(now, &domains, peak, wait.unwrap_or(100));
    }
    fn decide(&mut self, now: i64, domains: &[Option<Key>; 16], peak: u32, wait: i64) {
        if let Some(w) = self.watching {
            if peak >= 55 || (peak >= 35 && peak >= w.load + 15) || wait >= 5 {
                self.finish(now, true);
            } else if now - w.start >= 1200 {
                self.finish(now, false);
            }
            return;
        }
        if peak >= 30 || wait >= 5 {
            self.stop(now, "pressure");
            return;
        }
        let mut best = None;
        for (i, domain) in domains.iter().enumerate() {
            let t = &mut self.track[i];
            let Some(key) = *domain else {
                *t = Track::default();
                continue;
            };
            if t.key != key || t.last <= 0 || !(300..=1500).contains(&(now - t.last)) {
                *t = Track {
                    key,
                    since: now,
                    n: 0,
                    last: now,
                };
            }
            t.n = t.n.saturating_add(1);
            t.last = now;
            if t.n >= 3 && now - t.since >= 3000 {
                let cut = (key.base - key.next) * 10000 / key.base;
                if best.is_none_or(|(old, _)| cut < old) {
                    best = Some((
                        cut,
                        Watch {
                            id: i,
                            key,
                            start: now,
                            load: peak,
                        },
                    ));
                }
            }
        }
        self.status = "settling";
        if let Some((_, w)) = best {
            self.watching = Some(w);
            self.status = "candidate";
            self.totals.attempts=self.totals.attempts.saturating_add(1);
            self.attempts = self.attempts.saturating_add(1);
            self.track.fill(Track::default());
        }
    }
    pub(super) fn render_totals(&self,out:&mut String,deferred:u64){
        let t=&self.totals;
        let _=writeln!(out,"eff_observer={},{},{},{},{},{},{},{},{}",t.attempts,t.steady,t.rebound,t.interrupted,t.frames,t.unowned,t.no_step,t.low,deferred);
    }
    pub(super) fn render(&self, out: &mut String) {
        let w = self.watching.unwrap_or_default();
        let phase = if self.status.is_empty() {
            "guard"
        } else {
            self.status
        };
        let _ = writeln!(
            out,
            "eff_shadow={phase},{},{},{},{},{},{}",
            w.id, w.key.base, w.key.next, self.attempts, self.steady, self.rebound
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn choices() -> [Option<Key>; 16] {
        let mut a = [None; 16];
        a[0] = Some(Key {
            members: 3,
            base: 2000000,
            min: 500000,
            next: 1800000,
            peak: 3000000,
        });
        a[6] = Some(Key {
            members: 192,
            base: 2000000,
            min: 500000,
            next: 1900000,
            peak: 4000000,
        });
        a
    }
    #[test]
    fn one_smallest_step_only_after_a_continuous_window() {
        let mut s = Shadow::default();
        let mut a = choices();
        for t in [100, 1100, 2100] {
            s.decide(t, &a, 12, 0);
            assert!(s.watching.is_none());
        }
        s.decide(3100, &a, 12, 0);
        assert_eq!(s.watching.unwrap().id, 6);
        assert_eq!(s.attempts, 1);
        s.decide(4300, &a, 14, 0);
        assert_eq!((s.steady, s.rebound, s.hold_until), (1, 0, 7300));
        s.reset();
        for t in [100, 1100, 2100] {
            s.decide(t, &a, 12, 0);
        }
        a[0] = None;
        a[6].as_mut().unwrap().members = 64;
        s.decide(3100, &a, 12, 0);
        assert!(s.watching.is_none());
        s.decide(4700, &a, 12, 0);
        s.decide(5700, &a, 12, 0);
        assert!(s.watching.is_none());
    }
    #[test]
    fn totals_survive_focus_change_but_candidate_and_lease_do_not() {
        let a=choices();let mut s=Shadow::default();
        for t in [10,1010,2010,3010]{s.decide(t,&a,12,0);}
        s.reset();s.reset();assert!(s.watching.is_none());assert_eq!(s.attempts,0);
        let mut out=String::new();s.render_totals(&mut out,5);
        assert_eq!(out,"eff_observer=1,0,0,1,0,0,0,0,5\n");
        for t in [4010,5010,6010,7010,8210]{s.decide(t,&a,12,0);}
        s.reset();out.clear();s.render_totals(&mut out,7);
        assert_eq!(out,"eff_observer=2,1,0,1,0,0,0,0,7\n");
    }
    #[test]
    fn busy_sibling_and_short_psi_veto_or_end_the_observation() {
        let a = choices();
        let mut s = Shadow::default();
        for (peak, wait) in [(55, 0), (36, 0), (10, 5)] {
            let at = s.hold_until + 100;
            for t in 0..4 {
                s.decide(at + t * 1000, &a, 10, 0);
            }
            assert!(s.watching.is_some());
            s.decide(at + 3400, &a, peak, wait);
            assert_eq!(s.status, "rebound");
            assert!(s.watching.is_none());
            assert_eq!(s.hold_until - at - 3400, 3000 << s.streak);
        }
        assert_eq!((s.attempts, s.steady, s.rebound, s.streak), (3, 0, 3, 3));
        s.reset();
        assert_eq!(s.attempts, 0);
        s.decide(60000, &a, 31, 0);
        assert_eq!(s.status, "pressure");
    }
}
