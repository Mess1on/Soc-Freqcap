// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0
//! R3 daily_energy.h / sleep_cap.h: never extrapolate across bad readings.
use crate::{config::Config, read::Root, Sample};

const BAT: &str = "sys/class/power_supply/battery";

fn is_charging(status: &str) -> bool {
    status.eq_ignore_ascii_case("charging") || status.eq_ignore_ascii_case("full")
}

/// 长巡检间隔中只检查电源边沿，不唤起整套前台和负载采样。
pub fn charging_now(root: &std::path::Path) -> Option<bool> {
    let root = Root::new(root)?;
    let status = root.read(&format!("{BAT}/status"), 47)?;
    let status = status.trim_end();
    if is_charging(status) || status.eq_ignore_ascii_case("not charging") { return Some(true); }
    if !status.eq_ignore_ascii_case("discharging") { return None; }
    Some(["usb", "wireless", "ac", "dock"].iter().any(|name| {
        root.num(&format!("sys/class/power_supply/{name}/online")) == Some(1)
    }))
}

fn current(raw: i64, microamps: bool) -> Option<i64> {
    let magnitude = raw.checked_abs()?;
    Some(if magnitude >= 10_000 || microamps { magnitude / 1000 } else { magnitude })
}

fn power(ma: i64, uv: i64) -> i64 {
    if (0..20_000).contains(&ma) && (2_500_000..=10_000_000).contains(&uv) {
        ma * uv / 1_000_000
    } else { -1 }
}

fn meter(root: &Root<'_>) -> Option<i64> {
    let full = root.num(&format!("{BAT}/charge_full")).filter(|&v| v > 0)
        .or_else(|| root.num(&format!("{BAT}/charge_full_design")))?;
    let remaining = root.num(&format!("{BAT}/charge_counter"))?;
    ((300_000..=30_000_000).contains(&full) && remaining > 0 && remaining <= full * 11 / 10)
        .then_some(remaining)
}

#[derive(Default)]
pub(crate) struct Energy {
    previous: Option<(i64, i64)>,
    counter: Option<(i64, i64)>,
    covered: i64,
    mj: u64,
    off: i64,
    used: i64,
    slow: Option<(i64, &'static str)>,
    meter_ok: Option<bool>,
}

impl Energy {
    fn integral(&mut self, now: i64, mw: i64) {
        if let Some((stamp, last)) = self.previous {
            let dt = now - stamp;
            if stamp > 0 && (1..=10_000).contains(&dt) && last >= 0 && mw >= 0 {
                self.covered = self.covered.saturating_add(dt);
                self.mj = self.mj.saturating_add(((last + mw) * dt / 2000) as u64);
            }
        }
        self.previous = Some((now, mw));
    }

    fn standby(&mut self, now: i64, remaining: Option<i64>) {
        let Some(uah) = remaining.filter(|_| now > 0) else {
            self.counter = None;
            return;
        };
        if let Some((stamp, last)) = self.counter.replace((now, uah)) {
            let dt = now - stamp;
            let delta = last - uah;
            if (1..=43_200_000).contains(&dt) && (0..=2000 + dt * 3000 / 3600).contains(&delta) {
                self.off = self.off.saturating_add(dt);
                self.used = self.used.saturating_add(delta);
            }
        }
    }

    pub fn tick(&mut self, root: &Root<'_>, c: &Config, now: i64, off: bool, daily: bool, s: &mut Sample) {
        let status = root.read(&format!("{BAT}/status"), 47).unwrap_or_default();
        let status = status.trim_end();
        s.charging = is_charging(status);
        s.battery_temp_deci_c = if s.charging {
            root.num(&format!("{BAT}/temp")).unwrap_or(-1)
        } else { -1 };
        s.capacity = root.num(&format!("{BAT}/capacity")).filter(|&v| v <= 100).map_or(-1, |v| v as i32);
        s.current_ma = root.read(&format!("{BAT}/current_now"), 63)
            .and_then(|v| v.trim().parse().ok()).and_then(|v| current(v, c.microamps)).unwrap_or(-1);
        s.power_mw = power(s.current_ma, root.num(&format!("{BAT}/voltage_now")).unwrap_or(-1));
        let discharging = status.eq_ignore_ascii_case("discharging");
        let plugged = s.charging || (discharging && ["usb", "wireless", "ac"].iter().any(|name| {
            root.num(&format!("sys/class/power_supply/{name}/online")) == Some(1)
        }));
        s.stat_power = if plugged { "plugged" } else if !discharging { "unknown" }
            else if off { "off" } else if !daily { "handback" }
            else if s.power_mw > 0 { "on" } else { "sensor" };
        // Observe transitions immediately; otherwise update the integral at
        // 5-second cadence. Never infer Doze from current or screen state.
        if self.slow.is_none_or(|(at, phase)| phase != s.stat_power || now - at >= 5000) {
            self.slow = Some((now, s.stat_power));
            self.integral(now, if s.stat_power == "on" { s.power_mw } else { -1 });
            let remaining = if s.stat_power == "off" {
                let v = meter(root);
                self.meter_ok = Some(v.is_some());
                v
            } else { None };
            self.standby(now, remaining);
        }
        s.energy_mj = self.mj;
        s.covered_ms = self.covered;
        s.off_ms = self.off;
        s.off_uah = self.used;
        s.meter = self.meter_ok.map_or(-1, i32::from);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn units_and_invalid_gaps() {
        assert_eq!(current(-454000, false), Some(454));
        assert_eq!(current(-540, false), Some(540));
        assert_eq!(current(1120, true), Some(1));
        assert_eq!(current(i64::MIN, false), None);
        assert_eq!(power(500, 4_000_000), 2000);
        assert_eq!(power(500, 4000), -1);
        let mut e = Energy::default();
        for (t, mw) in [(1000, 1000), (6000, 2000), (11000, -1), (16000, 2000), (30000, 3000)] {
            e.integral(t, mw);
        }
        assert_eq!((e.mj, e.covered), (7500, 5000));
    }

    #[test]
    fn standby_rearms_on_counter_jump_and_recharge() {
        let mut e = Energy::default();
        e.standby(1000, Some(5_000_000));
        e.standby(601000, Some(4_996_000));
        e.standby(602000, Some(4_997_000));
        e.standby(603000, Some(4_000_000));
        e.standby(604000, None);
        e.standby(605000, Some(3_999_000));
        assert_eq!((e.off, e.used), (600_000, 4000));
    }
}
