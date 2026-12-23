// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0
//! 旧版 adapt.c 的主机端迁移模型，接收显式传入的采样值，不写设备节点。
//! 不是 R4 的第二套调频器，也不代表全部时序已通过差分验收。
#![forbid(unsafe_code)]

use crate::config::Fields;

pub const PSI_TAU: i32 = 600;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct AdaptConfig {
    pub psi: bool, pub psi_gain: i32, pub psi_step: i32, pub psi_hold: i32, pub psi_back: i32,
    pub th: bool, pub th_high: i32, pub th_low: i32, pub th_step: i32, pub th_max: i32, pub th_back: i32,
    pub chg: bool, pub chg_pct: i32, pub up_max: i32, pub down_max: i32,
    pub batt: bool, pub batt_low: i32, pub batt_low_cut: i32, pub batt_crit: i32, pub batt_crit_cut: i32,
}

impl AdaptConfig {
    /// Parse the same bounded fields used by the runtime config. Unknown keys
    /// and paths are deliberately ignored; no hardware boundary is invented.
    pub fn from_fields(f: &Fields) -> Self {
        let gain = f.number("PSI_GAIN", 0, 30, 5);
        let step = f.number("PSI_STEP", 1, 10, 5);
        Self {
            psi: f.on("PSI_ADAPT", false) && gain >= step,
            psi_gain: gain, psi_step: step,
            psi_hold: f.number("PSI_HOLD", 5, 600, 30),
            psi_back: f.number("PSI_BACK", 5, 600, 15),
            th: f.on("TH_CAP", false),
            th_high: f.number("TH_HIGH", 35, 110, 75),
            th_low: f.number("TH_LOW", 30, 109, 68),
            th_step: f.number("TH_STEP", 1, 10, 5),
            th_max: f.number("TH_MAX", 0, 100, 25),
            th_back: f.number("TH_BACK", 1, 600, 20),
            chg: f.on("CHG_UNCAP", false),
            chg_pct: f.number("CHG_PCT", 1, 100, 95),
            up_max: f.number("ADAPT_UP_MAX", 0, 100, 15),
            down_max: f.number("ADAPT_DOWN_MAX", 0, 100, 30),
            batt: f.on("BATT_STEP", false) && f.on("AUTO_BATT", true),
            batt_low: f.number("BATT_LOW", 5, 95, 20),
            batt_low_cut: f.number("BATT_LOW_CUT", 0, 30, 5),
            batt_crit: f.number("BATT_CRIT", 1, 95, 10),
            batt_crit_cut: f.number("BATT_CRIT_CUT", 0, 30, 10),
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct AdaptState {
    pub now: i32, pub stall: i32, pub base: i32, pub base_warm: i32, pub base_min: i32,
    pub base_frozen: i32, pub avg10x100: i32, pub have_psi: bool, pub psi_valid: bool,
    pub temp_m: i32, pub charging: bool, pub psi_steps: i32, pub th_steps: i32,
    pub chg_on: bool, pub chg_pct: i32, pub delta: i32, pub capacity: i32, pub batt_cut: i32,
    pub lend_until: i32, pub back_until: i32, pub cool_until: i32,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct AdaptController { pub state: AdaptState, last_tick: Option<i32> }

pub fn batt_cut_pct(capacity: i32, charging: bool, c: &AdaptConfig) -> i32 {
    if !c.batt || charging || capacity < 0 { return 0; }
    let mut cut = 0;
    if capacity < c.batt_low { cut += c.batt_low_cut; }
    if capacity < c.batt_crit { cut += c.batt_crit_cut; }
    cut
}

pub fn thermal_type_ok(type_name: &str) -> bool {
    let low = type_name.to_ascii_lowercase();
    !low.contains("trip") && ["cpu", "gpu", "soc"].iter().any(|v| low.contains(v))
}

impl AdaptController {
    pub fn reset(&mut self) { self.state = AdaptState::default(); self.last_tick = None; }
    /// Handoff reset: preserve PSI baseline/warm-up, exactly like adapt_cancel.
    pub fn cancel(&mut self) {
        let s = &mut self.state;
        s.psi_steps = 0; s.base_frozen = 0; s.th_steps = 0; s.lend_until = 0;
        s.back_until = 0; s.cool_until = 0; s.delta = 0; s.chg_on = false;
        s.chg_pct = 0; s.batt_cut = 0;
    }
    pub fn delta(&self) -> i32 { self.state.delta }
    pub fn batt_cut(&self) -> i32 { self.state.batt_cut }
    pub fn active(&self) -> bool { self.state.delta != 0 || self.state.chg_on }
    pub fn snapshot(&self) -> AdaptState { self.state }

    fn thermal(s: &mut AdaptState, c: &AdaptConfig, temp: i32) {
        if !c.th || c.th_max <= 0 || c.th_step <= 0 { s.th_steps = 0; return; }
        let max_steps = c.th_max / c.th_step;
        if max_steps < 1 { s.th_steps = 0; return; }
        let hi = c.th_high.saturating_mul(1000);
        let lo = c.th_low.saturating_mul(1000);
        if temp > 0 && temp >= hi {
            s.th_steps = (s.th_steps + 1).min(max_steps); s.cool_until = 0; return;
        }
        if temp > 0 && temp > lo { s.cool_until = 0; return; }
        if s.cool_until == 0 { s.cool_until = s.now.saturating_add(c.th_back); }
        if s.now >= s.cool_until {
            if s.th_steps > 0 { s.th_steps -= 1; s.cool_until = s.now.saturating_add(c.th_back); }
            else { s.cool_until = 0; }
        }
    }
    fn psi(s: &mut AdaptState, c: &AdaptConfig, stall: i32, dt: i32, allow_base: bool) {
        if !c.psi || c.psi_gain <= 0 || c.psi_step <= 0 { s.psi_steps = 0; return; }
        if stall < 0 { return; }
        if s.psi_steps == 0 {
            s.base_frozen = 0;
            if allow_base {
                if s.base <= 0 {
                    if stall <= 0 { return; }
                    if s.base_warm == 0 || stall < s.base_min { s.base_min = stall; }
                    s.base_warm += 1;
                    if s.base_warm < 2 { return; }
                    s.base = s.base_min;
                } else {
                    let dt = dt.clamp(0, PSI_TAU);
                    s.base = (s.base.saturating_mul(PSI_TAU - dt)
                        .saturating_add(stall.saturating_mul(dt)).saturating_add(PSI_TAU / 2)) / PSI_TAU;
                    s.base = s.base.max(0);
                }
            }
        } else if allow_base { s.base_frozen = s.base_frozen.saturating_add(dt.max(0)); }
        if s.base <= 0 { return; }
        if s.th_steps > 0 && s.temp_m > 0 {
            s.psi_steps = 0; s.lend_until = s.now.saturating_add(c.psi_hold); return;
        }
        let mut budget = c.psi_gain;
        if c.down_max > 0 {
            let available = (c.down_max - s.th_steps.saturating_mul(c.th_step) - s.batt_cut).max(0);
            budget = budget.min(available);
        }
        let max_steps = budget / c.psi_step;
        if max_steps < 1 { s.psi_steps = 0; return; }
        if stall > s.base.saturating_mul(2).saturating_add(30) {
            s.psi_steps = (s.psi_steps + 1).min(max_steps);
            s.lend_until = s.now.saturating_add(c.psi_hold);
        } else if s.now >= s.lend_until && s.psi_steps > 0
            && s.now.saturating_sub(s.back_until) >= c.psi_back {
            s.back_until = s.now; s.psi_steps -= 1;
        }
    }
    #[allow(clippy::too_many_arguments)]
    pub fn apply_cap(&mut self, c: &AdaptConfig, stall: i32, temp_m: i32, charging: bool,
                     capacity: i32, now: i32, dt: i32, allow_base: bool) {
        let s = &mut self.state;
        s.now = now; s.stall = stall.max(0); s.temp_m = temp_m; s.charging = charging;
        s.capacity = capacity; s.batt_cut = batt_cut_pct(capacity, charging, c);
        Self::thermal(s, c, temp_m);
        Self::psi(s, c, stall, dt, allow_base);
        s.chg_on = c.chg && charging; s.chg_pct = if s.chg_on { c.chg_pct } else { 0 };
        let raw = s.psi_steps.saturating_mul(c.psi_step)
            .saturating_sub(s.th_steps.saturating_mul(c.th_step)).saturating_sub(s.batt_cut);
        s.delta = raw.clamp(-c.down_max, c.up_max);
    }
    #[allow(clippy::too_many_arguments)]
    pub fn apply_gated(&mut self, c: &AdaptConfig, stall: i32, temp_m: i32, charging: bool,
                       now: i32, dt: i32, allow_base: bool) {
        self.apply_cap(c, stall, temp_m, charging, -1, now, dt, allow_base)
    }
    pub fn apply(&mut self, c: &AdaptConfig, stall: i32, temp_m: i32, charging: bool,
                 now: i32, dt: i32) { self.apply_gated(c, stall, temp_m, charging, now, dt, true); }
    /// Advance from a real sampler observation. `advance=false` samples are
    /// intentionally discarded from step state (game/full/screen handoff).
    #[allow(clippy::too_many_arguments)]
    pub fn tick(&mut self, c: &AdaptConfig, now: i32, stall: i32, temp_m: i32,
               charging: bool, capacity: i32, allow_base: bool, advance: bool,
               screen_off: bool) -> bool {
        let old = (self.state.delta, self.state.chg_on, self.state.chg_pct);
        let dt = self.last_tick.map_or(0, |v| now.saturating_sub(v).clamp(0, 120));
        self.last_tick = Some(now);
        if screen_off {
            self.state.now = now; self.state.temp_m = temp_m; self.state.stall = 0;
            self.state.psi_steps = 0; self.state.batt_cut = 0; self.state.charging = false;
            self.state.capacity = -1; self.state.chg_on = false; self.state.chg_pct = 0;
            Self::thermal(&mut self.state, c, temp_m);
            let d = -(self.state.th_steps * c.th_step);
            self.state.delta = d.max(-c.down_max); return old != (self.state.delta, false, 0);
        }
        if !advance {
            self.state.stall = stall.max(0); self.state.temp_m = temp_m; self.state.charging = charging;
            self.state.capacity = capacity; self.state.psi_steps = 0; self.state.th_steps = 0;
            self.state.lend_until = 0; self.state.back_until = 0; self.state.cool_until = 0;
            self.state.delta = 0; self.state.chg_on = false; self.state.chg_pct = 0; self.state.batt_cut = 0;
            return old != (0, false, 0);
        }
        self.apply_cap(c, stall, temp_m, charging, capacity, now, dt, allow_base);
        old != (self.state.delta, self.state.chg_on, self.state.chg_pct)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn cfg() -> AdaptConfig { AdaptConfig { psi:true,psi_gain:10,psi_step:5,psi_hold:30,psi_back:15,
        th:true,th_high:75,th_low:68,th_step:5,th_max:25,th_back:20,chg:true,chg_pct:95,
        up_max:15,down_max:30,batt:true,batt_low:20,batt_low_cut:5,batt_crit:10,batt_crit_cut:10 } }
    #[test] fn psi_sequence_matches_reference() {
        let mut a=AdaptController::default(); let c=cfg();
        a.apply_cap(&c,10,40000,false,100,5,5,true); assert_eq!(a.state.base,0);
        a.apply_cap(&c,50,40000,false,100,10,5,true); assert_eq!(a.state.base,10);
        a.apply_cap(&c,100,40000,false,100,15,5,true); assert_eq!(a.state.psi_steps,1);
        a.apply_cap(&c,100,40000,false,100,20,5,true); assert_eq!(a.state.psi_steps,2);
        a.apply_cap(&c,0,40000,false,100,55,5,true); assert_eq!(a.state.psi_steps,1);
    }
    #[test] fn thermal_battery_charge_and_gates() {
        let c=cfg(); let mut a=AdaptController::default();
        a.apply_cap(&c,0,80000,false,9,1,1,true);
        assert_eq!((a.state.th_steps,a.state.batt_cut,a.state.delta),(1,15,-20));
        a.apply_cap(&c,0,70000,true,9,2,1,true); assert_eq!((a.state.batt_cut,a.state.chg_pct),(0,95));
        a.tick(&c,3,900,40000,false,50,false,false,false); assert_eq!(a.delta(),0);
    }
    #[test] fn cancel_preserves_learning_reset_does_not() {
        let c=cfg(); let mut a=AdaptController::default(); a.apply(&c,10,40000,false,1,1);
        a.apply(&c,20,40000,false,2,1); let base=a.state.base; a.cancel(); assert_eq!(a.state.base,base);
        a.reset(); assert_eq!(a.state,AdaptState::default());
    }
    #[test] fn thermal_type_filter_trip_priority() {
        assert!(thermal_type_ok("CPU-0")); assert!(!thermal_type_ok("cpu-hw-trip-0")); assert!(!thermal_type_ok("vbat"));
    }
}
