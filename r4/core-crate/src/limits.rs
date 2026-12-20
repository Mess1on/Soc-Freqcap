// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0
//! Pure R3 policy projections. CPU clocks are kHz; GPU clocks are Hz.
use crate::{down_ceiling, gpu_frequency};

#[derive(Debug, Default, Clone, Copy)]
pub struct CpuInput {
    pub hw: i64,
    pub dynamic: i64,
    pub raw: i64,
    pub cat_cap: i64,
    pub cat_raw: i64,
    pub pct: i32,
    pub tier: i32,
    pub app_big: i32,
    pub app_little: i32,
    pub app_pct: i32,
    pub screen_off: bool,
    pub strategy: i32,
    pub ai_fixed: i32,
}

/// The hardware peak, not the last limit, is the denominator. Inputs `raw` and
/// `dynamic` incorporate the vendor bound and any previously validated profile.
pub fn cpu_goal(opps: &[u8], i: CpuInput) -> i64 {
    if !(1..=100).contains(&i.pct) { return 0; }
    let mut pct = i.pct;
    let app = match i.tier & 3 {
        0 if i.app_big > 0 => i.app_big,
        3 if i.app_little > 0 => i.app_little,
        _ => i.app_pct,
    };
    if !i.screen_off && app > 0 { pct = pct.min(app); }
    if i.strategy == 0 && i.ai_fixed > 0 { pct = pct.min(i.ai_fixed); }
    let cat = if !i.screen_off && i.cat_cap > 0 { i.cat_raw } else { 0 };
    down_ceiling(opps, i.hw, i.raw, pct, i.dynamic, cat)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GpuPlan {
    Invalid,
    Reject { requested: i64 },
    Cap { requested: i64, target: i64 },
}

/// Preserve R3's ceiling guards. The raw OPP lookup may yield `low` when no
/// candidate fits. That fallback must *not* be used as permission to overshoot.
pub fn gpu_plan(table: &[i64], top: i64, low: i64, pct: i32, requested: i64, proposed: i64) -> GpuPlan {
    if !(1..=100).contains(&pct) || !(1..=10_000_000_000).contains(&top) {
        return GpuPlan::Invalid;
    }
    let requested = requested.min(top * i64::from(pct) / 100);
    let target = if proposed > requested {
        gpu_frequency(table, top, low, pct)
    } else {
        proposed
    };
    if target <= 0 || target > requested {
        GpuPlan::Reject { requested }
    } else {
        GpuPlan::Cap { requested, target }
    }
}

/// Zero in the frequency node is an unlimited sentinel; zero in a power-level
/// table is an index. A numerically larger index is the **lower** ceiling.
pub fn gpu_already_limited(current: i64, target: i64, index: bool) -> bool {
    if index { current >= target } else { current > 0 && current <= target }
}

pub fn gpu_floor_blocks(live: i64, mhz: bool, minimum: i64, target: i64) -> bool {
    let floor = if mhz && (1..=10_000).contains(&live) { live * 1_000_000 } else { live };
    floor < 0 || (floor > 0 && target <= floor && floor > minimum)
}

pub fn gpu_index(hz: &[i64], ids: &[i32], q: i64, op: i32) -> i64 {
    let n = hz.len().min(ids.len()).min(64);
    if n == 0 { return if op == 1 { 0 } else { -1 }; }
    let pos = hz[..n].iter().position(|&f| f <= q);
    match op {
        1 => pos.unwrap_or(n-1) as i64,
        2 => pos.map_or(-1, |k| i64::from(ids[k])),
        _ => ids[..n].iter().position(|&v| i64::from(v) == q).map_or(-1, |k| hz[k]),
    }
}
