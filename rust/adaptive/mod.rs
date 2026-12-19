// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0
// Adapted from Soc-Freqcap src/adapt.c and src/adapt.h, © 2026 梦笙Mess1on & Ktwo.
//! Sensor-free transitions. The C caller supplies initialized, disjoint state and
//! settings; neither reference escapes a call. All flags retain C int semantics.
//! Use explicit wrapping at signed arithmetic boundaries to avoid unwinding over
//! FFI, including outside the daemon's bounded configuration and sensor ranges.

use std::ffi::c_int;

const PSI_TAU: c_int = 600;

#[repr(C)]
#[derive(Default)]
pub struct Config {
    psi: c_int,
    psi_gain: c_int,
    psi_step: c_int,
    psi_hold: c_int,
    psi_back: c_int,
    th: c_int,
    th_high: c_int,
    th_low: c_int,
    th_step: c_int,
    th_max: c_int,
    th_back: c_int,
    chg: c_int,
    chg_pct: c_int,
    up_max: c_int,
    down_max: c_int,
    batt: c_int,
    batt_low: c_int,
    batt_low_cut: c_int,
    batt_crit: c_int,
    batt_crit_cut: c_int,
}

#[repr(C)]
#[derive(Default)]
pub struct State {
    now: c_int,
    stall: c_int,
    base: c_int,
    base_warm: c_int,
    base_min: c_int,
    base_frozen: c_int,
    avg10x100: c_int,
    have_psi: c_int,
    psi_valid: c_int,
    temp_m: c_int,
    charging: c_int,
    psi_steps: c_int,
    th_steps: c_int,
    chg_on: c_int,
    chg_pct: c_int,
    delta: c_int,
    capacity: c_int,
    batt_cut: c_int,
    lend_until: c_int,
    back_until: c_int,
    cool_until: c_int,
}

const _: [(); 80] = [(); std::mem::size_of::<Config>()];
const _: [(); 84] = [(); std::mem::size_of::<State>()];

#[no_mangle]
pub extern "C" fn rs_ad_batt_cut_pct(capacity: c_int, charging: c_int, c: &Config) -> c_int {
    if c.batt == 0 || charging != 0 || capacity < 0 {
        return 0;
    }
    // Independent, strict thresholds: the critical cut stacks on the low one.
    let mut cut: c_int = 0;
    if capacity < c.batt_low {
        cut = c.batt_low_cut;
    }
    if capacity < c.batt_crit {
        cut = cut.wrapping_add(c.batt_crit_cut);
    }
    cut
}

#[no_mangle]
pub extern "C" fn rs_ad_step_thermal(a: &mut State, c: &Config, temp_m: c_int) {
    if c.th == 0 || c.th_step <= 0 || c.th_max < c.th_step {
        a.th_steps = 0;
        return;
    }
    let high = c.th_high.wrapping_mul(1000);
    let low = c.th_low.wrapping_mul(1000);
    if temp_m > 0 && (temp_m >= high || temp_m > low) {
        // The hysteresis band also cancels a pending cooldown.
        a.cool_until = 0;
        if temp_m >= high && a.th_steps < c.th_max / c.th_step {
            a.th_steps = a.th_steps.wrapping_add(1);
        }
        return;
    }

    // Missing sensor: release one step per interval, just as when cold.
    let next = a.now.wrapping_add(c.th_back);
    if a.cool_until == 0 {
        a.cool_until = next;
    }
    if a.now >= a.cool_until {
        if a.th_steps > 0 {
            a.th_steps = a.th_steps.wrapping_sub(1);
            a.cool_until = next;
        } else {
            a.cool_until = 0;
        }
    }
}

impl State {
    fn learn_base(&mut self, stall: c_int, dt: c_int) {
        if self.base <= 0 {
            // Warm up on the smaller of two strictly positive observations.
            if stall == 0 {
                return;
            }
            if self.base_warm == 0 || stall < self.base_min {
                self.base_min = stall;
            }
            self.base_warm = self.base_warm.wrapping_add(1);
            if self.base_warm >= 2 {
                self.base = self.base_min.max(0);
            }
        } else {
            let weighted = self
                .base
                .wrapping_mul(PSI_TAU.wrapping_sub(dt))
                .wrapping_add(stall.wrapping_mul(dt));
            self.base = (weighted.wrapping_add(PSI_TAU / 2) / PSI_TAU).max(0);
        }
    }

    fn tightening(&self, c: &Config) -> c_int {
        self.th_steps
            .wrapping_mul(c.th_step)
            .wrapping_add(self.batt_cut)
    }
}

#[no_mangle]
pub extern "C" fn rs_ad_step_psi(
    a: &mut State,
    c: &Config,
    stall: c_int,
    dt: c_int,
    allow_base: c_int,
) {
    if c.psi == 0 || c.psi_gain <= 0 || c.psi_step <= 0 {
        a.psi_steps = 0;
        return;
    }
    if stall < 0 {
        return; // A missing differential must not feed zero into the EMA.
    }

    if a.psi_steps == 0 {
        a.base_frozen = 0;
        if allow_base != 0 {
            a.learn_base(stall, dt);
        }
    } else if allow_base != 0 && a.psi_steps > 0 {
        a.base_frozen = a.base_frozen.wrapping_add(dt);
    }
    if a.base <= 0 {
        return;
    }
    if a.th_steps > 0 && a.temp_m > 0 {
        a.psi_steps = 0;
        a.lend_until = a.now.wrapping_add(c.psi_hold);
        return;
    }

    let mut budget = c.psi_gain;
    if c.down_max > 0 {
        let available = c.down_max.wrapping_sub(a.tightening(c));
        budget = budget.min(available.max(0));
    }
    let max_steps = budget / c.psi_step;
    if max_steps == 0 {
        a.psi_steps = 0;
    } else if stall > a.base.wrapping_mul(2).wrapping_add(30) {
        // A smaller nonzero budget prevents new loans but does not recall old ones.
        if a.psi_steps < max_steps {
            a.psi_steps = a.psi_steps.wrapping_add(1);
        }
        a.lend_until = a.now.wrapping_add(c.psi_hold);
    } else if a.now >= a.lend_until
        && a.psi_steps > 0
        && a.now.wrapping_sub(a.back_until) >= c.psi_back
    {
        a.back_until = a.now;
        a.psi_steps = a.psi_steps.wrapping_sub(1);
    }
}

#[no_mangle]
#[allow(clippy::too_many_arguments)] // Preserve adapt_apply_cap's argument list.
pub extern "C" fn rs_ad_apply_cap(
    a: &mut State,
    c: &Config,
    stall: c_int,
    temp_m: c_int,
    charging: c_int,
    capacity: c_int,
    now: c_int,
    dt: c_int,
    allow_base: c_int,
) {
    a.now = now;
    a.stall = stall.max(0);
    a.temp_m = temp_m;
    a.charging = charging;
    a.capacity = capacity;
    a.batt_cut = rs_ad_batt_cut_pct(capacity, charging, c);
    rs_ad_step_thermal(a, c, temp_m);
    // PSI sees this tick's cuts and the *raw* differential, not a.stall.
    rs_ad_step_psi(a, c, stall, dt, allow_base);
    a.chg_on = c_int::from(c.chg != 0 && charging != 0);
    a.chg_pct = if a.chg_on != 0 { c.chg_pct } else { 0 };
    let loan = a.psi_steps.wrapping_mul(c.psi_step);
    a.delta = loan
        .wrapping_sub(a.tightening(c))
        .min(c.up_max)
        .max(c.down_max.wrapping_neg());
}

#[no_mangle]
pub extern "C" fn rs_ad_cancel(a: &mut State) {
    // Unlike reset, preserve baseline learning, last observations and clock.
    a.psi_steps = 0;
    a.base_frozen = 0;
    a.th_steps = 0;
    a.lend_until = 0;
    a.back_until = 0;
    a.cool_until = 0;
    a.delta = 0;
    a.chg_on = 0;
    a.chg_pct = 0;
    a.batt_cut = 0;
}

#[cfg(test)]
mod tests {
    use super::*;

    fn config() -> Config {
        Config {
            psi: 1,
            psi_gain: 10,
            psi_step: 5,
            psi_hold: 30,
            psi_back: 15,
            th: 1,
            th_high: 75,
            th_low: 68,
            th_step: 5,
            th_max: 25,
            th_back: 20,
            chg: 1,
            chg_pct: 95,
            up_max: 15,
            down_max: 30,
            batt: 1,
            batt_low: 20,
            batt_low_cut: 5,
            batt_crit: 10,
            batt_crit_cut: 10,
        }
    }

    #[test]
    fn battery_thresholds_and_charging_floor() {
        let mut c = config();
        c.down_max = 8;
        let mut a = State::default();
        for (level, cut) in [(-1, 0_i32), (20, 0), (19, 5), (10, 5), (9, 15)] {
            rs_ad_apply_cap(&mut a, &c, -1, 0, 0, level, 10, 5, 1);
            assert_eq!((a.batt_cut, a.delta), (cut, -cut.min(8)));
        }
        rs_ad_apply_cap(&mut a, &c, -1, 0, 2, 1, 15, 5, 1);
        assert_eq!((a.charging, a.chg_on, a.chg_pct, a.batt_cut), (2, 1, 95, 0));
    }

    #[test]
    fn warmup_and_strict_trigger() {
        let c = config();
        let mut a = State::default();
        for stall in [-1, 0, 10, 0] {
            rs_ad_step_psi(&mut a, &c, stall, 5, 1);
        }
        assert_eq!((a.base_warm, a.base), (1, 0));
        rs_ad_step_psi(&mut a, &c, 50, 5, 1);
        assert_eq!((a.base, a.psi_steps), (10, 0));
        rs_ad_step_psi(&mut a, &c, 129, 5, 1);
        assert_eq!((a.base, a.psi_steps), (11, 1));
        rs_ad_step_psi(&mut a, &c, 400, 5, 0);
        assert_eq!((a.base, a.base_frozen, a.psi_steps), (11, 0, 2));
    }

    #[test]
    fn invalid_stall_freezes_even_when_hot() {
        let c = config();
        let mut a = State::default();
        rs_ad_apply_cap(&mut a, &c, 40, 60000, 0, 75, 5, 5, 1);
        rs_ad_apply_cap(&mut a, &c, 400, 60000, 0, 75, 10, 5, 1);
        rs_ad_apply_cap(&mut a, &c, -1, 75000, 0, 75, 15, 5, 1);
        assert_eq!((a.stall, a.base, a.th_steps, a.psi_steps), (0, 40, 1, 1));
        rs_ad_apply_cap(&mut a, &c, 400, 74000, 0, 75, 20, 5, 1);
        assert_eq!((a.psi_steps, a.delta, a.lend_until), (0, -5, 50));
    }

    #[test]
    fn cooling_restarts_after_hysteresis_and_sensor_loss() {
        let c = config();
        let mut a = State::default();
        for (now, temp, steps, deadline) in [
            (10, 75000, 1, 0),
            (15, 68000, 1, 35),
            (30, 68001, 1, 0),
            (35, 0, 1, 55),
            (55, 0, 0, 75),
            (75, 0, 0, 0),
        ] {
            a.now = now;
            rs_ad_step_thermal(&mut a, &c, temp);
            assert_eq!((a.th_steps, a.cool_until), (steps, deadline));
        }
    }

    #[test]
    fn budget_and_delayed_repayment() {
        let mut c = config();
        c.down_max = 19;
        c.up_max = 8;
        let mut a = State {
            base: 30,
            ..State::default()
        };
        rs_ad_apply_cap(&mut a, &c, 300, 0, 0, 4, 100, 5, 0);
        assert_eq!((a.psi_steps, a.delta), (0, -15));
        for now in [105, 110] {
            rs_ad_apply_cap(&mut a, &c, 300, 0, 0, 80, now, 5, 0);
        }
        assert_eq!((a.psi_steps, a.delta, a.lend_until), (2, 8, 140));
        for (now, steps) in [(139, 2), (140, 1), (154, 1), (155, 0)] {
            rs_ad_apply_cap(&mut a, &c, 0, 0, 0, 80, now, 5, 1);
            assert_eq!(a.psi_steps, steps);
        }
        assert_eq!(a.base_frozen, 20);
        rs_ad_cancel(&mut a);
        assert_eq!((a.base, a.base_frozen, a.back_until), (30, 0, 0));
    }
}
