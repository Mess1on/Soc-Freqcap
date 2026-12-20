// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0
//! Public scalar projection of the read-only fields used by batt_cut_pct.
//! This file is compiled verbatim by both sf-sensors and the ABI differential.
#![forbid(unsafe_code)]
use std::ffi::c_int;

pub fn sf_battery_step(
    capacity: c_int,
    charging: c_int,
    enabled: c_int,
    low: c_int,
    low_cut: c_int,
    critical: c_int,
    critical_cut: c_int,
) -> c_int {
    if enabled == 0 || charging != 0 || capacity < 0 {
        return 0;
    }
    let first = if capacity < low { low_cut } else { 0 };
    let second = if capacity < critical { critical_cut } else { 0 };
    first.saturating_add(second)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn equality_is_not_a_cut_and_charging_always_wins() {
        for (n, cut) in [(-1, 0), (0, 15), (9, 15), (10, 5), (19, 5), (20, 0), (100, 0)] {
            assert_eq!(sf_battery_step(n, 0, 1, 20, 5, 10, 10), cut);
            assert_eq!(sf_battery_step(n, 1, 1, 20, 5, 10, 10), 0);
            assert_eq!(sf_battery_step(n, 0, 0, 20, 5, 10, 10), 0);
        }
    }
}
