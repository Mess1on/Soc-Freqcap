// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0
//! Execute a single sampled frame. Engine remains the sole frequency writer:
//! it owns the intent journal, pinned node/OPP/floor checks and actual readback.
//! Recovery is independent of permission to start another transaction.
use super::{
    decision::{Apply, Decision, GameIntent, Retraction},
    plan::{Gate, Proposal},
    quiet_sample, Config, ControlAction, CpuPlan, Daemon, Engine, Input, Owner, Paths, Pending,
    Policy, RandomEvidence, RandomTrial, Report, Scene, Stats,
};
use crate::lifecycle;
use policy_core::GpuPlan;
use sf_device::Outcome;
use std::{io, time::Duration};

pub(super) enum Axis {
    Cpu(usize),
    Gpu,
}

/// The closure receives the existing engine exactly once. Special sessions
/// retain their own per-write authorization callbacks inside that transaction.
/// Do not count withdrawal or handoff as an ordinary cap submission.
pub(super) fn submit(
    engine: &mut Engine,
    stats: &mut Stats,
    submitted: &mut [bool; 17],
    axis: Axis,
    transaction: impl FnOnce(&mut Engine) -> io::Result<Option<Outcome>>,
) -> io::Result<Option<Outcome>> {
    let outcome = transaction(engine)?;
    if let Some(r) = outcome {
        let (slot, count) = match axis {
            Axis::Cpu(id) => (id, &mut stats.cpu),
            Axis::Gpu => (16, &mut stats.gpu),
        };
        submitted[slot] = r.submitted;
        *count += u64::from(r.submitted);
    }
    Ok(outcome)
}

impl Daemon {
    fn before_submit(&mut self, p: &Paths) -> io::Result<bool> {
        if self.permitted(p) {
            return Ok(true);
        }
        self.revoke(p)?;
        Ok(false)
    }
    pub(super) fn release_all(&mut self, p: &Paths) -> io::Result<()> {
        if !self.owner.alive() {
            return Err(io::ErrorKind::AlreadyExists.into());
        }
        self.controls.release(p)?;
        self.threads.yield_tasks(p)?;
        self.release()?;
        Ok(())
    }
    fn revoke(&mut self, p: &Paths) -> io::Result<()> {
        self.action = ControlAction::Hold;
        self.plans.fill(CpuPlan::default());
        self.random = [None; 16];
        self.scene = Scene::Recovery;
        self.events.suspend();
        if self.owner.should_stop() {
            self.release_all(p)?;
        }
        Ok(())
    }
    pub(super) fn release(&mut self) -> io::Result<Pending> {
        self.release_with(false)
    }
    fn release_with(&mut self,quiet:bool) -> io::Result<Pending> {
        self.action = ControlAction::Handoff;
        if !self.owner.alive() {
            return Err(io::ErrorKind::AlreadyExists.into());
        }
        self.events.suspend();
        self.cpu = [Report::default(); 16];
        self.gpu = Report::default();
        self.gpu_request = 0;
        self.plans = [CpuPlan::default(); 16];
        self.random = [None; 16];
        self.retry_handoff = true;
        self.temporary = [None; 16];
        self.contact.reset();
        self.game_pending |= self.game_cap.take().is_some();
        let left = if quiet {self.e.dark_handoff()?} else {self.e.handoff()?};
        self.game_pending &= !left.is_empty();
        self.retry_handoff = !left.is_empty() && !left.only_masked();
        Ok(left)
    }
    pub(crate) fn finish_recording(mut self,p:&Paths)->io::Result<Pending>{
        self.events.suspend();
        lifecycle::clean_shutdown(&self.owner,&mut self.e)?;
        self.archive_usage(p);
        Ok(self.e.pending())
    }
    pub fn finish(mut self) -> io::Result<Pending> {
        self.events.suspend();
        lifecycle::clean_shutdown(&self.owner, &mut self.e)?;
        Ok(self.e.pending())
    }
    pub(super) fn authorized(
        owner: &Owner,
        cfg: &Config,
        stamp: Option<[u64; 9]>,
        p: &Paths,
    ) -> bool {
        !owner.should_stop() && cfg.valid_strategy() && stamp == Some(Config::identity(p))
    }
    pub(super) fn permitted(&self, p: &Paths) -> bool {
        Self::authorized(&self.owner, &self.cfg, self.stamp, p)
    }

    // None means authorization was revoked: abort the rest of this frame,
    // including GPU. Some(false) is a pending withdrawal on this axis only.
    fn withdraw(&mut self, p: &Paths, id: u32, trial: i64, goal: i64) -> io::Result<Option<bool>> {
        if !self.before_submit(p)? {
            return Ok(None);
        }
        self.e.withdraw_cpu(id, trial, goal).map(Some)
    }

    fn patrol(
        &mut self,
        p: &Paths,
        policy: &Policy,
        target: i64,
        park: bool,
        half_step: bool,
        extra: Option<i64>,
    ) -> io::Result<Option<Outcome>> {
        if park && !self.before_submit(p)? { return Ok(None); }
        let (owner,cfg,stamp)=(&self.owner,&self.cfg,self.stamp);
        let revoked=std::cell::Cell::new(false);
        let entered=std::cell::Cell::new(false);
        let permit=|| {
            let valid=Self::authorized(owner,cfg,stamp,p);
            if !valid {revoked.set(true);} else {entered.set(true);}
            valid
        };
        let result=submit(
            &mut self.e,
            &mut self.events.stats,
            &mut self.submitted,
            Axis::Cpu(policy.id as usize),
            |e| {
                if park {e.park_peak(policy.id)}
                else {e.foreground_patrol(policy,target,half_step,extra,&permit)}.map(Some)
            },
        );
        if revoked.get() {
            self.revoke(p)?;
            // Never swallow a durable journal failure. A refusal before the
            // first observation has no side effect and returns InvalidData.
            if let Err(err)=result { if entered.get() || err.kind()!=io::ErrorKind::InvalidData {return Err(err);} }
            return Ok(None);
        }
        result
    }

    /// Consume exactly one decision. No queue, cloned command or retry of a
    /// previous proposal. FAS can reserve a game only after the handoff; the
    /// ordinary affinity pass runs only after FAS has resolved its reservation.
    pub(super) fn execute(
        &mut self,
        p: &Paths,
        input: &Input,
        decision: Decision,
    ) -> io::Result<sf_fas::Report> {
        self.begin_frame(p, input, &decision)?;
        self.standby_action(p, input)?;
        self.dispatch_action(p, input, &decision.apply)?;
        self.last_daily = match self.scene {
            Scene::Normal if decision.loaded && input.confirmed && input.screen == Some(true) => {
                Some(input.now)
            }
            Scene::FocusGap => self.last_daily,
            _ => None,
        };
        let game = if decision.game != GameIntent::Ineligible
            && (self.e.pending().is_empty() || self.game_cap.is_some())
        {
            input.package.as_deref()
        } else {
            None
        };
        let mut frame = self
            .fas
            .step_prepared(&p.root, &self.cfg.fas, game, input.now);
        if let Some(summary) = frame.history.as_ref() {
            self.history
                .record(&self.owner, &p.runtime, input.now, summary.as_bytes())?;
        }
        self.game_step(p, input, game, decision.loaded, &mut frame)?;
        Ok(frame)
    }

    fn begin_frame(&mut self, p: &Paths, input: &Input, decision: &Decision) -> io::Result<()> {
        self.tick += 1;
        self.submitted.fill(false);
        self.e.clear_patrol_diagnostics();
        self.gpu_before = None;
        if decision.reset_drift || self.scene!=Scene::Normal || !input.confirmed || input.sample.charging || !decision.loaded {
            self.e.clear_expired();
        }
        if decision.reset_drift {
            self.contact.reset();
            self.limiter=Default::default();
            self.e.reset_cpu_observations();
            for plan in &mut self.plans {plan.forget_denial();}
            self.eff.invalidate();
            self.drift.iter_mut().for_each(super::drift::Drift::reset);
        }
        if decision.defer_cpu {
            self.e.defer_cpu(Duration::from_secs(3));
        }
        if decision.game != GameIntent::Continue {
            self.trial = Default::default();
            if self.game_cap.is_some() {
                self.release()?;
            }
        }
        if decision.release_controls {
            self.contact.reset();
            self.controls.set_scene_core(0, false);
            // Re-online CPUs and restore task groups before restoring affinity.
            self.controls.release(p)?;
            self.limiter = Default::default();
        }
        // 线程按包独立巡检。焦点切换与频控场景交接不撤销其他进程的规则。
        self.session.clone_from(&input.package);
        if decision.reset_dwell {
            self.quiet.clear();
            for plan in &mut self.plans {
                plan.clear_dwell();
            }
        }
        // A Hold or Handoff must not replay the preceding frame's decision.
        self.random_reason = match self.cfg.cpumax_random_evidence {
            RandomEvidence::TimerOnly => "off",
            RandomEvidence::Invalid => "bad_config",
            RandomEvidence::Required => "inactive",
        };
        self.min_state = "off";
        self.scene = decision.scene;
        self.e.set_screen_off(input.screen != Some(true));
        self.action = decision.action(self.retry_handoff, self.game_cap.is_some());
        Ok(())
    }

    fn dispatch_action(&mut self, p: &Paths, input: &Input, apply: &Apply) -> io::Result<()> {
        match self.action {
            ControlAction::Hold => self.events.suspend(),
            ControlAction::Standby => self.tighten_sleep(p)?,
            ControlAction::Handoff => {
                let quiet=self.dark_retry_scope(p) && input.screen==Some(false) && !input.boot
                    && !input.sample.charging && input.sample.stat_power=="off"
                    && !input.camera && !input.frame.camera && input.package.is_none();
                self.release_with(quiet)?;
                if self.retry_handoff && self.scene.applies() {
                    self.scene = Scene::Recovery;
                }
            }
            ControlAction::Apply => {
                if let Err(err) = self.apply(p, input, apply) {
                    self.scene = Scene::Recovery;
                    self.release_all(p)?;
                    return Err(err);
                }
            }
        }
        Ok(())
    }

    pub(super) fn sync_affinity(&mut self, p: &Paths, input: &Input, loaded: bool) -> io::Result<()> {
        self.threads.refresh_rules(p)?;
        let binding = self.cfg.enabled("THREAD_ALLOC") || self.cfg.enabled("THREAD_ALLOC_GAME");
        if loaded
            && binding
            && (!self.retry_handoff || self.game_pending)
            && !input.boot
            && self.controls.offline() == 0
            && self.permitted(p)
        {
            if let Some(generation) = self.stamp {
                let (owner, cfg) = (&self.owner, &self.cfg);
                self.threads.step(p, cfg, input, generation, || {
                    Self::authorized(owner, cfg, Some(generation), p)
                })?;
            } else {
                self.threads.yield_tasks(p)?;
            }
        } else {
            self.threads.yield_tasks(p)?;
        }
        Ok(())
    }

    fn apply_controls(&mut self, p: &Paths, apply: &Apply, now:i64) -> io::Result<bool> {
        let scene_core = apply.scene_core;
        self.controls.skip_boost(!apply.boost,now);
        self.controls
            .set_scene_core(scene_core, apply.smart_override);
        if apply.controls_run {
            if !self.before_submit(p)? {
                return Ok(false);
            }
            let cfg = &self.cfg;
            let owner = &self.owner;
            let stamp = self.stamp;
            let permit = || Self::authorized(owner, cfg, stamp, p);
            // Return an old affinity before changing the task's allowed mask.
            // 关闭线程分配时先归还任何残留亲和性，
            // 跳过只为判断是否需归还而做的重复 cpuset 节点核查，交由 step()
            // 执行完整的写前/写后与外部接管检查。
            let binding = cfg.enabled("THREAD_ALLOC") || cfg.enabled("THREAD_ALLOC_GAME");
            if scene_core == 2
                || (scene_core == 0 && cfg.enabled("BIG_OFFLINE"))
                || (self.controls.cpuset_scope(cfg)
                    && (!binding || self.controls.cpuset_change(p, cfg, &self.topology)))
            {
                self.threads.yield_tasks(p)?;
            }
            if self.threads.has_pending() {
                // 系统正在切换任务组，先恢复原有核心和分组，不发起新的放置事务。
                self.controls.release(p)?;
            } else {
                self.controls.step(p, cfg, &self.topology, permit)?;
            }
        }
        Ok(true)
    }

    fn apply(&mut self, p: &Paths, input: &Input, apply: &Apply) -> io::Result<()> {
        use std::hash::{DefaultHasher,Hash,Hasher};
        let mut h=DefaultHasher::new();
        (input.package.as_deref(),apply.scene_id(),input.frame.camera,self.stamp).hash(&mut h);
        let key=h.finish();
        if self.e.foreground_context(key){
            self.plans.fill(CpuPlan::default());
            self.controls.boost_boundary();
        }
        if !self.apply_controls(p, apply,input.now)? {
            return Ok(());
        }
        let mut policies = self.e.topology()?;
        // A fully offline policy may vanish. Do not reclassify the remaining
        // cluster as the new prime domain or write a cap against a missing node.
        if self.controls.offline() != 0 {
            for pol in &mut policies {
                if let Some(old) = self
                    .topology
                    .iter()
                    .find(|x| x.id == pol.id && x.hw_max == pol.hw_max)
                {
                    pol.tier = old.tier;
                }
            }
        }
        // Negative preflight only. No estimate here can start or extend a trial.
        // Never suppress cleanup and do not let the random path inherit a grant.
        let dormant=apply.limiter && !self.retry_handoff && self.game_cap.is_none()
            && self.temporary.iter().all(Option::is_none) && self.random.iter().all(Option::is_none)
            && (self.cfg.cpumax_random_drop_pct>0 || self.cfg.cpumax_half_step
                || self.no_neighbour(input,apply,&policies));
        let limiter_enabled = apply.limiter && !dormant;
        if dormant {
            if let Some(a)=self.eff.audit.as_mut(){a.skipped();}
            self.limiter.interrupt(input.now);
            self.contact.reset();
        }
        if limiter_enabled {
            let busy = !self.check_interaction(p,input);
            if !busy && p.root==std::path::Path::new("/") {
                self.eff.eco.map.refresh(&p.root,&policies,crate::mono_ms());
            }
            if busy {self.limiter.interrupt(input.now);} else {
                self.limiter.sample(p, &self.cfg, input, &policies);
            }
        } else if !dormant {
            self.limiter = Default::default();
            self.contact.reset();
        }
        let evidence_ok = self.evidence(p, input, apply, &policies);
        let mut goals = [0u32; 16];
        // Topology changes cannot transfer a dwell to an absent policy.
        let mut seen = 0u16;
        debug_assert_eq!(self.scene, Scene::Normal);
        self.events.stats.checks += 1;
        for policy in policies {
            let i = policy.id as usize;
            if self.controls.offline() & policy.members != 0 {
                continue;
            }
            seen |= 1 << i;
            if !self.apply_cpu(p, input, apply, &policy, (evidence_ok,dormant), &mut goals)? {
                return Ok(());
            }
        }
        for i in 0..self.plans.len() {
            if seen & (1 << i) == 0 {
                self.e.forget_cpu_observation(i);
                self.plans[i] = CpuPlan::default();
                self.cpu[i] = Report::default();
            }
        }
        // The final readback, not this proposal, decides event sensitivity.
        self.events.armed=goals;
        self.apply_gpu(p, input, apply.gpu_pct)
    }

    fn no_neighbour(&self,input:&Input,apply:&Apply,policies:&[Policy])->bool {
        if input.frame.ai!=[0;3] || apply.min_requested || policies.is_empty() || self.controls.offline()!=0 {return false;}
        policies.iter().all(|p|{
            let base=input.frame.cpu(&self.cfg,p,0);
            let ceiling=apply.ceiling(p,base);
            let goal=if ceiling==base {base} else {p.snap(ceiling).unwrap_or(0)};
            super::pace::wide_only(p,goal)
        })
    }
    /// A blocked axis does not block its siblings. A revoked permit aborts
    /// the frame, including observer targets and GPU, without replaying it.
    fn apply_cpu(
        &mut self,
        p: &Paths,
        input: &Input,
        apply: &Apply,
        policy: &Policy,
        (evidence_ok,dormant): (bool,bool),
        goals: &mut [u32; 16],
    ) -> io::Result<bool> {
        let (now, eligible, limiter_enabled) = (input.now, apply.eligible, apply.limiter);
        let i = policy.id as usize;
        let requested = apply.min_requested
            && self.controls.min
            && policy.members & self.controls.peak_mask() != 0
            && policy.tier == 0;
        // The limiter needs Min, Cur and Max from the same policy snapshot.
        // AI and BIG_MIN alone only need Min. The writer rechecks the floor.
        let live = if limiter_enabled && !requested && !dormant {
            Some(self.e.cpu(policy.id)?)
        } else {
            None
        };
        let min = match live {
            Some(cpu) => cpu.min_khz,
            None if requested || input.frame.ai[..2] != [0, 0] => self.e.cpu_min(policy.id),
            None => None,
        }
        .unwrap_or(0);
        let base = input.frame.cpu(&self.cfg, policy, min);
        // Keep the final, OPP-aligned normal ceiling separate from temporary
        // actions. Scene rules may be stricter than the general base.
        let ceiling=apply.ceiling(policy,base);
        let baseline=if ceiling==base {base} else {policy.snap(ceiling).unwrap_or(0)};
        let park = requested && min > 0 && min == policy.hw_min;
        if requested && !park {
            self.min_state = "floor";
        }
        let mut trial = if park {
            Some(policy.hw_min)
        } else {
            live.and_then(|cpu| {
                self.limiter.target(
                    policy,
                    baseline,
                    min,
                    cpu.cur_khz.unwrap_or(0),
                    cpu.max_khz.unwrap_or(0),
                )
            })
        };
        if !park && trial.is_some_and(|next| {
            let other=self.temporary.iter().enumerate().any(|(j,t)|j!=i && t.is_some());
            let held=self.temporary[i].map_or(baseline,|old|old.applied);
            other || !self.e.holding_cpu(policy.id,held) || !self.e.owns_cpu_request(policy.id)
                || policy.boost.contains(&next) || policy.boost.contains(&baseline)
                || self.eff.eco.map.assess(policy.id,baseline,next)==Some(false)
                || (p.root==std::path::Path::new("/") && (self.eff.eco.map.assess(policy.id,baseline,next)!=Some(true)
                    || !self.contact.check(p,crate::mono_ms()) || self.random.iter().any(Option::is_some)
                    || self.threads.has_pending() || self.submitted.iter().any(|s|*s) || self.retry_handoff
                    || {let pending=self.e.pending();pending.settling!=0 || pending.fault || pending.masked!=0
                        || pending.walt || pending.msm || pending.mtk}))
                || !self.eff.eco.can_try(policy.id,now)
        }) {
            self.limiter.reject(i,now);trial=None;
        }
        let target = apply.ceiling(policy, trial.unwrap_or(base));
        // Keep the trial identity separately: the last receipt is cleared
        // when an offline policy disappears, even if its lease is still live.
        if let Some(old) = self.temporary[i].filter(|old| trial!=Some(old.applied) || park!=old.park || old.members!=policy.members) {
            if old.members!=policy.members || (!old.park && baseline==0) {
                self.cpu[i]=Report::idle(old.applied,"pending");
                self.plans[i]=CpuPlan::default();
                return Ok(true);
            }
            let resume=if old.park {baseline} else {old.baseline.min(baseline)};
            let Some(withdrawn) = self.withdraw(p, policy.id, old.applied, resume)? else {
                return Ok(false);
            };
            if !withdrawn {
                self.cpu[i] = Report::idle(old.applied, "pending");
                self.plans[i] = CpuPlan::default();
                return Ok(true);
            }
            self.temporary[i] = None;
            self.plans[i] = CpuPlan::default();
        }
        let strict_now = self.cfg.cpumax_random_evidence == RandomEvidence::Required;
        let extra_ok = eligible && !limiter_enabled && !requested && self.temporary[i].is_none();
        let common_ok = extra_ok && evidence_ok;
        let policy_peak = self.quiet.peak(policy.members);
        let policy_ok = if strict_now {
            common_ok && policy_peak.is_some_and(|v| v < crate::limiter::LOW_PCT)
        } else {
            common_ok
        };
        if !policy_ok {
            self.plans[i].clear_dwell();
        }
        // Return only our own previously confirmed random drop. After a
        // policy becomes busy, evidence is lost, the goal changes or the
        // strict mode is disabled, retract to the old baseline (or a
        // tighter new goal), never above it and never to hardware peak.
        if let Some(old) = self.random[i] {
            match old.retract(strict_now && policy_ok, policy.members, target) {
                Retraction::Keep => {
                    // A vendor change ends the extra drop immediately. Do not
                    // inherit that lease if Max later happens to equal it again.
                    if !self.e.holding_cpu(policy.id,old.trial) {
                        self.random[i]=None;
                        self.plans[i]=CpuPlan::default();
                    }
                }
                Retraction::Forget => {
                    self.random[i] = None;
                    self.plans[i].clear_dwell();
                }
                Retraction::Withdraw(goal) => {
                    let Some(withdrawn) = self.withdraw(p, policy.id, old.trial, goal)? else {
                        return Ok(false);
                    };
                    if withdrawn {
                        self.random[i] = None;
                        self.plans[i] = CpuPlan::default();
                        // withdraw_cpu also succeeds when an external owner
                        // replaced the trial. Compare the live ceiling again
                        // rather than publishing a fictional successful return.
                        if self.e.holding_cpu(policy.id,goal) {
                            self.cpu[i]=Report::idle(target,if goal==target {"matched"} else {"lower"});
                            return Ok(true);
                        }
                    } else {
                        self.cpu[i] = Report::idle(old.trial, "pending");
                        self.plans[i].clear_dwell();
                        return Ok(true);
                    }
                }
            }
        }
        if target <= 0 {
            self.plans[i] = CpuPlan::default();
            self.cpu[i] = Report::idle(target, "floor");
            return Ok(true);
        }
        for (id, goal) in goals.iter_mut().enumerate() {
            if policy.members & (1 << id) != 0 {
                *goal = target as u32;
            }
        }
        // A local trial owns its whole step. When merely monitoring,
        // keep ordinary half steps but never arm a second (random) drop.
        let gate = Gate {
            half_step: eligible && trial.is_none(),
            random: policy_ok,
        };
        let mut proposal = self.plans[i].propose(&self.cfg, policy, target, now, gate, || {
            self.e.holding_cpu(policy.id, target)
        });
        // Reopen a short window ONLY when the former non-owner veto has
        // cleared to hardware peak. Never bypass a write/restore/lock retry.
        // The cheap read is only a hint: patrol reopens and validates again.
        let mut retry_peak=false;
        if proposal==Proposal::Backoff && self.plans[i].retry_peak(policy)
            && !park && trial.is_none() && !self.e.owns_cpu_request(policy.id)
            && self.e.cpu_max_at_peak(policy) {
            retry_peak=true;
            self.eff.peak_checks=self.eff.peak_checks.saturating_add(1);
            proposal=Proposal::Patrol{half_step:gate.half_step && self.cfg.cpumax_half_step,extra:None};
        }
        self.cpu[i] = match proposal {
            Proposal::Waiting => Report::idle(target, "matched"),
            Proposal::Backoff => Report::idle(target, "pending"),
            Proposal::Patrol { half_step, extra } => {
                let denied = if !retry_peak && !park && !half_step && extra.is_none() && trial.is_none()
                    && !limiter_enabled && !self.cfg.smart && self.plans[i].retry_peak(policy)
                    && !self.retry_handoff && input.confirmed && !input.sample.charging && self.permitted(p) {
                    self.e.deferred_patrol(policy,target)
                } else {None};
                if denied.is_some(){ self.eff.eco.fast_denials+=1; }
                let result=if trial.is_some() && !park {
                    if !self.before_submit(p)? { return Ok(false); }
                    let (owner,cfg,stamp,contact)=(&self.owner,&self.cfg,self.stamp,&self.contact);
                    let permit=||Self::authorized(owner,cfg,stamp,p) && (p.root!=std::path::Path::new("/") ||
                        (contact.quiet() && sf_sensors::charging_now(&p.root)==Some(false)
                            && (0..=220).contains(&crate::mono_ms().saturating_sub(now))));
                    submit(&mut self.e, &mut self.events.stats, &mut self.submitted, Axis::Cpu(i),
                        |e| e.try_owned_step(policy.id,baseline,target,&permit).map(Some))?
                } else {match denied {Some(r)=>Some(r), None=>self.patrol(p, policy, target, park, half_step, extra)?}};
                let Some(r) = result else {
                    return Ok(false);
                };
                if retry_peak && r.submitted {self.eff.peak_submits=self.eff.peak_submits.saturating_add(1);}
                if trial.is_some() && !park && !r.submitted { self.limiter.reject(i,now); }
                if trial.is_some() && r.submitted {
                    self.temporary[i] = Some(super::Temporary {applied:r.target,baseline,members:policy.members,park});
                }
                if strict_now {
                    if let Some(x) = extra {
                        if r.submitted && r.actual == Some(x) && self.e.owns_cpu_request(policy.id)
                        {
                            self.random[i] = Some(RandomTrial {
                                base: target,
                                trial: x,
                                members: policy.members,
                            });
                        }
                    }
                }
                if park {
                    self.min_state = if r.actual == Some(target) {
                        "active"
                    } else {
                        Report::gpu(target, r).result
                    };
                }
                self.plans[i].record(&self.cfg, policy, now, gate, r, || {
                    self.e.owns_cpu_request(policy.id)
                });
                self.plans[i].remember_denial(policy,r,self.e.cpu_gate(policy.id));
                Report::cpu(target, r)
            }
        };
        Ok(true)
    }

    fn evidence(&mut self, p: &Paths, input: &Input, apply: &Apply, policies: &[Policy]) -> bool {
        let (now, eligible, limiter_enabled) = (input.now, apply.eligible, apply.limiter);
        // The reason is a receipt, not a second sample at status publication.
        // Never read /proc/stat for this feature on the legacy or disabled path.
        match self.cfg.cpumax_random_evidence {
            RandomEvidence::TimerOnly => true,
            RandomEvidence::Invalid => false,
            RandomEvidence::Required => {
                let sample = if self.cfg.cpumax_random_drop_pct == 0 {
                    Err("disabled")
                } else if !eligible || !input.overlay_valid || input.source == "underlay" {
                    Err("inactive")
                } else if limiter_enabled {
                    Err("limiter")
                } else {
                    quiet_sample(&input.sample, self.cfg.smart, crate::service::elapsed_ms())
                };
                let check = match sample {
                    Err(reason) => {
                        self.quiet.clear();
                        Err(reason)
                    }
                    Ok(()) => {
                        let mask = policies.iter().fold(0, |mask, pol| mask | pol.members);
                        self.quiet.check(p, now, mask)
                    }
                };
                self.random_reason = check.err().unwrap_or("ok");
                check.is_ok()
            }
        }
    }

    fn apply_gpu(&mut self, p: &Paths, input: &Input, scene_pct: i32) -> io::Result<()> {
        self.gpu = Report::default();
        self.gpu_request = 0;
        let mut revoked = false;
        let result = submit(
            &mut self.e,
            &mut self.events.stats,
            &mut self.submitted,
            Axis::Gpu,
            |e| {
                e.plan_gpu(|g| {
                    self.gpu_before = g.max_hz.map(|hz| (g.path, hz));
                    match input.frame.gpu(&self.cfg, g, scene_pct) {
                        GpuPlan::Invalid => self.gpu.result = "invalid",
                        GpuPlan::Reject { requested } => {
                            self.gpu_request = requested;
                            self.gpu.result = "rejected";
                        }
                        GpuPlan::Cap { requested, target } => {
                            self.gpu_request = requested;
                            revoked = !Self::authorized(&self.owner, &self.cfg, self.stamp, p);
                            if !revoked {
                                self.gpu.goal = target;
                                return Some(target);
                            }
                        }
                    }
                    None
                })
            },
        )?;
        if revoked {
            return self.revoke(p);
        }
        if let Some(r) = result {
            self.gpu = Report::gpu(self.gpu.goal, r);
        }
        Ok(())
    }
}
