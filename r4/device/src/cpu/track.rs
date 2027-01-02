// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0
//! Foreground comparisons use the current Max, not a cached vendor baseline.
//! This memory can veto a sample or label a change. It cannot authorize a
//! write, supply a restoration value, or suspend a policy for an entire app.
use super::{Engine, Id, Node, Policy};

#[derive(Clone, Copy, Default)]
pub(crate) struct Track {
    last: Option<(Id, i64, u32)>,
    bottom: bool,
    recovery: u8,
}

impl Track {
    pub(crate) fn interrupt(&mut self) {
        self.last = None;
        self.recovery = 0;
    }

    /// Return (veto, observed value change). A transient hardware-floor clamp
    /// must really have ended, but a legal, stable sub-peak is also a recovery.
    pub(super) fn observe(&mut self, node: Node, p: &Policy, owned: bool) -> (bool, bool) {
        let key = (node.id, node.raw, p.members);
        let previous = self.last.replace(key);
        let changed = previous.is_some_and(|old| old != key);
        let replaced = previous.is_some_and(|(id, _, mask)| id != node.id || mask != p.members);
        if !owned && node.raw <= p.hw_min {
            self.bottom = true;
            self.recovery = 0;
        } else if self.bottom {
            if previous != Some(key) || owned || !p.frequencies.contains(&node.raw)
                || p.boost.contains(&node.raw) || node.raw > p.hw_max {
                self.recovery = 0;
            } else {
                self.recovery += 1;
                if self.recovery >= 2 {
                    self.bottom = false;
                    self.recovery = 0;
                }
            }
        }
        (self.bottom || replaced, changed && !owned)
    }
    pub(super) fn written(&mut self, node: Node, p: &Policy, actual: Option<i64>) {
        self.last = actual.map(|v| (node.id, v, p.members));
        self.recovery = 0;
    }
}
impl Engine {
    /// Context changes reset dwell/observations, not the hardware floor guard.
    pub fn foreground_context(&mut self, key: u64) -> bool {
        if self.context == Some(key) { return false; }
        self.context = Some(key);
        self.reset_cpu_observations();
        true
    }
    pub(crate) fn forget_positions(&mut self) {
        for t in &mut self.tracks { t.interrupt(); }
    }
}
