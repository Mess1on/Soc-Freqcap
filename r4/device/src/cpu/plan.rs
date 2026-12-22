// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0
//! Pure selection on a validated OPP table. No permission to submit a node.
use super::Policy;

pub(super) fn select(p: &Policy, current: i64, base: i64, half_step: bool, extra: Option<i64>) -> i64 {
    if half_step && current > base {
        let midpoint = current - (current - base) / 2;
        return p.snap(midpoint.min(current - 1)).unwrap_or(base).max(base);
    }
    if current == base {
        return extra.filter(|&v| v > 0 && v < base && v * 100 >= base * 90 && p.snap(v) == Some(v))
            .unwrap_or(base);
    }
    base
}
