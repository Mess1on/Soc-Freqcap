// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0
//! Preserve the historical CLI/Kin projection independently of the actual
//! transaction. A plan is not a submission, nor a submission a final match.
use super::ControlAction;
use sf_device::{Outcome, Status};
use std::fmt::Write;

#[derive(Clone, Copy)]
pub(super) struct Report {
    pub goal: i64,
    pub result: &'static str,
    plan: i64,
    device: Option<Status>,
    submitted: bool,
}

impl Default for Report {
    fn default() -> Self { Self::idle(0, "inactive") }
}

fn label(status: Status) -> &'static str {
    match status {
        Status::Applied => "applied", Status::Matched => "matched", Status::Lower => "lower",
        Status::Floor => "floor", Status::Pending => "pending", Status::Locked => "locked",
        Status::Rejected => "rejected", Status::Unsupported => "unsupported",
        Status::Unconfirmed => "unconfirmed",
    }
}

impl Report {
    pub fn idle(goal: i64, result: &'static str) -> Self {
        Self { goal, result, plan: 0, device: None, submitted: false }
    }

    pub fn gpu(goal: i64, o: Outcome) -> Self {
        let result = match o.status {
            Status::Applied => "matched", Status::Unsupported => "inactive", other => label(other),
        };
        Self { goal, result, plan: o.target, device: Some(o.status), submitted: o.submitted }
    }

    pub fn cpu(goal: i64, o: Outcome) -> Self {
        let mut r = Self::gpu(goal, o);
        // Only the CPU ABI projects an intermediate write against the final ceiling.
        if o.actual.is_some_and(|a| a > goal) { r.result = "pending"; }
        else if o.actual.is_some_and(|a| a < goal) { r.result = "lower"; }
        r
    }

    pub(super) fn applied_value(&self)->Option<i64>{
        (self.submitted && self.device==Some(Status::Applied)).then_some(self.plan)
    }

    fn progress(&self, actual: i64, result: &str) -> &'static str {
        match self.device {
            Some(Status::Floor | Status::Locked | Status::Rejected | Status::Unsupported) => "blocked",
            Some(Status::Unconfirmed) => "unconfirmed",
            Some(Status::Pending) => "pending",
            None if matches!(result, "floor" | "invalid" | "rejected") => "blocked",
            None if result == "inactive" => "inactive",
            None if result == "pending" => "pending",
            _ if actual <= 0 || result == "unconfirmed" => "unconfirmed",
            Some(Status::Applied | Status::Matched) if actual != self.plan => "unconfirmed",
            _ if actual == self.goal && result == "matched" => "matched",
            _ if actual > self.goal => "pending",
            Some(Status::Applied) if actual == self.plan && actual < self.goal => "extra",
            _ if actual < self.goal => "lower",
            _ => "pending",
        }
    }

    /// This is a per-frame receipt. Never replay a previous submit on Hold.
    pub fn append(&self, out: &mut String, cpu: Option<u32>, action: ControlAction,
                  max: i64, result: &str) {
        let (plan, device, submitted, progress) = match action {
            ControlAction::Hold => (0, "inactive", false, "hold"),
            ControlAction::Handoff => (0, "inactive", false, "inactive"),
            ControlAction::Apply | ControlAction::Standby => (self.plan, self.device.map_or("skipped", label),
                                     self.submitted, self.progress(max, result)),
        };
        let sent = u8::from(submitted);
        if let Some(i) = cpu {
            let _ = writeln!(out, "cpu_plan_{i}={plan}\ncpu_device_{i}={device}\ncpu_submitted_{i}={sent}\ncpu_convergence_{i}={progress}");
        } else {
            let _ = writeln!(out, "gpu_plan={plan}\ngpu_device={device}\ngpu_submitted={sent}\ngpu_convergence={progress}");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn firmware_reason_is_not_the_cpu_compatibility_projection() {
        for status in [Status::Locked, Status::Floor, Status::Rejected, Status::Unconfirmed, Status::Pending] {
            let o = Outcome { status, actual: Some(2400), target: 1800, submitted: false };
            let cpu = Report::cpu(1800, o);
            assert_eq!(cpu.result, "pending");
            assert_eq!(cpu.device, Some(status));
            assert_eq!(Report::gpu(1800, o).result, label(status));
        }
        let r = Report::cpu(1800, Outcome { status: Status::Applied, target: 2100,
                                          actual: Some(2100), submitted: true });
        assert_eq!(r.progress(2100, r.result), "pending");
        assert_eq!(r.progress(2350, r.result), "unconfirmed");
    }
}
