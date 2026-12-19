// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0
//! R4 core policy logic.
//!
//! This module has no C ABI, device I/O, sysfs access or mutable global state.
//! Platform adapters may call it, but the business decisions live here.

#![forbid(unsafe_code)]

mod limits;
pub use limits::*;

const MAX_FREQ: i64 = 10_000_000;

/// Parse the numeric prefix accepted by the historical frequency-table reader.
pub fn frequencies(bytes: &[u8]) -> impl Iterator<Item = i64> + '_ {
    bytes[..bytes.len().min(4095)]
        .split(|b| matches!(b, b' ' | b'\t' | b'\n'))
        .map(|token| {
            token
                .iter()
                .take_while(|b| b.is_ascii_digit())
                .fold(0_i64, |n, &b| {
                    n.saturating_mul(10).saturating_add(i64::from(b - b'0'))
                })
        })
        .filter(|&v| v > 0)
}

/// Calculate a strict upper ceiling and choose the greatest real OPP not above it.
pub fn down_ceiling(
    opps: &[u8],
    hardware_max: i64,
    vendor_max: i64,
    pct: i32,
    dynamic: i64,
    category: i64,
) -> i64 {
    if !(1..=100).contains(&pct)
        || !(1..=MAX_FREQ).contains(&hardware_max)
        || opps.len() >= 4095
    {
        return 0;
    }
    let mut limit = hardware_max * i64::from(pct) / 100;
    if vendor_max > 0 {
        limit = limit.min(vendor_max);
    }
    for value in [dynamic, category] {
        if value > 0 {
            limit = limit.min(value);
        }
    }
    // R3 writes reject the whole table if even one token is malformed.
    // The permissive prefix reader is only for older preview and gap operations.
    let mut best = 0;
    for token in opps.split(u8::is_ascii_whitespace).filter(|v| !v.is_empty()) {
        if token.len() > 8 || !token.iter().all(u8::is_ascii_digit) {
            return 0;
        }
        let freq = token.iter().fold(0_i64, |n, &b| n * 10 + i64::from(b - b'0'));
        if !(1..=MAX_FREQ).contains(&freq) {
            return 0;
        }
        if freq <= limit {
            best = best.max(freq);
        }
    }
    best
}

/// Select an OPP at or below `want`; `prior` is retained when no match exists.
pub fn select_frequency(opps: &[u8], want: i64, prior: i64, nearest: bool) -> i64 {
    if want <= 0 {
        return prior;
    }
    let mut best = prior;
    for freq in frequencies(opps) {
        if nearest {
            if best <= 0 || (freq.abs_diff(want), freq) < (best.abs_diff(want), best) {
                best = freq;
            }
        } else if freq <= want && freq > best {
            best = freq;
        }
    }
    best
}

/// Return the `gap`-th distinct OPP strictly below `from`.
pub fn gap_down(opps: &[u8], from: i64, gap: i32) -> i64 {
    if !(1..=96).contains(&gap) || from <= 0 {
        return 0;
    }
    let mut values = [0_i64; 96];
    let mut count = 0;
    for freq in frequencies(opps) {
        if freq >= from || values[..count].contains(&freq) {
            continue;
        }
        if count == values.len() {
            break;
        }
        values[count] = freq;
        count += 1;
    }
    values[..count].sort_unstable_by(|a, b| b.cmp(a));
    values.get((gap - 1) as usize).copied().unwrap_or(0)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DownAction {
    Invalid,
    KeepLower,
    KeepEqual,
    Lower,
    BlockedByFloor,
}

/// Decide whether a Max write is safe. This function never raises a limit.
pub fn down_action(
    current: i64,
    floor: i64,
    target: i64,
    hardware_min: i64,
    hardware_max: i64,
) -> DownAction {
    if hardware_min <= 0
        || hardware_max <= hardware_min
        || hardware_max > MAX_FREQ
        || current < hardware_min
        || current > hardware_max
        || floor < hardware_min
        || floor > current
        || target <= hardware_min
        || target > hardware_max
    {
        return DownAction::Invalid;
    }
    if current < target {
        return DownAction::KeepLower;
    }
    if current == target {
        return DownAction::KeepEqual;
    }
    if floor >= target {
        return DownAction::BlockedByFloor;
    }
    DownAction::Lower
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct GpuPolicyInput {
    pub app_pct: i32,
    pub strategy: i32,
    pub fixed_pct: i32,
    pub global_pct: i32,
    pub screen_off: bool,
    pub category_pct: i32,
    pub smart_pct: i32,
    pub thermal_steps: i32,
    pub thermal_step: i32,
    pub battery_enabled: bool,
    pub battery_cut: i32,
    pub thermal_high: i32,
    pub temperature_milli: i32,
    pub thermal_protect: i32,
    pub charging: bool,
    pub charge_floor: i32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct GpuPolicyDecision {
    pub base_pct: i32,
    pub delta_pct: i32,
}

/// Merge GPU policy inputs. Every adjustment is a ceiling reduction except
/// the explicit charging floor, which is only allowed for a non-manual target.
pub fn gpu_policy(input: GpuPolicyInput) -> GpuPolicyDecision {
    let smart = input.strategy == 1;
    let manual = input.app_pct > 0;
    let mut base = if manual {
        input.app_pct
    } else if input.strategy == 0 && input.fixed_pct > 0 {
        input.fixed_pct
    } else {
        input.global_pct
    };
    if !manual && !input.screen_off && input.category_pct > 0 {
        base = base.min(input.category_pct);
    }
    if smart && input.smart_pct > 0 {
        base = base.min(input.smart_pct);
    }

    let mut delta = if input.battery_enabled && !manual {
        -input.battery_cut
    } else {
        0
    };
    if !smart {
        delta -= input.thermal_steps * input.thermal_step;
        if input.thermal_protect > 0 && input.temperature_milli >= input.thermal_protect * 1000 {
            delta -= input.thermal_step * 2;
        } else if input.thermal_high > 0
            && input.temperature_milli >= input.thermal_high * 1000
        {
            delta -= input.thermal_step;
        }
        if !manual && !input.screen_off && input.charging && delta >= 0 {
            base = base.max(input.charge_floor);
        }
    }
    GpuPolicyDecision { base_pct: base, delta_pct: delta }
}

/// Select a GPU frequency from a descending clock table by percentage.
pub fn gpu_frequency(table: &[i64], hardware_max: i64, low: i64, pct: i32) -> i64 {
    if table.is_empty() || !(1..=100).contains(&pct) || hardware_max <= 0 {
        return low;
    }
    let limit = (i128::from(hardware_max) * i128::from(pct) / 100) as i64;
    table
        .iter()
        .copied()
        .filter(|&hz| hz > 0 && hz <= limit)
        .max()
        .unwrap_or(low)
}

#[cfg(test)]
mod tests {
    use super::*;

    const BIG: &[u8] = b"768000 883200 1862400 1977600 2112000 2227200 2438400 4396800\n";

    #[test]
    fn cpu_ceiling_is_strict_and_monotonic() {
        assert_eq!(down_ceiling(BIG, 4_608_000, 4_396_800, 46, 0, 0), 2_112_000);
        assert_eq!(down_ceiling(BIG, 4_608_000, 4_396_800, 46, 2_438_400, 0), 2_112_000);
        assert_eq!(down_ceiling(BIG, 4_608_000, 4_396_800, 46, 0, 1_888_000), 1_862_400);
        for pct in 1..=100 {
            let goal = down_ceiling(BIG, 4_608_000, 4_396_800, pct, 0, 0);
            assert!(goal <= 4_608_000 * i64::from(pct) / 100);
        }
    }

    #[test]
    fn cpu_down_action_never_promotes() {
        assert_eq!(down_action(1_632_000, 883_200, 2_112_000, 768_000, 4_608_000), DownAction::KeepLower);
        assert_eq!(down_action(2_112_000, 883_200, 2_112_000, 768_000, 4_608_000), DownAction::KeepEqual);
        assert_eq!(down_action(4_396_800, 883_200, 2_112_000, 768_000, 4_608_000), DownAction::Lower);
        assert_eq!(down_action(4_396_800, 2_112_000, 2_112_000, 768_000, 4_608_000), DownAction::BlockedByFloor);
    }

    #[test]
    fn gpu_policy_only_tightens_non_manual_targets() {
        let normal = gpu_policy(GpuPolicyInput {
            app_pct: 0, strategy: 0, fixed_pct: 0, global_pct: 70, screen_off: false,
            category_pct: 60, smart_pct: 0, thermal_steps: 1, thermal_step: 5,
            battery_enabled: true, battery_cut: 3, thermal_high: 54, temperature_milli: 58_000,
            thermal_protect: 65, charging: false, charge_floor: 0,
        });
        assert_eq!(normal.base_pct, 60);
        // R3 gpu_target: -3 battery, -5 thermal step, -5 above high.
        assert_eq!(normal.delta_pct, -13);

        let manual = gpu_policy(GpuPolicyInput {
            app_pct: 80, strategy: 0, fixed_pct: 50, global_pct: 70, screen_off: false,
            category_pct: 30, smart_pct: 0, thermal_steps: 2, thermal_step: 5,
            battery_enabled: true, battery_cut: 10, thermal_high: 54, temperature_milli: 80_000,
            thermal_protect: 65, charging: true, charge_floor: 95,
        });
        assert_eq!(manual.base_pct, 80);
        assert_eq!(manual.delta_pct, -20);
    }

    #[test]
    fn gpu_table_does_not_overshoot() {
        let table = [1_200_000_000, 900_000_000, 600_000_000, 300_000_000];
        assert_eq!(gpu_frequency(&table, 1_200_000_000, 160_000_000, 50), 600_000_000);
        assert_eq!(gpu_frequency(&table, 1_200_000_000, 160_000_000, 10), 160_000_000);
    }
}
