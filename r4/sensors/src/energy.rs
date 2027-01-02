// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0
//! R3 daily_energy.h / sleep_cap.h: never extrapolate across bad readings.
use crate::{config::Config, read::Root, Sample};

const BAT: &str = "sys/class/power_supply/battery";
const MAX_TRAPEZOID_MS: i64 = 10_000;
const MAX_GAUGE_MS: i64 = 43_200_000;
const MAX_CURRENT_UA: i64 = 20_000_000;
const MAX_CURRENT_MA: i64 = 20_000;

/// Independent passive whole-device energy view. Time and energy only grow
/// for a bucket whose continuity and units were proven; missing readings are
/// not zero, and charging or non-daily paths are never reported as `on`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MeterSummary {
    pub on_ms: u64,
    pub off_ms: u64,
    pub on_charge_mj: u64,
    pub off_charge_mj: u64,
    pub on_mj: u64,
    pub off_mj: u64,
    pub gaps: u64,
    pub state: &'static str,
}

impl Default for MeterSummary {
    fn default() -> Self {
        Self { on_charge_mj: 0, off_charge_mj: 0, on_ms: 0, off_ms: 0, on_mj: 0, off_mj: 0, gaps: 0, state: "warmup" }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum MeterUnit { Microamps, Milliamps, Uncalibrated, Conflict }

impl MeterUnit {
    /// Only an explicit, non-conflicting ua/ma value calibrates the meter.
    /// `auto`, a missing key, an unknown value or conflicting duplicates do not.
    pub(crate) fn parse(raw: &str) -> Self {
        if raw.len() > 256 * 1024 || raw.contains('\0') { return Self::Uncalibrated; }
        let mut seen = None;
        let mut conflict = false;
        for line in raw.split('\n') {
            let line = line.trim_start_matches(|c: char| c.is_ascii_whitespace());
            let Some((key, value)) = line.split_once('=') else { continue };
            if key.starts_with('#') || key.len() > 40 || key != "BATT_CURRENT_UNIT" { continue; }
            let value = value.trim();
            let unit = if value.eq_ignore_ascii_case("ua") {
                Self::Microamps
            } else if value.eq_ignore_ascii_case("ma") {
                Self::Milliamps
            } else {
                Self::Uncalibrated
            };
            match seen {
                None => seen = Some(unit),
                Some(previous) if previous != unit => conflict = true,
                _ => {}
            }
        }
        if conflict { Self::Conflict } else { seen.unwrap_or(Self::Uncalibrated) }
    }

    fn trusted(self) -> bool {
        matches!(self, Self::Microamps | Self::Milliamps)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Phase { On, Off, Charging, Unknown, Other }

#[derive(Clone, Copy)]
struct Observation {
    now: i64,
    phase: Phase,
    unit: MeterUnit,
    power_mw: Option<i64>,
    voltage_uv: Option<i64>,
    charge_uah: Option<i64>,
}

impl Observation {
    fn measurable(&self) -> bool {
        self.power_mw.is_some()
            || (self.charge_uah.is_some() && self.voltage_uv.is_some())
    }
}

// Some drivers publish mV. Normalize only at the statistics boundary;
// hardware controls still consume the platform contract without guessing.
fn pack_voltage(v:Option<i64>)->Option<i64>{
    match v? {n @ 2500..=10000=>Some(n*1000),n=>valid_voltage(Some(n))}
}
fn valid_voltage(voltage_uv: Option<i64>) -> Option<i64> {
    voltage_uv.filter(|&value| (2_500_000..=10_000_000).contains(&value))
}

fn trusted_power(raw_ua: Option<i64>, voltage_uv: Option<i64>, unit: MeterUnit) -> Option<i64> {
    let voltage = valid_voltage(voltage_uv)?;
    let raw = raw_ua?;
    let magnitude = raw.checked_abs()?;
    let (scale, limit) = match unit {
        MeterUnit::Microamps => (1_000_000_000_i128, MAX_CURRENT_UA),
        MeterUnit::Milliamps => (1_000_000_i128, MAX_CURRENT_MA),
        _ => return None,
    };
    if magnitude == 0 || magnitude > limit { return None; }
    i64::try_from(i128::from(magnitude) * i128::from(voltage) / scale).ok().filter(|mw| *mw>0)
}

fn trapezoid_mj(previous: &Observation, current: &Observation, dt: i64) -> Option<u64> {
    let (a, b) = (previous.power_mw?, current.power_mw?);
    if a <= 0 || b <= 0 || dt <= 0 { return None; }
    let total = (i128::from(a) + i128::from(b)) * i128::from(dt) / 2000;
    u64::try_from(total).ok()
}

fn gauge_mj(previous: &Observation, current: &Observation, dt: i64) -> Option<u64> {
    let (before, after) = (previous.charge_uah?, current.charge_uah?);
    let (v0, v1) = (previous.voltage_uv?, current.voltage_uv?);
    if before <= 0 || after <= 0 || dt <= 0 { return None; }
    let delta = before.checked_sub(after)?;
    if delta <= 0 { return None; }
    // Same sanity bound as the standby counter: 3 A plus small slack.
    let ceiling = 2_000_i64.saturating_add(dt.saturating_mul(3_000) / 3_600);
    if delta > ceiling { return None; }
    let average_uv = (i128::from(v0) + i128::from(v1)) / 2;
    // uAh * uV * 3.6 / 1e6 = mJ.
    let total = i128::from(delta) * average_uv * 36 / 10_000_000;
    u64::try_from(total).ok()
}

pub(crate) struct Meter {
    anchor: Option<Observation>,
    // Last timestamp, even during a coarse counter plateau. A clock reset
    // must never look like a valid interval from the older energy anchor.
    seen_at: Option<i64>,
    on_ms: u64,
    off_ms: u64,
    on_charge_mj: u64,
    off_charge_mj: u64,
    on_mj: u64,
    off_mj: u64,
    gaps: u64,
    state: &'static str,
}

impl Default for Meter {
    fn default() -> Self {
        Self { anchor: None, seen_at: None, on_charge_mj: 0, off_charge_mj: 0, on_ms: 0, off_ms: 0, on_mj: 0, off_mj: 0, gaps: 0, state: "warmup" }
    }
}

impl Meter {
    pub(crate) fn summary(&self) -> MeterSummary {
        MeterSummary {
            on_ms: self.on_ms, off_ms: self.off_ms,
            on_mj: self.on_mj, off_mj: self.off_mj,
            on_charge_mj:self.on_charge_mj, off_charge_mj:self.off_charge_mj,
            gaps: self.gaps, state: self.state,
        }
    }

    /// A caller-observed discontinuity (invalid config/root or a reset clock).
    /// Totals are retained, the baseline is discarded and the boundary counts
    /// once even while it remains open.
    pub(crate) fn reject(&mut self, previous:MeterSummary){
        self.on_ms=previous.on_ms;self.off_ms=previous.off_ms;
        self.on_mj=previous.on_mj;self.off_mj=previous.off_mj;
        self.on_charge_mj=previous.on_charge_mj;self.off_charge_mj=previous.off_charge_mj;
        self.state=previous.state;self.gaps=previous.gaps;self.gap();
    }
    pub(crate) fn gap(&mut self) {
        self.anchor = None;self.seen_at=None;
        if self.state != "gap" { self.gaps = self.gaps.saturating_add(1); }
        self.state = "gap";
    }

    fn missing_label(observation: &Observation) -> &'static str {
        if observation.unit.trusted() { "unknown" } else { "uncalibrated" }
    }

    fn phase_state(observation: &Observation) -> &'static str {
        match observation.phase {
            Phase::Charging => "charging",
            Phase::Unknown | Phase::Other => "unknown",
            Phase::On | Phase::Off => {
                if !observation.measurable() {
                    Self::missing_label(observation)
                } else if observation.phase == Phase::On { "on" } else { "off" }
            }
        }
    }

    /// One passive reading at the existing slow cadence. `raw_current` is the
    /// untouched signed value; `voltage_uv` and `gauge_uah` are optional.
    fn observe(&mut self, now: i64, phase: Phase, unit: MeterUnit,
                          raw_current: Option<i64>, voltage_uv: Option<i64>,
                          gauge_uah: Option<i64>) {
        let voltage_uv = valid_voltage(voltage_uv);
        let power_mw = trusted_power(raw_current, voltage_uv, unit);
        let charge_uah = gauge_uah.filter(|&value| value > 0);
        let observation = Observation {
            now, phase, unit, power_mw, voltage_uv, charge_uah,
        };
        if now<=0 {self.gap();return;}
        let last=self.seen_at.replace(now);
        let Some(previous) = self.anchor.replace(observation) else {
            self.state = match phase {
                Phase::On | Phase::Off if observation.measurable() => "warmup",
                _ => Self::phase_state(&observation),
            };
            return;
        };
        if previous.phase != phase {
            // Screen/power/daily-mode transitions are boundaries, never a
            // continuous integral. Each transition counts one unresolved gap.
            self.gaps = self.gaps.saturating_add(1);
            self.state = Self::phase_state(&observation);
            return;
        }
        if !matches!(phase, Phase::On | Phase::Off) {
            self.state = Self::phase_state(&observation);
            return;
        }
        if previous.unit != unit {
            self.gaps = self.gaps.saturating_add(1);
            self.state = "gap";
            return;
        }
        if !observation.measurable() {
            if previous.measurable() {
                self.gaps = self.gaps.saturating_add(1);
                self.state = "gap";
            } else {
                self.state = Self::missing_label(&observation);
            }
            return;
        }
        if !previous.measurable() {
            self.gaps = self.gaps.saturating_add(1);
            self.state = "gap";
            return;
        }
        let dt = observation.now.saturating_sub(previous.now);
        if dt <= 0 || last.is_some_and(|t|now<=t) {
            self.gaps = self.gaps.saturating_add(1);
            self.state = "gap";
            return;
        }
        if previous.power_mw.is_some()!=observation.power_mw.is_some() || previous.charge_uah.is_some()!=observation.charge_uah.is_some() {
            self.gaps=self.gaps.saturating_add(1);self.state="gap";return;
        }
        let gauge_ok = previous.charge_uah.is_some() && observation.charge_uah.is_some()
            && previous.voltage_uv.is_some() && observation.voltage_uv.is_some();
        let power_ok = previous.power_mw.is_some() && observation.power_mw.is_some();
        let max_dt = if phase == Phase::Off && gauge_ok { MAX_GAUGE_MS } else { MAX_TRAPEZOID_MS };
        if dt > max_dt {
            self.gaps = self.gaps.saturating_add(1);
            self.state = "gap";
            return;
        }
        if phase==Phase::Off && gauge_ok && previous.charge_uah==observation.charge_uah {
            // No gauge tick yet: neither a zero-energy interval nor a gap.
            // Keep the original start until a *positive* delta closes it.
            // Reject stale counters instead of stitching across a long gap.
            if dt>600_000 {
                self.gaps=self.gaps.saturating_add(1);self.state="gap";
            } else {
                self.anchor=Some(previous);
                self.state="warmup";
            }
            return;
        }
        let energy = match phase {
            Phase::On => {
                if power_ok {
                    trapezoid_mj(&previous, &observation, dt)
                } else if gauge_ok {
                    gauge_mj(&previous, &observation, dt)
                } else {
                    None
                }
            }
            Phase::Off => {
                if gauge_ok {
                    let since_last=now.saturating_sub(last.unwrap_or(previous.now));
                    if dt>600_000 && previous.now!=last.unwrap_or(previous.now) {None}
                    else {gauge_mj(&previous,&observation,since_last)}
                } else if power_ok && dt <= MAX_TRAPEZOID_MS {
                    trapezoid_mj(&previous, &observation, dt)
                } else {
                    None
                }
            }
            _ => None,
        };
        let Some(energy) = energy else {
            self.gaps = self.gaps.saturating_add(1);
            self.state = "gap";
            return;
        };
        let elapsed = dt as u64;
        if phase == Phase::On {
            self.on_ms = self.on_ms.saturating_add(elapsed);
            self.on_mj = self.on_mj.saturating_add(energy);
            // Keep the independently integrated charge-counter share separate.
            // A per-branch current correction must never scale this estimate.
            if !power_ok && gauge_ok {self.on_charge_mj=self.on_charge_mj.saturating_add(energy);}
            self.state = "on";
        } else {
            self.off_ms = self.off_ms.saturating_add(elapsed);
            self.off_mj = self.off_mj.saturating_add(energy);
            if gauge_ok {self.off_charge_mj=self.off_charge_mj.saturating_add(energy);}
            self.state = "off";
        }
    }
}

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

fn current(raw: i64, unit: MeterUnit, legacy_microamps: bool) -> Option<i64> {
    let magnitude=raw.checked_abs()?;
    match unit {
        MeterUnit::Milliamps => (magnitude<=MAX_CURRENT_MA).then_some(magnitude),
        MeterUnit::Microamps => (magnitude<=MAX_CURRENT_UA).then_some(magnitude/1000),
        MeterUnit::Conflict => None,
        // Legacy display only. Never admitted to the calibrated daily meter.
        MeterUnit::Uncalibrated => Some(if magnitude>=10_000 || legacy_microamps {magnitude/1000}else{magnitude}),
    }
}

fn power(ma: i64, uv: i64) -> i64 {
    if (0..=MAX_CURRENT_MA).contains(&ma) && (2_500_000..=10_000_000).contains(&uv) {
        ma * uv / 1_000_000
    } else { -1 }
}

fn battery_meter(root: &Root<'_>, full_out:&mut Option<i64>) -> Option<i64> {
    let full = root.num(&format!("{BAT}/charge_full")).filter(|&v| v > 0)
        .or_else(|| root.num(&format!("{BAT}/charge_full_design")))?;
    *full_out=(300_000..=30_000_000).contains(&full).then_some(full);
    let remaining = root.num(&format!("{BAT}/charge_counter"))?;
    ((300_000..=30_000_000).contains(&full) && remaining > 0 && remaining <= full * 11 / 10)
        .then_some(remaining)
}

#[derive(Default)]
pub(crate) struct Energy {
    last_dc: Option<(i64,i64)>,
    last_full: Option<i64>,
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

    pub fn tick(&mut self, root: &Root<'_>, c: &Config, now: i64, scene: (bool, bool),
                s: &mut Sample, observation: (&mut Meter, MeterUnit)) {
        let (off, daily)=scene;
        let (meter, unit)=observation;
        let status = root.read(&format!("{BAT}/status"), 47).unwrap_or_default();
        let status = status.trim_end();
        s.charging = is_charging(status);
        s.battery_temp_deci_c = if s.charging {
            root.num(&format!("{BAT}/temp")).unwrap_or(-1)
        } else { -1 };
        s.capacity = root.num(&format!("{BAT}/capacity")).filter(|&v| v <= 100).map_or(-1, |v| v as i32);
        let raw_current = root.read(&format!("{BAT}/current_now"), 63)
            .and_then(|v| v.trim().parse::<i64>().ok());
        s.current_ma = raw_current.and_then(|v| current(v, unit, c.microamps)).unwrap_or(-1);
        let voltage = root.num(&format!("{BAT}/voltage_now"));
        s.power_mw = power(s.current_ma, voltage.unwrap_or(-1));
        s.pack_uv=pack_voltage(voltage);
        // Reuse the charging sample; only one additional temperature read per five seconds.
        if s.charging || !self.last_dc.is_some_and(|(t,_)|(0..5000).contains(&now.saturating_sub(t))) {
            let dc=if s.charging {s.battery_temp_deci_c} else {root.num(&format!("{BAT}/temp")).unwrap_or(-1)};
            self.last_dc=Some((now,dc));
        }
        s.pack_temp=self.last_dc.map(|(_,v)|v).filter(|v|(0..=850).contains(v));
        let discharging = status.eq_ignore_ascii_case("discharging");
        let plugged = s.charging || status.eq_ignore_ascii_case("not charging")
            || (discharging && ["usb", "wireless", "ac", "dock"].iter().any(|name| {
            root.num(&format!("sys/class/power_supply/{name}/online")) == Some(1)
        }));
        s.daily_mw = if discharging && !plugged {trusted_power(raw_current,s.pack_uv,unit)} else {None};
        s.stat_power = if plugged { "plugged" } else if !discharging { "unknown" }
            else if off { "off" } else if !daily { "handback" }
            else if s.power_mw > 0 { "on" } else { "sensor" };
        // A fast-poll invalid current/voltage must break the new channel even
        // between slow points. Never change the old sampler cadence or decisions.
        if meter.anchor.is_some_and(|a| a.power_mw.is_some() &&
            trusted_power(raw_current,voltage,unit).is_none() ||
            matches!(a.phase,Phase::On|Phase::Off) && valid_voltage(voltage).is_none()) {
            meter.gap();
        }
        // Observe transitions immediately; otherwise update the integral at
        // 5-second cadence. Never infer Doze from current or screen state.
        if self.slow.is_none_or(|(at, phase)| phase != s.stat_power || now - at >= 5000) {
            self.slow = Some((now, s.stat_power));
            self.integral(now, if s.stat_power == "on" { s.power_mw } else { -1 });
            self.last_full=None;
            let gauge = battery_meter(root,&mut self.last_full);
            let remaining = if s.stat_power == "off" {
                self.meter_ok = Some(gauge.is_some());
                gauge
            } else { None };
            self.standby(now, remaining);
            // A level offset from the UI percentage is not itself a multiplier.
            // Only changes over the same uninterrupted period are comparable.
            s.daily_gauge = if discharging && !plugged { gauge.zip(s.pack_uv) } else { None };
            let phase = if plugged {
                Phase::Charging
            } else if discharging {
                if off { Phase::Off } else if daily { Phase::On } else { Phase::Other }
            } else {
                Phase::Unknown
            };
            meter.observe(now, phase, unit, raw_current, voltage, gauge);
        }
        s.pack_full=self.last_full;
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
    fn vendor_millivolts_only_normalized_in_passive_meter(){
        for v in [3955,3955000]{assert_eq!(pack_voltage(Some(v)),Some(3_955_000));}
        for v in [-1,0,2400,10001,1500000,10000001]{assert_eq!(pack_voltage(Some(v)),None);}
        assert_eq!(power(500,3955),-1);
    }
    #[test]
    fn charge_share_is_per_interval_and_rejected_with_the_frame(){
        let mut m=Meter::default();
        let unit=MeterUnit::Milliamps;let uv=Some(4_000_000);
        for (t,q) in [(1000,5100000),(6000,5099000)] {
            m.observe(t,Phase::Off,unit,Some(250),uv,Some(q));
        }
        let a=m.summary();assert_eq!((a.off_mj,a.off_charge_mj),(14400,14400));
        m.observe(11000,Phase::Off,unit,Some(250),uv,None);
        m.observe(16000,Phase::Off,unit,Some(250),uv,None);
        let b=m.summary();assert_eq!((b.off_mj,b.off_charge_mj),(19400,14400));
        for (t,q) in [(21000,5098000),(26000,5097000)] {
            m.observe(t,Phase::On,unit,None,uv,Some(q));
        }
        assert_eq!(m.summary().on_charge_mj,14400);
        m.reject(a);let now=m.summary();assert_eq!((now.on_mj,now.on_charge_mj,now.off_mj,now.off_charge_mj),(0,0,14400,14400));
        m.observe(31000,Phase::On,unit,Some(250),uv,Some(5096000));
        m.observe(36000,Phase::On,unit,Some(250),uv,Some(5095000));
        assert_eq!((m.summary().on_mj,m.summary().on_charge_mj),(5000,0));
    }
    #[test]
    fn units_and_invalid_gaps() {
        assert_eq!(current(-454000, MeterUnit::Uncalibrated, false), Some(454));
        assert_eq!(current(-540, MeterUnit::Uncalibrated, false), Some(540));
        assert_eq!(current(1120, MeterUnit::Microamps, true), Some(1));
        assert_eq!(current(i64::MIN, MeterUnit::Uncalibrated, false), None);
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

    #[test]
    fn meter_units_and_trusted_power_are_explicit() {
        assert_eq!(current(12000,MeterUnit::Milliamps,false),Some(12000));
        assert_eq!(current(12000,MeterUnit::Microamps,true),Some(12));
        assert_eq!(current(500_000,MeterUnit::Milliamps,false),None);
        assert_eq!(current(-500,MeterUnit::Conflict,false),None);
        assert_eq!(current(500_000,MeterUnit::Uncalibrated,false),Some(500));
        assert_eq!(MeterUnit::parse("BATT_CURRENT_UNIT=ua\n"), MeterUnit::Microamps);
        assert_eq!(MeterUnit::parse("BATT_CURRENT_UNIT=UA\r\n"), MeterUnit::Microamps);
        assert_eq!(MeterUnit::parse("BATT_CURRENT_UNIT=ma\n"), MeterUnit::Milliamps);
        assert_eq!(MeterUnit::parse("BATT_CURRENT_UNIT=auto\n"), MeterUnit::Uncalibrated);
        assert_eq!(MeterUnit::parse(""), MeterUnit::Uncalibrated);
        assert_eq!(MeterUnit::parse("# BATT_CURRENT_UNIT=ua\n"), MeterUnit::Uncalibrated);
        assert_eq!(MeterUnit::parse("BATT_CURRENT_UNIT=ua\nBATT_CURRENT_UNIT=ma\n"), MeterUnit::Conflict);
        assert_eq!(MeterUnit::parse("BATT_CURRENT_UNIT=ua\nBATT_CURRENT_UNIT=UA\n"), MeterUnit::Microamps);
        assert_eq!(trusted_power(Some(-500_000), Some(4_000_000), MeterUnit::Microamps), Some(2000));
        assert_eq!(trusted_power(Some(-500), Some(4_000_000), MeterUnit::Milliamps), Some(2000));
        assert_eq!(trusted_power(Some(-500_000), Some(4_000_000), MeterUnit::Uncalibrated), None);
        assert_eq!(trusted_power(Some(-500_000), Some(4_000_000), MeterUnit::Conflict), None);
        assert_eq!(trusted_power(Some(-500_000), Some(4000), MeterUnit::Microamps), None);
        assert_eq!(trusted_power(Some(i64::MIN), Some(4_000_000), MeterUnit::Microamps), None);
    }

    #[test]
    fn meter_never_integrates_without_explicit_units_or_across_unit_changes() {
        let mut m = Meter::default();
        assert_eq!(m.summary(), MeterSummary::default());
        m.observe(1000, Phase::On, MeterUnit::Uncalibrated, Some(-500_000), Some(4_000_000), None);
        let s = m.summary();
        assert_eq!((s.state, s.on_ms, s.on_mj, s.gaps), ("uncalibrated", 0, 0, 0));
        m.observe(6000, Phase::On, MeterUnit::Uncalibrated, Some(-500_000), Some(4_000_000), None);
        let s = m.summary();
        assert_eq!((s.state, s.on_ms, s.on_mj, s.gaps), ("uncalibrated", 0, 0, 0));
        m.observe(11000, Phase::On, MeterUnit::Microamps, Some(-500_000), Some(4_000_000), None);
        let s = m.summary();
        assert_eq!((s.state, s.on_ms, s.on_mj, s.gaps), ("gap", 0, 0, 1));
        m.observe(16000, Phase::On, MeterUnit::Microamps, Some(-500_000), Some(4_000_000), None);
        let s = m.summary();
        assert_eq!((s.state, s.on_ms, s.on_mj, s.gaps), ("on", 5000, 10000, 1));
        m.observe(21000, Phase::On, MeterUnit::Microamps, Some(-1_000_000), Some(4_000_000), None);
        let s = m.summary();
        assert_eq!((s.state, s.on_ms, s.on_mj, s.gaps), ("on", 10000, 25000, 1));
        m.observe(26000, Phase::On, MeterUnit::Milliamps, Some(-500), Some(4_000_000), None);
        let s = m.summary();
        assert_eq!((s.state, s.on_ms, s.on_mj, s.gaps), ("gap", 10000, 25000, 2));
        m.observe(31000, Phase::On, MeterUnit::Milliamps, Some(-500), Some(4_000_000), None);
        let s = m.summary();
        assert_eq!((s.state, s.on_ms, s.on_mj, s.gaps), ("on", 15000, 35000, 2));
    }

    #[test]
    fn meter_missing_or_invalid_readings_are_not_zero_power() {
        let mut m = Meter::default();
        m.observe(1000, Phase::On, MeterUnit::Microamps, Some(-500_000), Some(4_000_000), None);
        assert_eq!(m.summary().state, "warmup");
        m.observe(6000, Phase::On, MeterUnit::Microamps, None, Some(4_000_000), None);
        let s = m.summary();
        assert_eq!((s.state, s.on_ms, s.on_mj, s.gaps), ("gap", 0, 0, 1));
        m.observe(11000, Phase::On, MeterUnit::Microamps, None, Some(4_000_000), None);
        let s = m.summary();
        assert_eq!((s.state, s.on_ms, s.on_mj, s.gaps), ("unknown", 0, 0, 1));
        m.observe(16000, Phase::On, MeterUnit::Microamps, Some(-500_000), Some(4_000_000), None);
        let s = m.summary();
        assert_eq!((s.state, s.on_ms, s.on_mj, s.gaps), ("gap", 0, 0, 2));
        m.observe(21000, Phase::On, MeterUnit::Microamps, Some(-500_000), Some(4_000_000), None);
        let s = m.summary();
        assert_eq!((s.state, s.on_ms, s.on_mj, s.gaps), ("on", 5000, 10000, 2));
        let mut invalid = Meter::default();
        invalid.observe(1000, Phase::On, MeterUnit::Microamps, Some(-500_000), Some(4000), None);
        assert_eq!(invalid.summary().state, "unknown");
    }

    #[test]
    fn meter_charging_and_nondaily_paths_are_not_daily_on() {
        let mut m = Meter::default();
        m.observe(1000, Phase::On, MeterUnit::Microamps, Some(-500_000), Some(4_000_000), None);
        m.observe(6000, Phase::On, MeterUnit::Microamps, Some(-500_000), Some(4_000_000), None);
        m.observe(11000, Phase::Charging, MeterUnit::Microamps, Some(-500_000), Some(4_000_000), None);
        let s = m.summary();
        assert_eq!((s.state, s.on_ms, s.on_mj, s.off_ms, s.off_mj, s.gaps),
                   ("charging", 5000, 10000, 0, 0, 1));
        m.observe(16000, Phase::Charging, MeterUnit::Microamps, Some(-500_000), Some(4_000_000), None);
        let s = m.summary();
        assert_eq!((s.state, s.on_ms, s.on_mj, s.gaps), ("charging", 5000, 10000, 1));
        m.observe(21000, Phase::Other, MeterUnit::Microamps, Some(-500_000), Some(4_000_000), None);
        let s = m.summary();
        assert_eq!((s.state, s.on_ms, s.on_mj, s.off_ms, s.off_mj, s.gaps),
                   ("unknown", 5000, 10000, 0, 0, 2));
        m.observe(26000, Phase::Other, MeterUnit::Microamps, Some(-500_000), Some(4_000_000), None);
        let s = m.summary();
        assert_eq!((s.state, s.on_ms, s.off_ms, s.gaps), ("unknown", 5000, 0, 2));
        m.observe(31000, Phase::Off, MeterUnit::Microamps, Some(-500_000), Some(4_000_000), None);
        let s = m.summary();
        assert_eq!((s.state, s.on_ms, s.off_ms, s.gaps), ("off", 5000, 0, 3));
        m.observe(36000, Phase::Off, MeterUnit::Microamps, Some(-500_000), Some(4_000_000), None);
        let s = m.summary();
        assert_eq!((s.state, s.off_ms, s.off_mj, s.on_ms, s.on_mj, s.gaps),
                   ("off", 5000, 10000, 5000, 10000, 3));
    }

    #[test]
    fn coarse_standby_meter_waits_for_a_tick_and_counts_the_whole_window() {
        let mut m=Meter::default();
        for sec in [1,7,13,19,25,31,37,43] {
            m.observe(sec*1000,Phase::Off,MeterUnit::Milliamps,Some(-60),Some(4_366_000),Some(4_270_000));
            assert_eq!((m.off_ms,m.off_mj,m.gaps,m.state),(0,0,0,"warmup"));
        }
        m.observe(51000,Phase::Off,MeterUnit::Milliamps,Some(-60),Some(4_366_000),Some(4_268_000));
        assert_eq!((m.off_ms,m.off_mj,m.gaps,m.state),(50000,31435,0,"off"));
        m.observe(57000,Phase::Off,MeterUnit::Milliamps,Some(-60),Some(4_366_000),Some(4_268_000));
        assert_eq!((m.off_ms,m.off_mj,m.gaps),(50000,31435,0));
        m.observe(59000,Phase::Charging,MeterUnit::Milliamps,None,None,None);
        m.observe(63000,Phase::Off,MeterUnit::Milliamps,Some(-60),Some(4_366_000),Some(4_266_000));
        assert_eq!((m.off_ms,m.off_mj,m.gaps),(50000,31435,2));
    }
    #[test]
    fn a_stale_or_broken_plateau_does_not_turn_into_cheap_energy(){
        for reason in ["rewind","clock-zero","jump","increase","unit","missing","expired","break","old"] {
            let mut m=Meter::default();
            let mut sample=|t,unit,voltage,q|m.observe(t,Phase::Off,unit,Some(-200),voltage,q);
            let unit=MeterUnit::Milliamps;
            let v=Some(4_000_000);let q=Some(4_500_000);
            sample(1000,unit,v,q);sample(100000,unit,v,q);
            match reason {
                "rewind"=>sample(99000,unit,v,Some(4_499_000)),
                "clock-zero"=>sample(0,unit,v,Some(4_499_000)),
                "jump"=>sample(105000,unit,v,Some(4_470_000)),
                "increase"=>sample(105000,unit,v,Some(4_501_000)),
                "unit"=>sample(105000,MeterUnit::Microamps,v,Some(4_499_000)),
                "missing"=>sample(105000,unit,None,None),
                "expired"=>sample(602000,unit,v,q),
                "old"=>sample(602000,unit,v,Some(4_499_000)),
                _=>{m.gap();m.observe(105000,Phase::Off,unit,Some(-200),v,Some(4_499_000));}
            }
            assert_eq!((m.off_ms,m.off_mj,m.gaps),(0,0,1),"{reason}");
        }
    }
    #[test]
    fn meter_gauge_differential_covers_standby_and_rejects_jumps() {
        let mut m = Meter::default();
        m.observe(1000, Phase::Off, MeterUnit::Microamps, Some(-250_000), Some(4_000_000), Some(5_000_000));
        assert_eq!(m.summary().state, "warmup");
        m.observe(601000, Phase::Off, MeterUnit::Microamps, Some(-250_000), Some(4_000_000), Some(4_996_000));
        let s = m.summary();
        assert_eq!((s.state, s.off_ms, s.off_mj, s.gaps), ("off", 600_000, 57_600, 0));
        m.observe(602000, Phase::Off, MeterUnit::Microamps, Some(-250_000), Some(4_000_000), Some(4_997_000));
        let s = m.summary();
        assert_eq!((s.state, s.off_ms, s.off_mj, s.gaps), ("gap", 600_000, 57_600, 1));
        m.observe(607000, Phase::Off, MeterUnit::Microamps, Some(-250_000), Some(4_000_000), Some(4_996_500));
        let s = m.summary();
        assert_eq!((s.state, s.off_ms, s.off_mj, s.gaps), ("off", 605_000, 64_800, 1));
        m.observe(612000, Phase::Off, MeterUnit::Microamps, Some(-250_000), Some(4_000_000), Some(4_000_000));
        let s = m.summary();
        assert_eq!((s.state, s.off_ms, s.off_mj, s.gaps), ("gap", 605_000, 64_800, 2));
    }

    #[test]
    fn meter_rejects_clock_jumps_and_reset_gap_without_losing_totals() {
        let mut m = Meter::default();
        m.observe(1000, Phase::On, MeterUnit::Microamps, Some(-500_000), Some(4_000_000), None);
        m.observe(6000, Phase::On, MeterUnit::Microamps, Some(-500_000), Some(4_000_000), None);
        m.observe(20000, Phase::On, MeterUnit::Microamps, Some(-500_000), Some(4_000_000), None);
        let s = m.summary();
        assert_eq!((s.state, s.on_ms, s.on_mj, s.gaps), ("gap", 5000, 10000, 1));
        m.observe(25000, Phase::On, MeterUnit::Microamps, Some(-500_000), Some(4_000_000), None);
        let s = m.summary();
        assert_eq!((s.state, s.on_ms, s.on_mj, s.gaps), ("on", 10000, 20000, 1));
        m.observe(25000, Phase::On, MeterUnit::Microamps, Some(-500_000), Some(4_000_000), None);
        let s = m.summary();
        assert_eq!((s.state, s.on_ms, s.on_mj, s.gaps), ("gap", 10000, 20000, 2));
        m.observe(30000, Phase::On, MeterUnit::Microamps, Some(-500_000), Some(4_000_000), None);
        let s = m.summary();
        assert_eq!((s.state, s.on_ms, s.on_mj, s.gaps), ("on", 15000, 30000, 2));
        m.gap();
        let s = m.summary();
        assert_eq!((s.state, s.on_ms, s.on_mj, s.gaps), ("gap", 15000, 30000, 3));
        m.observe(35000, Phase::On, MeterUnit::Microamps, Some(-500_000), Some(4_000_000), None);
        let s = m.summary();
        assert_eq!((s.state, s.on_ms, s.on_mj, s.gaps), ("warmup", 15000, 30000, 3));
        m.observe(40000, Phase::On, MeterUnit::Microamps, Some(-500_000), Some(4_000_000), None);
        let s = m.summary();
        assert_eq!((s.state, s.on_ms, s.on_mj, s.gaps), ("on", 20000, 40000, 3));
    }
}
