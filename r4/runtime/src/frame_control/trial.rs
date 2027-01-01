// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0
//! A lower ceiling is a probe, not a commitment. Two consecutive comparable
//! windows must confirm the ceiling in force before another step, and a probe
//! that had to be returned pauses the next downward one for a bounded time.
//! Relaxation, handback and every error path bypass this module on purpose:
//! frame debt is never delayed by a bookkeeping rule.
use crate::threads::pressure::Load;

/// Consecutive confirming windows needed before another downward step.
const RUN: u8 = 2;
/// Dwell since the last adjustment before another downward step.
const DWELL_MS: i64 = 2_000;
/// Pause after a probe had to be returned, and the ceiling of its growth.
const PAUSE_MS: i64 = 4_000;
const PAUSE_MAX_MS: i64 = 20_000;
/// Quiet time past the pause before an escalation is forgotten.
const FORGET_MS: i64 = 8_000;

/// The candidate domain's own execution shape. Loading screens and scene
/// transitions move it abruptly, so a window measured across that change is
/// not evidence about the ceiling that produced it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Probe {
    share: u16,
    peak: u16,
}

impl Probe {
    pub fn read(load: &Load, axis: usize) -> Self {
        Self {
            share: load.share[axis],
            peak: load.peak[axis],
        }
    }
    /// Same phase within a factor of two on both the domain's share and its
    /// largest single-thread residency. Ordinary sampling jitter stays well
    /// inside that; a loading screen or a cutscene does not.
    fn same_scene(self, other: Self) -> bool {
        let near = |a: u16, b: u16| u32::from(a.max(b)) <= 2 * u32::from(a.min(b).max(1));
        near(self.share, other.share) && near(self.peak, other.peak)
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) struct Ledger {
    run: u8,
    prior: Option<Probe>,
    pause: i64,
    until: i64,
}

impl Ledger {
    /// Fold one completed window into the run. Only a second consecutive clean
    /// window on a comparable workload counts as proof for a lower step, so a
    /// single fast window during loading cannot authorise one.
    pub fn confirm(&mut self, probe: Probe, clean: bool) -> bool {
        let comparable = clean && self.prior.is_none_or(|p| p.same_scene(probe));
        self.prior = Some(probe);
        self.run = if comparable {
            self.run.saturating_add(1)
        } else {
            0
        };
        self.run >= RUN
    }

    /// A probe was returned to a higher ceiling. The next downward trial waits.
    /// The wait grows for repeated failures, is bounded, and expires by itself,
    /// so normal trials resume without any external event.
    pub fn returned(&mut self, at: i64) {
        self.run = 0;
        self.pause = if self.pause == 0 {
            PAUSE_MS
        } else {
            (self.pause * 2).min(PAUSE_MAX_MS)
        };
        self.until = at.saturating_add(self.pause);
    }

    /// A lower step was written: the next one needs a fresh run of windows.
    pub fn stepped(&mut self) {
        self.run = 0;
    }

    /// True once the pause elapsed. A long quiet stretch clears an escalation.
    pub fn permitted(&mut self, at: i64) -> bool {
        if self.pause > 0 && at.saturating_sub(self.until) >= FORGET_MS {
            self.pause = 0;
        }
        at >= self.until
    }

    /// Dwell between adjustments, kept here so both downward gates are testable
    /// without a device or a frame source.
    pub fn dwell(since: i64, at: i64) -> bool {
        at.saturating_sub(since) >= DWELL_MS
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn probe(share: u16, peak: u16) -> Probe {
        Probe { share, peak }
    }

    #[test]
    fn one_fast_window_is_not_proof_but_two_are() {
        let mut l = Ledger::default();
        let p = probe(600, 250);
        assert!(
            !l.confirm(p, true),
            "the first window only sets the reference"
        );
        assert!(l.confirm(p, true));
        assert!(
            l.confirm(p, true),
            "a third confirming window keeps the proof"
        );
        l.stepped();
        assert!(!l.confirm(p, true), "a new ceiling starts a new run");
        assert!(l.confirm(p, true));
    }

    #[test]
    fn a_scene_change_restarts_the_run_without_forbidding_trials() {
        let mut l = Ledger::default();
        let loading = probe(1000, 250);
        let menu = probe(120, 40);
        assert!(!l.confirm(loading, true));
        assert!(
            !l.confirm(menu, true),
            "the workload changed between windows"
        );
        assert!(!l.confirm(menu, true));
        assert!(l.confirm(menu, true), "the new phase confirms on its own");
        // A window that does not support the ceiling is never proof either.
        assert!(!l.confirm(menu, false));
        assert!(!l.confirm(menu, true));
        assert!(l.confirm(menu, true));
    }

    #[test]
    fn returned_probes_pause_downward_steps_and_the_pause_is_forgotten() {
        let mut l = Ledger::default();
        let p = probe(500, 200);
        assert!(l.permitted(0));
        l.returned(1_000);
        assert!(
            !l.permitted(4_999),
            "a returned probe pauses the next trial"
        );
        assert!(l.permitted(5_000));
        l.returned(6_000);
        assert!(!l.permitted(13_999), "a repeated failure waits longer");
        assert!(l.permitted(14_000));
        let mut l = Ledger::default();
        for n in 0..8 {
            l.returned(1_000 + n * 40_000);
        }
        assert_eq!(l.pause, PAUSE_MAX_MS, "the wait stays bounded");
        let until = l.until;
        assert!(!l.permitted(until - 1), "and it always expires on its own");
        assert!(l.permitted(until));
        assert!(l.permitted(until + FORGET_MS));
        assert_eq!(l.pause, 0, "a quiet stretch forgets the escalation");
        assert!(
            !l.confirm(p, true) && l.confirm(p, true),
            "trials resume normally"
        );
        assert!(l.confirm(p, true));
    }

    #[test]
    fn dwell_never_overflows_on_clock_jitter() {
        assert!(Ledger::dwell(1_000, 3_000));
        assert!(!Ledger::dwell(3_000, 1_000));
        assert!(!Ledger::dwell(0, i64::MIN));
    }
}
