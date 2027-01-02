// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0
//! Session-local evidence only. Never restore a value or grant a write from this state.
use super::{ControlAction, Daemon, Input, Scene};
use crate::Paths;
use std::fmt::Write;

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
enum Class {
    #[default]
    Unknown,
    Own,
    Equal,
    Lower,
    Vote,
    Malformed,
    Pending,
    Yield,
    Masked,
}
impl Class {
    fn name(self) -> &'static str {
        match self {
            Self::Unknown => "unknown",
            Self::Own => "owned",
            Self::Equal => "equal",
            Self::Lower => "lower",
            Self::Vote => "vote",
            Self::Malformed => "malformed",
            Self::Pending => "pending",
            Self::Yield => "yield",
            Self::Masked => "masked",
        }
    }
    fn counted(self) -> bool {
        !matches!(self, Self::Yield | Self::Unknown)
    }
}

#[derive(Clone, Copy, Default)]
struct Axis {
    at: i64,
    members: u32,
    goal: i64,
    effective: i64,
    class: Class,
    veto_at: i64,
    veto_count: u8,
    total: u64,
    owned: u64,
    constrained: u64,
    met: u64,
}
impl Axis {
    fn push(&mut self, now: i64, members: u32, goal: i64, effective: i64, class: Class) {
        if self.members != members {
            *self = Self::default();
        }
        let dt = now.saturating_sub(self.at);
        let stable = self.at > 0
            && (1..=1500).contains(&dt)
            && self.goal == goal
            && self.class == class
            && effective == self.effective;
        // A normal 250 ms write backoff can be shorter than the scheduled
        // poll and longer than a wake. Never count those frames as vetoed.
        // Keep a bounded hint for a subsequent *fresh* probe only.
        let comparable = self.at > 0
            && self.goal == goal
            && effective == self.effective
            && (0..=650).contains(&now.saturating_sub(self.veto_at));
        if class == Class::Vote {
            self.veto_count = if comparable {
                self.veto_count.saturating_add(1)
            } else {
                1
            };
            self.veto_at = now;
        } else if !comparable || class != Class::Pending {
            self.veto_count = 0;
            self.veto_at = 0;
        }
        // Only charge intervals with two consistent endpoint receipts. No
        // interpolation through a release, topology change or stale sample.
        if stable && class.counted() {
            let ms = dt as u64;
            self.total = self.total.saturating_add(ms);
            let counter = match class {
                Class::Own => Some(&mut self.owned),
                Class::Vote | Class::Lower | Class::Masked => Some(&mut self.constrained),
                Class::Equal => Some(&mut self.met),
                _ => None,
            };
            if let Some(c) = counter {
                *c = c.saturating_add(ms);
            }
        }
        self.at = now;
        self.members = members;
        self.goal = goal;
        self.effective = effective;
        self.class = class;
    }
}

#[derive(Default)]
pub(super) struct Efficiency {
    pub(super) eco: super::economy::Economy,
    pub(super) study: super::study::Study,
    axes: [Axis; 17],
    daily: super::daily::Daily,
    by_app: super::usage::Usage,
    usage_at: i64,
    recording:super::power_log::Session,
    first_value:bool,
    pub(super) audit:Option<Box<super::audit::Audit>>,
    pub(super) shadow:super::shadow::Shadow,
    pub(super) only_wait:bool,
    pub(super) eligible: bool,
    pub(super) window_frame: bool,
    pub(super) pace:super::pace::Pace,
    pub(super) dark_checks:u64,
    pub(super) restore:(u64,u64,bool),
    pub(super) deferred:u64,
    coalesced: u64,
    pub(super) idle_axes: u16,
    quiet_checks: u64,
    paths: [u64;5],
    pub(super) peak_checks:u64,
    pub(super) peak_submits:u64,
    late: u64,
    last_cost: i64,
    usage: Option<(u64, u64)>,
    latency: [u64; 8],
    pub(super) queries: [(u64, u64, u64); 4],
    pub(super) meter: sf_sensors::MeterSummary,
}

fn classify(
    active: bool,
    goal: i64,
    effective: i64,
    result: &str,
    gate: &str,
    journal: bool,
    confirmed: bool,
) -> Class {
    if !active {
        return Class::Yield;
    }
    if gate=="cpu_external" {return Class::Yield;}
    if goal <= 0 || effective <= 0 {
        return Class::Unknown;
    }
    if result == "matched" && effective == goal {
        return match (journal, confirmed) {
            (true, true) => Class::Own,
            (false, _) => Class::Equal,
            _ => Class::Pending,
        };
    }
    if effective < goal && result == "lower" {
        return if journal { Class::Masked } else { Class::Lower };
    }
    if result == "pending" && effective > goal && !journal {
        return match gate {
            "msm_vote" => Class::Vote,
            "msm_format" | "msm_partial" => Class::Malformed,
            _ => Class::Pending,
        };
    }
    Class::Pending
}
impl Efficiency {
    pub(super) fn note_arms(&mut self,mask:u16){
        self.idle_axes=mask;
        if mask!=0 { self.quiet_checks=self.quiet_checks.saturating_add(1); }
    }
    pub(super) fn invalidate(&mut self) {
        self.eco.boundary();
        self.study.boundary();
        self.idle_axes=0;
        self.eligible = false;
        self.only_wait=false;
        self.window_frame=false;
        self.pace.reset();
        self.shadow.reset();
        if let Some(a)=self.audit.as_mut(){a.boundary();}
        for axis in &mut self.axes {
            axis.at = 0;
            axis.veto_count = 0;
            axis.veto_at = 0;
        }
    }
    pub(super) fn render(&self, out: &mut String) {
        // Optional tail: the status writer must never lose mandatory fields
        // or truncate a row, even with all 16 CPU policies present.
        let m = self.meter;
        let start = out.len();
        let extra = &mut *out;
        let _ = writeln!(
            extra,
            "eff_energy={},{},{},{},{},{}",
            m.state, m.on_ms, m.on_mj, m.off_ms, m.off_mj, m.gaps
        );
        if m.on_charge_mj!=0 || m.off_charge_mj!=0 {
            let _=writeln!(extra,"eff_charge_mj={},{}",m.on_charge_mj,m.off_charge_mj);
        }
        let _ = writeln!(extra, "eff_events={},{}", self.coalesced, self.late);
        if let Some((own, child)) = self.usage {
            let _ = writeln!(extra, "eff_cost={own},{child},{}", upper95(&self.latency));
        }
        for (i, (calls, failed, ms)) in self.queries.iter().enumerate() {
            let _ = writeln!(extra, "eff_query_{i}={calls},{failed},{ms}");
        }
        for (i, x) in self.axes.iter().enumerate().filter(|(_, x)| x.at > 0 && (x.class!=Class::Yield || x.goal>0)) {
            let _ = writeln!(
                extra,
                "eff_axis_{i}={},{},{},{},{},{},{}",
                x.class.name(),
                x.goal,
                x.effective,
                x.total,
                x.owned,
                x.met,
                x.constrained
            );
        }
        let _=writeln!(extra,"eff_watch={},{}",self.idle_axes,self.quiet_checks);
        self.daily.render(extra);
        self.shadow.render(extra);
        self.shadow.render_totals(extra,self.deferred);
        let [forced,game,hint,mixed,home]=self.paths;
        let _=writeln!(extra,"eff_routes={forced},{game},{hint},{mixed},{home},{},{}",self.peak_checks,self.peak_submits);
        self.eco.render(extra);
        let (stores,repeats,armed)=self.restore;
        if stores!=0 || repeats!=0 || self.dark_checks!=0 {
            let _=writeln!(extra,"eff_restore={stores},{repeats},{},{}",self.dark_checks,u8::from(armed));
        }
        let (deferred,vetoed)=self.pace.counts();
        if deferred!=0 || vetoed!=0 {let _=writeln!(extra,"eff_pace={deferred},{vetoed}");}
        if out.len() > 8191 {
            out.truncate(start);
        }
    }
}

#[derive(Clone, Copy)]
pub(super) struct Evidence<'a> {
    pub goal: i64,
    pub effective: i64,
    pub result: &'a str,
    pub gate: &'a str,
    pub members: u32,
    pub journal: bool,
    pub confirmed: bool,
}
impl Efficiency {
    pub(super) fn observe(&mut self, now: i64, active: bool, id: usize, e: Evidence<'_>) {
        let class = classify(
            active,
            e.goal,
            e.effective,
            e.result,
            e.gate,
            e.journal,
            e.confirmed,
        );
        self.axes[id].push(now, e.members, e.goal, e.effective, class);
        if class == Class::Pending
            && (e.gate != "not_attempted" || e.result != "pending" || e.journal)
        {
            self.axes[id].veto_count = 0;
        }
    }
    pub(super) fn missing(&mut self, id: usize) {
        // Do not carry a live vote, meter interval or a goal through hotplug.
        // Keep already-accounted time only until the member mask changes.
        let a=&mut self.axes[id];
        *a=Axis{members:a.members,total:a.total,owned:a.owned,met:a.met,constrained:a.constrained,..Axis::default()};
    }
    fn veto_domain(&self, mask: u32, now: i64) -> Option<(u32, Axis)> {
        if !self.eligible || mask == 0 {
            return None;
        }
        // Never collapse a mixed-domain notification, ambiguous topology,
        // missing bit, stale frame or the first two frames of a new session.
        let mut matched = self.axes[..16]
            .iter()
            .enumerate()
            .filter(|(_, v)| v.members & mask != 0);
        let (i, x) = matched.next()?;
        if matched.next().is_some() || mask & !x.members!=0 || !matches!(x.class,Class::Vote|Class::Pending)
            || x.veto_count<3 || !(0..=650).contains(&now.saturating_sub(x.veto_at)) || // Late signals cost more to qualify than the little time remaining.
            !(0..=220).contains(&now.saturating_sub(x.at))
        {
            return None;
        }
        Some((i as u32, *x))
    }
}
const BUCKETS: [u64; 8] = [1, 4, 16, 50, 100, 200, 350, u64::MAX];
fn upper95(samples: &[u64; 8]) -> u64 {
    let mut left = samples.iter().sum::<u64>().saturating_mul(95).div_ceil(100);
    if left == 0 {
        return 0;
    }
    for (n, &limit) in samples.iter().zip(&BUCKETS) {
        if *n >= left {
            return limit.min(351);
        }
        left -= n;
    }
    0
}
fn usage_ms(which: i32) -> Option<u64> {
    let mut data = std::mem::MaybeUninit::<libc::rusage>::uninit();
    // SAFETY: the kernel initializes the complete rusage on success; no
    // references to its storage escape and only the two timevals are read.
    let u = unsafe {
        if libc::getrusage(which, data.as_mut_ptr()) != 0 {
            return None;
        }
        data.assume_init()
    };
    fn us(t: libc::timeval) -> Option<u64> {
        let s = u64::try_from(t.tv_sec).ok()?;
        let sub = u64::try_from(t.tv_usec).ok().filter(|n| *n < 1_000_000)?;
        s.checked_mul(1_000_000)?.checked_add(sub)
    }
    Some(us(u.ru_utime)?.checked_add(us(u.ru_stime)?)? / 1000)
}
impl Daemon {
    pub(super) fn basic_window(&self, input: &Input, restoring: bool) -> bool {
        self.scene == Scene::Normal
            && self.action == ControlAction::Apply
            && self.failures == 0
            && matches!(input.source.as_str(), "top" | "acc" | "window")
            && input.confirmed
            && input.screen == Some(true)
            && !input.boot
            && !input.camera
            && !input.frame.camera
            && !input.sample.charging
            && input.sample.stat_power == "on"
            && !self.cfg.smart
            && !self.cfg.enabled("THREAD_ALLOC_GAME")
            && !self.cfg.enabled("THREAD_ALLOC")
            && !self.cfg.enabled("BIG_MIN")
            && !self.cfg.enabled("BIG_OFFLINE")
            && !restoring
            && !self.retry_handoff
            && self.game_cap.is_none()
            && !self.game_pending
            && !self.sleeping()
            && !self.threads.has_pending()
            && self.controls.offline() == 0
            && self.random.iter().all(Option::is_none)
            && self.temporary.iter().all(Option::is_none)
            && !self.submitted.iter().any(|x| *x)
    }
    /// Optimize only a redundant *early* wake. Periodic checks retain the
    /// original absolute deadline. At most one coalesced event per wait.
    pub(crate) fn redundant_vote(
        &mut self,
        p: &Paths,
        mask: u32,
        now: i64,
        focus: &sf_foreground::Observer,
    ) -> bool {
        let Some((id, x)) = self.eff.veto_domain(mask, now) else {
            return false;
        };
        let repeated=self.events.stream.repeated_only(x.members,x.effective);
        if self.events.enabled && !repeated {return false;}
        self.check_duplicate(p,focus,id,x,repeated)
    }

    fn check_duplicate(&self,p:&Paths,focus:&sf_foreground::Observer,id:u32,x:Axis,repeated:bool)->bool {
        if self.owner.should_stop()
            || !self.e.same_vote_veto(id, x.effective, x.members)
            || sf_sensors::charging_now(&p.root) != Some(false)
        {
            return false;
        }
        let pending = self.e.pending();
        !(pending.settling != 0
            || pending.masked != 0
            || pending.fault
            || pending.msm
            || pending.mtk
            || pending.walt
            || !self.session.as_ref().is_some_and(|pkg|focus.stable_package(&p.root,pkg)
                || (repeated && self.eff.window_frame && focus.unchanged_window_group(&p.root,pkg,|name|self.cfg.is_game(name))))
            || !self.permitted(p))
    }
    #[cfg(test)]
    pub(super) fn replay_duplicate(&self,p:&Paths,mask:u32,now:i64,focus:&sf_foreground::Observer,repeated:bool)->bool {
        self.eff.veto_domain(mask,now).is_some_and(|(id,x)|self.check_duplicate(p,focus,id,x,repeated))
    }
    pub(crate) fn may_absorb_sibling(&self,p:&Paths,focus:&sf_foreground::Observer)->bool {
        self.eff.eligible && self.scene==Scene::Normal && !self.retry_handoff && !self.game_pending
            && focus.has_hint() && self.session.as_deref().is_some_and(|pkg|focus.stable_package(&p.root,pkg))
            && sf_sensors::charging_now(&p.root)==Some(false) && self.permitted(p)
    }
    pub(crate) fn harmless_wake(&self,p:&Paths,focus:&sf_foreground::Observer)->bool{
        self.eff.eligible && self.scene==Scene::Normal && !self.retry_handoff && !self.game_pending
            && self.events.stream.below_threshold_batch() && self.permitted(p)
            && self.session.as_deref().is_some_and(|pkg|focus.stable_package(&p.root,pkg)
                || (self.eff.window_frame && focus.unchanged_window_group(&p.root,pkg,|s|self.cfg.is_game(s))))
            && sf_sensors::charging_now(&p.root)==Some(false)
    }
    pub(crate) fn note_dark_hint(&mut self){self.eff.eco.dark+=1;}
    pub(crate) fn count_merge(&mut self) {
        self.eff.coalesced = self.eff.coalesced.saturating_add(1);
    }
    pub(crate) fn daily_boundary(&mut self){self.eff.daily.reset_source();self.eff.by_app.cut();}
    pub(crate) fn archive_usage(&self,p:&Paths){
        if self.owner.alive(){self.eff.recording.checkpoint(p);}
    }
    pub(crate) fn advance_usage(&mut self,p:&Paths,ts:i64,input:&Input){
        let s=&input.sample;
        let charging=s.charging || s.stat_power=="plugged";
        if ts<=0 || !self.owner.alive(){return;}
        if self.eff.recording.update(p,ts,charging,!charging && s.stat_power!="unknown",input.screen==Some(true)){
            self.eff.by_app=Default::default();self.eff.daily=Default::default();
            self.eff.usage_at=0;self.eff.first_value=false;
        }
        self.eff.recording.idle_base.get_or_insert((s.off_ms,s.off_uah));
    }
    pub(crate) fn record_daily(&mut self, at:i64, valid:bool, input:&Input){
        let s=&input.sample;
        let scene=if !valid || !self.cfg.valid_strategy() || s.stat_power=="unknown" || input.screen.is_none(){"lost"}
            else if s.charging || s.stat_power=="plugged" {"plugged"}
            else if input.screen==Some(false){"off"}
            else if !input.confirmed || input.package.is_none() || input.source=="underlay" {"unknown"}
            else if input.package.as_deref().is_some_and(|p|self.cfg.is_game(p)){"game"}
            else if matches!(s.stat_power,"sensor"|"on"|"handback") {"daily"} else {"unknown"};
        self.eff.daily.sample(at,scene,s.daily_mw,s.daily_gauge);
        self.eff.by_app.sample(at,scene,input.package.as_deref().unwrap_or(""),Some(i64::from(s.capacity)),s.daily_mw,
            s.daily_mw.map(|_|s.current_ma),s.pack_temp);
    }
    // Snapshot only in root-private tmpfs, never embedded in the shareable status/logs.
    pub(crate) fn publish_usage(&mut self,p:&Paths,ts:i64,input:&Input){
        if ts<=0 {return;}
        let first=!self.eff.first_value && self.eff.by_app.has_estimate();
        if !first && self.eff.usage_at>0 && (0..15_000).contains(&ts.saturating_sub(self.eff.usage_at)) {return;}
        self.eff.first_value|=first;
        self.eff.usage_at=ts;
        if !self.owner.alive() {return;}
        let s=&input.sample;
        let mut text=format!("usage_token={},{}\nusage_time={ts}\nusage_sensors={},{},{},{}\n",std::process::id(),crate::stamp(&p.lock()),s.pack_uv.unwrap_or(-1),s.pack_temp.unwrap_or(-1),s.capacity,s.pack_full.unwrap_or(-1));
        let id=self.eff.recording.id();
        if !id.is_empty(){
            let (t,q)=self.eff.recording.idle_base.unwrap_or_default();
            let _=writeln!(text,"usage_id={id}\nusage_idle={},{}",(s.off_ms-t).max(0),(s.off_uah-q).max(0));
        }
        self.eff.by_app.render(&mut text);
        if self.eff.audit.is_some() && self.permitted(p) {
            if let Some(a)=self.eff.audit.as_mut(){a.publish(p,ts);}
        }
        if text.len()<=48_256 && self.owner.alive(){let _=crate::lifecycle::write_atomic(&p.runtime,"usage.frame",text.as_bytes());}
        if self.eff.recording.due(ts,input.screen==Some(true)){self.archive_usage(p);}
    }
    pub(crate) fn window_causes(&mut self,paths:[u64;5]){self.eff.paths=paths;}
    pub(crate) fn meter_frame(&mut self, m: sf_sensors::MeterSummary) {
        self.eff.meter = m;
    }
    pub(crate) fn cost_sample(&mut self, now: i64, spent: i64) {
        let e = &mut self.eff;
        if spent < 0 || now <= 0 {
            return;
        }
        let i = BUCKETS.partition_point(|limit| *limit < spent as u64);
        e.latency[i] = e.latency[i].saturating_add(1);
        if spent >= 350 {
            e.late = e.late.saturating_add(1);
        }
        if e.last_cost == 0 || now < e.last_cost || now - e.last_cost >= 5000 {
            e.usage = usage_ms(libc::RUSAGE_SELF).zip(usage_ms(libc::RUSAGE_CHILDREN));
            e.last_cost = now;
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn hotplug_preserves_totals_not_lease_or_elapsed_gap(){
        let mut e=Efficiency::default();
        for t in [10,110] {e.axes[6].push(t,192,1800,1800,Class::Own);}
        e.missing(6);assert_eq!(e.axes[6].at,0);
        e.axes[6].push(220,192,1800,1800,Class::Own);
        assert_eq!(e.axes[6].owned,100);
        e.axes[6].push(300,64,1800,1800,Class::Own);
        assert_eq!(e.axes[6].owned,0);
    }
    use super::*;
    #[test]
    fn percentile_is_bounded_and_does_not_claim_exact_durations() {
        assert_eq!(upper95(&[0; 8]), 0);
        assert_eq!(upper95(&[0, 0, 95, 0, 0, 0, 0, 5]), 16);
        assert_eq!(upper95(&[94, 0, 0, 0, 0, 0, 0, 6]), 351);
    }
    #[test]
    fn attribution_uses_settled_receipts_not_equal_numbers() {
        let classify_once = |g, x, r, k, j, v| classify(true, g, x, r, k, j, v);
        assert_eq!(
            classify_once(12, 12, "matched", "-", false, false),
            Class::Equal
        );
        assert_eq!(
            classify_once(12, 12, "matched", "-", true, false),
            Class::Pending
        );
        assert_eq!(
            classify_once(12, 12, "matched", "-", true, true),
            Class::Own
        );
        assert_eq!(
            classify_once(12, 11, "lower", "-", true, false),
            Class::Masked
        );
        assert_eq!(
            classify_once(12, 11, "lower", "-", false, false),
            Class::Lower
        );
        assert_eq!(
            classify_once(12, 19, "pending", "msm_partial", false, false),
            Class::Malformed
        );
        assert_eq!(
            classify_once(12, 19, "pending", "msm_vote", true, false),
            Class::Pending
        );
        assert_eq!(
            classify_once(12, 0, "matched", "-", false, false),
            Class::Unknown
        );
        assert_eq!(
            classify(false, 12, 12, "matched", "-", true, true),
            Class::Yield
        );
    }
    #[test]
    fn time_denominator_ignores_boundaries_long_gaps_and_changed_targets() {
        let mut a = Axis::default();
        for (t, c) in [
            (100, Class::Own),
            (300, Class::Own),
            (350, Class::Equal),
            (450, Class::Equal),
            (500, Class::Yield),
            (700, Class::Yield),
            (1300, Class::Vote),
            (1600, Class::Vote),
            (7000, Class::Vote),
            (7010, Class::Pending),
            (7090, Class::Pending),
        ] {
            a.push(t, 3, 1200, if c == Class::Vote { 1400 } else { 1200 }, c);
        }
        assert_eq!(
            (a.total, a.owned, a.met, a.constrained),
            (680, 200, 100, 300)
        );
        a.push(7100, 3, 900, 1200, Class::Pending);
        assert_eq!(a.total, 680);
        a.push(7200, 1, 900, 1200, Class::Pending);
        assert_eq!(a.total, 0);
    }
    #[test]
    fn repeated_hints_survive_only_explicit_unowned_backoff_intervals() {
        let mut e = Efficiency {
            eligible: true,
            ..Default::default()
        };
        let vote = Evidence {
            goal: 1000,
            effective: 2000,
            result: "pending",
            gate: "msm_vote",
            members: 3,
            journal: false,
            confirmed: false,
        };
        let deferred = Evidence {
            gate: "not_attempted",
            ..vote
        };
        for t in [100, 420, 740] {
            e.observe(t, true, 0, vote);
            e.observe(t + 155, true, 0, deferred);
        }
        assert_eq!(e.axes[0].constrained, 0);
        assert_eq!(e.axes[0].class, Class::Pending);
        assert!(e.veto_domain(2, 1000).is_some());
        e.observe(
            1050,
            true,
            0,
            Evidence {
                gate: "ownership",
                ..deferred
            },
        );
        assert!(e.veto_domain(2, 1110).is_none());
        e.observe(1200, true, 0, vote);
        e.observe(1550, true, 0, vote);
        e.observe(1900, true, 0, vote);
        e.observe(2040, true, 0, deferred);
        e.observe(2200, true, 0, deferred);
        e.observe(2430, true, 0, deferred);
        assert!(e.veto_domain(2, 2560).is_none());
    }
    #[test]
    fn coalescing_needs_one_stable_unowned_veto_and_never_crosses_the_deadline() {
        let mut e = Efficiency {
            eligible: true,
            ..Default::default()
        };
        for t in [100, 200] {
            e.axes[0].push(t, 3, 1100, 1300, Class::Vote);
        }
        assert!(e.veto_domain(1, 210).is_none());
        e.axes[0].push(300, 3, 1100, 1300, Class::Vote);
        assert_eq!(e.veto_domain(2, 301).unwrap().0, 0);
        assert!(e.veto_domain(0, 301).is_none());
        assert!(e.veto_domain(5, 301).is_none());
        assert!(e.veto_domain(2, 520).is_some());
        assert!(e.veto_domain(2, 521).is_none());
        assert!(e.veto_domain(2, 650).is_none());
        assert!(e.veto_domain(2, 299).is_none());
        e.axes[1].members = 2;
        assert!(e.veto_domain(2, 301).is_none());
        e.invalidate();
        assert!(e.veto_domain(1, 301).is_none());
    }
}
