// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0
// Rust sensor adaptation retained from the historical implementation; the C reference is archived on legacy/c-reference.
use crate::{config::Config, read::{Pressure, Root}, Sample};
#[path = "battery.rs"]
mod battery;

#[derive(Default)]
pub(crate) struct Thermal {
    zones: Vec<u32>,
    stamp: Option<i64>,
    hottest: i32,
    skin: Option<u32>,
    retry: i64,
}

fn kind(root: &Root<'_>, id: u32) -> Option<String> {
    root.read(&format!("sys/class/thermal/thermal_zone{id}/type"), 63)
        .map(|v| v.trim_end().to_ascii_lowercase())
}

fn junction(s: &str) -> bool {
    ["cpu", "gpu", "soc"].iter().any(|&name| s.contains(name))
}

fn skin_c(root: &Root<'_>, id: u32) -> Option<i32> {
    let dir = format!("sys/class/thermal/thermal_zone{id}");
    if root.read(&format!("{dir}/mode"), 47).is_some_and(|s| s.trim().eq_ignore_ascii_case("disabled")) {
        return None;
    }
    let raw = root.num(&format!("{dir}/temp"))?;
    let c = if raw > 1000 { raw / 1000 } else if raw > 200 { raw / 10 } else { raw };
    (6..70).contains(&c).then_some(c as i32)
}

impl Thermal {
    pub fn skin(&mut self, root: &Root<'_>, now: i64) -> i32 {
        if self.skin.is_none() && now >= self.retry {
            self.retry = now + 300;
            let mut best = 4;
            for id in root.zones().into_iter().filter(|&id| id < 128) {
                let Some(s) = kind(root, id) else { continue };
                if junction(&s) || s.contains("trip") || s.contains("batt") { continue; }
                let priority = if s.contains("shell") { 1 }
                    else if s.contains("skin") || s.contains("cover") { 2 }
                    else if s.contains("back") || s.contains("frame") { 3 }
                    else { continue };
                if priority < best && (0..3).all(|_| skin_c(root, id).is_some()) {
                    self.skin = Some(id);
                    best = priority;
                    if best == 1 { break; }
                }
            }
        }
        let Some(id) = self.skin else { return -1 };
        if let Some(c) = skin_c(root, id) { return c; }
        self.skin = None;
        self.retry = now + 30;
        -1
    }

    pub fn hottest(&mut self, root: &Root<'_>, now: i64, live: bool) -> i32 {
        if !live && self.stamp.is_some_and(|t| (0..15).contains(&(now - t))) {
            return self.hottest;
        }
        self.stamp = Some(now);
        // Cache zone paths, never a failed read. Re-scan once on hotplug.
        for attempt in 0..2 {
            if self.zones.is_empty() || attempt > 0 {
                self.zones = root.zones().into_iter().filter(|&id| {
                    kind(root, id).is_some_and(|s| crate::thermal_type::thermal_type_ok(Some(s.as_bytes())) != 0)
                }).take(128).collect();
            }
            self.hottest = 0;
            let mut failed = false;
            for id in &self.zones {
                match root.num(&format!("sys/class/thermal/thermal_zone{id}/temp")) {
                    Some(t @ 1..=200_000) => self.hottest = self.hottest.max(t as i32),
                    None => failed = true,
                    _ => {}
                }
            }
            if !failed { break; }
        }
        self.hottest
    }
}

#[derive(Default)]
pub(crate) struct Adapt {
    previous: Option<(i64, i64)>,
    warm: Option<i32>,
    base: i32,
    frozen: i32,
    lend_until: i64,
    last_back: i64,
    steps: i32,
}

impl Adapt {
    fn cancel(&mut self) {
        // Retain the baseline and its warm-up across handback.
        self.previous = None;
        self.frozen = 0;
        self.steps = 0;
        self.lend_until = 0;
        self.last_back = 0;
    }

    fn differential(&mut self, now: i64, pressure: Option<Pressure>) -> Option<(i32, i32)> {
        let Some(total) = pressure.and_then(|p| p.total) else {
            self.cancel();
            return None;
        };
        let (at, before) = self.previous.replace((now, total))?;
        let elapsed = now - at;
        if !(1..=120).contains(&elapsed) || before == 0 || total < before {
            return None; // no EMA or debt movement for a reset or stale counter
        }
        let stall = (total - before) / 1000 / elapsed;
        Some((i32::try_from(stall).ok()?, elapsed as i32))
    }

    fn advance(&mut self, c: &Config, now: i64, dt: i32, stall: i32, cut: i32) {
        if self.steps == 0 {
            self.frozen = 0;
            if self.base <= 0 {
                if stall == 0 { return; }
                let Some(first) = self.warm else { self.warm = Some(stall); return };
                self.base = first.min(stall);
                self.warm = Some(self.base);
            } else {
                let dt = i64::from(dt);
                self.base = ((i64::from(self.base) * (600 - dt) + i64::from(stall) * dt + 300) / 600) as i32;
            }
        } else {
            self.frozen = self.frozen.saturating_add(dt);
        }
        if self.base <= 0 { return; }
        let budget = if c.down > 0 { c.gain.min((c.down - cut).max(0)) } else { c.gain };
        let limit = budget / c.step;
        if limit == 0 {
            self.steps = 0;
        } else if i64::from(stall) > 2 * i64::from(self.base) + 30 {
            if self.steps < limit { self.steps += 1; }
            self.lend_until = now + c.hold;
        } else if now >= self.lend_until && self.steps > 0 && now - self.last_back >= c.back {
            self.steps -= 1;
            self.last_back = now;
        }
    }

    pub fn tick(&mut self, c: &Config, now: i64, active: bool, p: Option<Pressure>, s: &mut Sample) {
        // R3 permanently disables TH_CAP and CHG_UNCAP. GPU protection
        // remains temperature-based in the consumer and never adds steps.
        if active {
            s.battery_cut = battery::sf_battery_step(s.capacity, i32::from(s.charging),
                i32::from(c.batt), c.low, c.low_cut, c.crit, c.crit_cut);
        }
        if active && !c.smart && c.psi {
            s.avg10x100 = p.map_or(0, |v| v.avg);
            if let Some((stall, dt)) = self.differential(now, p) {
                s.stall = stall;
                if c.gain > 0 { self.advance(c, now, dt, stall, s.battery_cut); }
            }
            if c.gain == 0 {
                self.steps = 0;
                self.frozen = 0;
                self.lend_until = 0;
                self.last_back = 0;
            }
        } else {
            self.cancel();
        }
        s.psi_steps = self.steps;
        s.psi_base = self.base;
        s.psi_frozen = self.frozen;
        let cut = if c.smart && !c.auto_batt { 0 } else { s.battery_cut };
        s.raw_delta = (self.steps * c.step - cut).clamp(-c.down, c.up);
        s.delta = s.raw_delta.min(0); // never lend beyond the manual ceiling
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn loans_require_a_valid_baseline_and_never_raise_caps() {
        let c = Config::parse("PSI_GAIN=10").unwrap();
        let mut ad = Adapt::default();
        let mut total = 1000_i64;
        let mut tick = |t, stall: i64, active| {
            total += stall * 5000;
            let p = Pressure { avg: 120, total: Some(total) };
            let mut s = Sample::default();
            ad.tick(&c, t, active, Some(p), &mut s);
            s
        };
        assert_eq!(tick(5, 0_i64, true).stall, -1);
        assert_eq!(tick(10, 10, true).psi_base, 0);
        assert_eq!(tick(15, 50, true).psi_steps, 0);
        let hot = tick(20, 129, true);
        assert_eq!((hot.psi_base, hot.psi_steps, hot.raw_delta, hot.delta), (11, 1, 5, 0));
        assert_eq!(tick(25, 400, true).psi_steps, 2);
        assert_eq!(tick(55, 0, true).psi_steps, 1);
        assert_eq!(tick(65, 0, true).psi_steps, 1);
        assert_eq!(tick(70, 0, true).psi_steps, 0);
        assert_eq!(tick(75, 200, false).psi_base, 11);
        assert_eq!(tick(80, 900, true).stall, -1);
    }

    #[test]
    fn strict_battery_steps_smart_gate_and_unknown_capacity() {
        for strategy in ["cap","smart"] { for auto in 0..=1 { for step in 0..=1 {
            let c=Config::parse(&format!("STRATEGY={strategy}\nAUTO_BATT={auto}\nBATT_STEP={step}\nADAPT_DOWN_MAX=8")).unwrap();
            for (capacity, raw) in [(-1,0_i32),(0,15),(9,15),(10,5),(19,5),(20,0),(21,0),(100,0)] {
                for charging in [false,true] {
                    let mut s=Sample{capacity,charging,..Sample::default()};
                    Adapt::default().tick(&c,5,true,None,&mut s);
                    let cut=if charging || auto==0 || step==0 {0}else{raw};
                    assert_eq!((s.battery_cut,s.delta),(cut,-cut.min(8)));
                }
            }
        }}}
    }
}
