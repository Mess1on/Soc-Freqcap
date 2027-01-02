// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0
//! Execution proposals only. No Engine, journal, live frequency reads or writes.
use crate::{config::Config, mono_ms};
use sf_device::{Outcome, Policy, Status};

fn random_u64() -> u64 {
    // Read-only kernel entropy. Failure is handled by a deterministic fallback;
    // this path never changes permissions or writes an unrelated node.
    let mut bytes=[0_u8;8];
    let p=std::path::Path::new("/dev/urandom");
    if let Ok(mut f)=std::fs::File::open(p) {
        use std::io::Read;
        if f.read_exact(&mut bytes).is_ok() { return u64::from_ne_bytes(bytes); }
    }
    let now=mono_ms() as u64;
    now.rotate_left(17) ^ (std::process::id() as u64).wrapping_mul(0x9e3779b97f4a7c15)
}

fn random_between(min:i64,max:i64)->i64 {
    if min>=max {return min;}
    min + (random_u64() % ((max-min+1) as u64)) as i64
}

#[derive(Clone,Copy,Default)]
struct RandomDrop { base:i64, last:i64, until:i64, members:u32 }

impl RandomDrop {
    fn begin(c:&Config, p:&Policy, base:i64, now:i64)->Self {
        let wait=random_between(i64::from(c.cpumax_random_wait_min_s),i64::from(c.cpumax_random_wait_max_s));
        Self { base, last:now, until:now.saturating_add(wait*1000), members:p.members }
    }

    fn continuous(self, p:&Policy, base:i64, now:i64)->bool {
        self.base==base && base>0 && self.members==p.members && self.until>0
            && (0..=1500).contains(&now.saturating_sub(self.last))
    }

    // Draw from legal OPPs rather than rounding past the maximum allowed drop.
    fn extra(self, p:&Policy, pct:i32)->Option<i64> {
        let freqs=&p.frequencies;
        let low=freqs.partition_point(|&v|v*100 < self.base*i64::from(100-pct));
        let high=freqs.partition_point(|&v|v<self.base);
        if low>=high {return None;}
        Some(freqs[random_between(low as i64,high as i64-1) as usize])
    }
}

#[derive(Clone, Copy, Default)]
pub(super) struct CpuPlan {
    dwell: RandomDrop,
    goal: i64,
    retry_at: i64,
    // No permission is cached. A source veto differs from an in-flight write.
    denied: Option<(u32, i64)>,
    failures: u8,
    quiet: Option<QuietWake>,
}

#[derive(Clone, Copy, Default)]
pub(super) struct Gate {
    /// Ordinary half-step patrol is allowed for this submission.
    pub half_step: bool,
    /// Random extra drop is allowed (already includes the optional quiet gate).
    pub random: bool,
}

#[derive(Debug, PartialEq, Eq)]
pub(super) enum Proposal {
    Waiting,
    Backoff,
    Patrol { half_step: bool, extra: Option<i64> },
}

/// Only the event subscription can change. Never an actuator target or a
/// baseline. A higher observation, especially a return to peak, still wakes
/// the owner. The ordinary full deadline includes all original checks.
#[derive(Clone, Copy)]
struct QuietWake {
    at: i64, effective: i64, members: u32, peak: i64, expired: bool, streak: u8,
}
impl CpuPlan {
    pub fn quiet_threshold(&mut self, p:&Policy, now:i64, why:&str, value:Option<i64>, safe:bool)->Option<u32>{
        let old=self.quiet.take();
        let current=value?;
        if !safe || self.goal<=0 || current<=self.goal || current>=p.hw_max || now<=0 || p.members==0
            || !self.retry_peak(p) || !p.frequencies.contains(&current) {return None;}
        let same=old.filter(|x|x.members==p.members && x.peak==p.hw_max && x.effective==current
            && (1..=1000).contains(&now.saturating_sub(x.at)));
        let expired=match why {
            "msm_vote"=>false,
            "fqm_expired"|"fqm_deferred"=>true,
            // Between actual decisions nothing can add evidence or renew the lease.
            "-" if now<self.retry_at=>{self.quiet=same;return same.filter(|x|x.streak>=3).map(|x|x.effective as u32);},
            _=>return None,
        };
        let streak=same.filter(|x|x.expired==expired).map_or(1,|x|x.streak.saturating_add(1));
        self.quiet=Some(QuietWake{at:now,effective:current,members:p.members,peak:p.hw_max,expired,streak});
        (streak>=3).then_some(current as u32)
    }

    pub fn remember_denial(&mut self,p:&Policy, o:Outcome, why:&str) {
        self.denied = (o.status==Status::Pending && !o.submitted && o.target==self.goal
            && matches!(why,"msm_vote"|"fqm_expired"|"fqm_deferred"|"fqm_missing"|"fqm_mismatch")
            && o.actual.is_some_and(|v|v>self.goal && v<p.hw_max))
            .then_some((p.members,p.hw_max));
    }
    pub fn forget_denial(&mut self) {self.denied=None; self.quiet=None;}
    pub fn retry_peak(&self,p:&Policy)->bool { self.denied==Some((p.members,p.hw_max)) }
    /// A deadline that could fall within a normal poll + extension is a veto.
    /// No change to the timing, entropy or ownership of an extra drop.
    pub(super) fn clear_for_wait(&self,now:i64)->bool {
        self.dwell.until==0 || (now>0 && self.dwell.until.saturating_sub(now)>1100)
    }
    pub fn clear_dwell(&mut self) { self.dwell = RandomDrop::default(); }

    pub fn propose(&mut self, c: &Config, p: &Policy, goal: i64, now: i64,
                   gate: Gate, holding: impl FnOnce() -> bool) -> Proposal {
        if self.goal != goal {
            *self = Self { goal, ..Self::default() };
        }
        let dwell = std::mem::take(&mut self.dwell);
        let mut extra = None;
        if gate.random && c.cpumax_random_drop_pct > 0 && now > 0
            && dwell.continuous(p, goal, now) && holding() {
            if now < dwell.until {
                self.dwell = RandomDrop { last: now, ..dwell };
                return Proposal::Waiting;
            }
            extra = dwell.extra(p, c.cpumax_random_drop_pct);
        }
        if now < self.retry_at { return Proposal::Backoff; }
        Proposal::Patrol { half_step: gate.half_step && c.cpumax_half_step, extra }
    }

    pub fn record(&mut self, c: &Config, p: &Policy, now: i64, gate: Gate,
                  outcome: Outcome, owned: impl FnOnce() -> bool) {
        if gate.random && c.cpumax_random_drop_pct > 0 && now > 0 && outcome.target == self.goal
            && outcome.actual == Some(self.goal) && matches!(outcome.status, Status::Applied | Status::Matched)
            && owned() {
            self.dwell = RandomDrop::begin(c, p, self.goal, now);
        }
        match outcome.status {
            Status::Rejected | Status::Locked | Status::Unconfirmed => {
                self.failures = (self.failures + 1).min(5);
                self.retry_at = now.saturating_add(150 << self.failures);
            }
            Status::Pending => self.retry_at = now.saturating_add(250),
            _ => {
                self.failures = 0;
                // A completed ordinary cap does not lock out a later vendor
                // edge. Keep spacing for a user-selected partial ramp only.
                self.retry_at = if outcome.submitted && outcome.target>self.goal {
                    now.saturating_add(150)
                } else { 0 };
            }
        }
    }
}

#[cfg(test)]
#[test]
fn additional_wait_may_not_cross_a_random_drop_deadline(){
    let mut p=CpuPlan::default();assert!(p.clear_for_wait(500));
    p.dwell.until=2500;
    assert!(p.clear_for_wait(1300));assert!(!p.clear_for_wait(1400));assert!(!p.clear_for_wait(2500));
    assert!(!p.clear_for_wait(2600));assert!(!p.clear_for_wait(0));
}
