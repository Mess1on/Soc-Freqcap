// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0
//! Once-only observations, then a pure projection of the frozen frame. The
//! renderer has no Engine, Owner, Paths, clock, or authority to publish.
use super::{
    drift::Drift, kin::Kin, metrics, Config, ControlAction, Daemon, Input, Mode, Paths,
    RandomEvidence, Report, Scene, Stats,
};
use crate::{controls::Controls, limiter::Limiter, mono_ms, threads::Threads, VERSION};
use sf_device::{CpuSnapshot, GpuAxis, HandoffReport, Pending};
use std::{fmt::Write, io};

const LIMIT: usize = 8191;

pub(super) struct Cpu {
    unchanged:bool,
    hw_min:i64,
    id: u32,
    pub state: CpuSnapshot,
    pub goal: i64,
    pub result: &'static str,
    gate: &'static str,
    reason: Option<&'static str>,
    report: Report,
}
#[cfg(test)]
impl Cpu {
    pub(super) fn audit_test(id:u32,goal:i64)->Self {
        Self{id,goal,hw_min:300000,unchanged:true,state:CpuSnapshot{id,min_khz:Some(384000),max_khz:Some(goal),cur_khz:Some(goal)},
            result:"matched",gate:"matched",reason:None,report:Report::default()}
    }
}
struct Gpu {
    goal: i64,
    request: i64,
    measured: i64,
    backend: u32,
    result: &'static str,
    report: Report,
}

pub(super) struct Receipt<'a> {
    tick: u64,
    observed: i64,
    pid: u32,
    scene: Scene,
    action: ControlAction,
    failures: u32,
    game_cap: bool,
    pending: Pending,
    receipt: HandoffReport,
    holding: bool,
    restoring: bool,
    active: bool,
    cfg: &'a Config,
    input: &'a Input,
    backend: &'static str,
    count: u64,
    lost: u64,
    stats: &'a Stats,
    controls: &'a Controls,
    limiter: &'a Limiter,
    threads: &'a Threads,
    min_state: &'static str,
    ev_num: u8,
    ev_why: &'static str,
    rows: Vec<Cpu>,
    gpu: Gpu,
    drift: &'a [Drift; 17],
    kin: Kin,
    dropped: u64,
    standby_enabled: bool,
    sleeping: bool,
    eff: &'a super::efficiency::Efficiency,
}

impl Daemon {
    pub(super) fn observe_receipt<'a>(
        &'a mut self,
        paths: &Paths,
        input: &'a Input,
    ) -> io::Result<Receipt<'a>> {
        let observed = mono_ms();
        let pending = self.e.pending();
        let receipt = self.e.handoff_report();
        let holding = self.scene == Scene::FocusGap;
        let restoring = self.retry_handoff
            || (!holding
                && !self.scene.applies()
                && self.game_cap.is_none()
                && !pending.is_empty());
        let active = self.scene.applies() && !restoring && self.failures == 0;
        let pid = std::process::id();
        let ev = if self.action != ControlAction::Apply
            && self.cfg.cpumax_random_evidence == RandomEvidence::Required
        {
            "inactive"
        } else {
            self.random_reason
        };
        let daily_metrics=self.scene==Scene::Normal && input.confirmed && input.screen==Some(true)
            && !input.camera && !input.frame.camera && !input.boot && !input.sample.charging
            && input.package.as_deref().is_some_and(|name|!self.cfg.is_game(name));
        let mut settled=0;
        let (policies, states) = self.e.measured_policies(&mut settled)?;
        let all_busy = self.cfg.cpumax_random_evidence == RandomEvidence::Required
            && self.action == ControlAction::Apply
            && ev == "ok"
            && !policies.is_empty()
            && policies.iter().all(|p| {
                self.quiet
                    .peak(p.members)
                    .is_some_and(|v| v >= crate::limiter::LOW_PCT)
            });
        let (ev_num, ev_why) = if all_busy {
            (0, "cpu_busy")
        } else {
            (u8::from(ev == "ok"), ev)
        };
        let mut rows = Vec::with_capacity(policies.len());
        for id in 0..16 {
            if !policies.iter().any(|p| p.id as usize == id) {
                self.drift[id].reset();
                self.e.take_patrol_max(id);
                self.eff.missing(id);
            }
        }
        for (p, state) in policies.iter().zip(states) {
            let id = p.id as usize;
            let active = active && self.controls.offline() & p.members == 0;
            let goal = if active { self.cpu[id].goal } else { 0 };
            let max = state.max_khz.unwrap_or(0);
            let result = match (active, self.cpu[id].result) {
                (false, _) => "inactive",
                (true, "matched") if max != goal => "unconfirmed",
                (true, "lower") if max <= 0 || max >= goal => "unconfirmed",
                (_, result) => result,
            };
            let gate = self.e.cpu_gate(id as u32);
            // Always export a diagnostic reason. A missing gate means this policy
            // was not reached by the device write path in this frame, not success.
            let gate = if !active {"inactive"}
            else if result=="unconfirmed" && matches!(gate,"system_equal"|"system_lower"|"recap"|"baseline") {
                "readback_changed"
            } else if self.submitted[id] && result=="pending" && max>goal
                && self.cfg.cpumax_half_step && self.cpu[id].applied_value()==Some(max) {
                "ramp"
            } else if gate == "-" {
                match result {
                    "pending" if self.submitted[id] => "ownership",
                    "pending" => "not_attempted",
                    "matched" => "matched",
                    "inactive" => "inactive",
                    _ => "unreported",
                }
            } else {
                gate
            };
            let reason = if self.cfg.cpumax_random_evidence == RandomEvidence::Required {
                Some(if !active {
                    "inactive"
                } else if result == "pending" || result == "unconfirmed" {
                    "readback_pending"
                } else if let Some(old) = self.random[id] {
                    if max == old.trial {
                        "trial"
                    } else if max < old.trial {
                        "external_lower"
                    } else {
                        "readback_pending"
                    }
                } else if result == "lower" {
                    "external_lower"
                } else if self
                    .quiet
                    .peak(p.members)
                    .is_some_and(|v| v >= crate::limiter::LOW_PCT)
                {
                    "cpu_busy"
                } else {
                    self.random_reason
                })
            } else {
                None
            };
            let before = self.e.take_patrol_max(id);
            self.drift[id].observe(
                (goal, p.members),
                before,
                max,
                self.e.owns_cpu_request(p.id),
                self.submitted[id],
                observed,
            );
            let journal=self.e.owns_cpu_request(p.id);
            self.eff.observe(observed,daily_metrics && active && self.action==ControlAction::Apply,id,super::efficiency::Evidence{
                goal,effective:max,result,gate,members:p.members,journal,
                confirmed:journal && max==goal && settled & (1 << id) != 0,
            });
            rows.push(Cpu {
                unchanged:before==Some(max),
                hw_min:p.hw_min,
                id: p.id,
                state,
                goal,
                result,
                gate,
                reason,
                report: self.cpu[id],
            });
        }
        let (gpu,gpu_held)=self.e.measured_gpu().ok().flatten()
            .map_or((None,false),|(g,held)|(Some(g),held));
        let measured = gpu.as_ref().and_then(|x| x.max_hz).unwrap_or(0);
        let goal = if active { self.gpu.goal } else { 0 };
        let request = if active { self.gpu_request } else { 0 };
        let mut result = if !active { "inactive" } else { self.gpu.result };
        let gpu_backend = match gpu.as_ref().map(|g| g.axis) {
            Some(GpuAxis::Hz | GpuAxis::Mhz) => 1,
            Some(GpuAxis::PwrLevel) => 2,
            Some(GpuAxis::Ged) => 3,
            _ => 0,
        };
        if result == "matched"
            && (goal <= 0
                || measured != goal
                || gpu_backend == 0
                || !gpu.as_ref().is_some_and(|g| {
                    g.frequencies.contains(&goal)
                        && g.min_hz
                            .is_none_or(|floor| floor <= g.hw_min || floor < goal)
                }))
        {
            result = "unconfirmed";
        }
        let path = gpu.as_ref().map(|g| g.path);
        if self.gpu_path != path {
            self.drift[16].reset();
            self.gpu_path = path;
            self.eff.missing(16);
        }
        let before = self
            .gpu_before
            .filter(|(p, _)| Some(*p) == path)
            .map(|(_, v)| v);
        self.drift[16].observe(
            (goal, gpu_backend),
            before,
            measured,
            self.e.owns_gpu_request(),
            self.submitted[16] && before.is_some(),
            observed,
        );
        let journal_ok = !restoring
            && !pending.walt
            && !pending.msm
            && !pending.mtk
            && !pending.fault
            && pending.masked == 0
            && pending.settling == 0;
        let gpu_clamp = result == "lower" || (measured > 0 && measured < goal);
        let blocked = self.controls.has_effects()
            || self.temporary.iter().any(Option::is_some)
            || !journal_ok
            || gpu_clamp
            || gpu.is_none()
            || matches!(result, "pending" | "unconfirmed" | "invalid");
        let kin = self.sample_kin(paths, input, &policies, &rows, gpu.as_ref(), blocked);
        self.eff.deferred=self.e.fqm_deferred();
        self.eff.queries=sf_foreground::query_costs();
        self.eff.restore=self.e.restore_cost();
        let journal=self.e.owns_gpu_request();
        self.eff.observe(observed,daily_metrics && active && self.action==ControlAction::Apply,16,super::efficiency::Evidence{
            goal,effective:measured,result,gate:"-",members:gpu_backend,journal,
            confirmed:journal && measured==goal && gpu_held,
        });
        use super::audit::Block;
        let basic=daily_metrics && journal_ok && self.basic_window(input,restoring);
        let limiter=self.cfg.enabled("LIMITER");
        self.eff.eligible=basic && !limiter;
        // Never merge a notification because of this exception. Only the
        // ordinary deadline can be extended, and only after fresh checks.
        self.eff.only_wait=basic && limiter && self.cfg.cpumax_random_drop_pct==0 && self.cfg.fields.on("LIMITER_APPS",true)
            && !self.cfg.cpumax_half_step && !rows.is_empty() && policies.len()==rows.len()
            && policies.iter().zip(&rows).all(|(p,r)|p.id==r.state.id && super::pace::wide_only(p,r.goal));
        let plain_window=self.eff.eligible && input.source=="window" && input.overlay_valid
            && !self.cfg.cpumax_half_step
            && !self.submitted[16] && matches!(result,"matched"|"lower"|"inactive")
            && !matches!(input.frame.category, Some(0|5));
        self.eff.window_frame=plain_window && self.cfg.cpumax_random_drop_pct==0;
        let age=observed.saturating_sub(input.now);
        #[cfg(test)] let age=paths.replay_age_ms.unwrap_or(age);
        // Eligibility only for a timer extension. Use the bounds we already
        // read, never turn this data into an actuator or a cached focus.
        let idle_only=self.eff.only_wait && input.source=="window" && input.overlay_valid
            && !self.submitted[16] && matches!(result,"matched"|"lower"|"inactive") && !matches!(input.frame.category,Some(0|5));
        let mut why=if !daily_metrics || !active || input.source!="window" || !input.overlay_valid {Block::Protected}
            else if !journal_ok {Block::Recovery}
            else if self.submitted.iter().any(|x|*x) {Block::Submitted}
            else if self.cfg.fields.get("PROBE_CADENCE")!=Some("1") {Block::Disabled}
            else if limiter && !idle_only {Block::Trial}
            else if !(plain_window || idle_only) {Block::Conflict}
            else if rows.is_empty() || rows.len()>4 {Block::Table}
            else {self.pace_reason(input,age)};
        if why==Block::Ready {
            let mut bounds=[(0,0);16];
            let ok=rows.iter().all(|r| {
                let (Some(lo),Some(hi))=(r.state.min_khz,r.state.max_khz) else{return false};
                bounds[r.id as usize]=(lo,hi);
                r.hw_min>0 && lo>=r.hw_min && lo<hi && r.goal>0 && hi<=r.goal && matches!(r.result,"matched"|"lower")
            });
            self.eff.pace.record(observed,bounds,measured,ok);
            if !ok {why=Block::Floor;} else if !self.can_checkpoint(){why=Block::First;}
        } else {self.eff.pace.reset();}
        if let Some(a)=self.eff.audit.as_mut(){a.pace(why);}
        if self.scene==Scene::Normal && self.action==ControlAction::Apply {
            let mut alerts=self.events.armed;
            let safe=self.eff.eligible && input.overlay_valid && !self.cfg.cpumax_half_step
                && self.cfg.cpumax_random_drop_pct==0 && !self.submitted[16]
                && matches!(result,"matched"|"lower"|"inactive")
                && !matches!(input.frame.category,Some(0|5))
                && matches!(input.frame.mode,Mode::Global) && !self.game_pending
                && (0..=350).contains(&age);
            let mut quiet=0u16;
            for (pol,row) in policies.iter().zip(&rows){
                let id=pol.id as usize;
                let no_row=!self.e.owns_cpu_request(pol.id) && !self.e.has_cpu_record(pol.id);
                let watch=pol.members!=0 && pol.members & !0xffff == 0
                    && !policies.iter().any(|other|other.id!=pol.id && pol.members&other.members!=0)
                    && row.state.min_khz.is_some_and(|min|min>0 && min<row.goal)
                    && (0..16).all(|j|pol.members&(1<<j)==0 || i64::from(alerts[j])==row.goal);
                let same=matches!(row.gate,"not_attempted") || row.unchanged;
                if let Some(level)=self.plans[id].quiet_threshold(pol,input.now,self.e.cpu_gate(pol.id),row.state.max_khz,
                    safe && no_row && watch && same && row.result=="pending") {
                    for (j,v) in alerts.iter_mut().enumerate(){if pol.members&(1<<j)!=0 {*v=level;}}
                    quiet|=1<<id;
                }
            }
            self.events.arm(input.now,alerts);
            self.eff.note_arms(if self.events.stream.backend()==1 {quiet}else{0});
        } else {self.eff.idle_axes=0;}
        // Phase 2 is post-action observation only. No proposed ceiling is
        // returned to apply_cpu and no input stream is opened.
        let sample=&input.sample;
        let now_boot=crate::service::elapsed_ms();
        let gate=if !daily_metrics || !active || !input.overlay_valid || !journal_ok || self.action!=ControlAction::Apply
            || !matches!(input.source.as_str(),"acc"|"top"|"window") || !matches!(input.frame.mode,Mode::Global)
            || matches!(input.frame.category,Some(0|5)) || sample.stat_power!="on" || self.game_pending || self.game_cap.is_some()
            || self.threads.has_pending() || self.controls.offline()!=0 || self.retry_handoff {
            Some("protected")
        } else if self.cfg.cpumax_half_step || self.cfg.cpumax_random_drop_pct>0 || self.cfg.enabled("LIMITER")
            || self.cfg.enabled("BIG_MIN") || self.cfg.enabled("BIG_OFFLINE") || self.temporary.iter().any(Option::is_some)
            || self.random.iter().any(Option::is_some) || self.submitted.iter().any(|b|*b) {
            Some("conflict")
        } else if !sample.measured_ms.is_some_and(|t| t>0 && (0..=6000).contains(&now_boot.saturating_sub(t)))
            || !(0..=350).contains(&age) {Some("missing")} else {None};
        if daily_metrics && active && !self.active_trial(){
            self.eff.eco.map.refresh(&paths.root,&policies,observed);
        }
        self.eff.eco.report(input,&policies,&rows,settled,gate);
        // Observations can veto, but they never grant a write, even when all
        // historical observations indicate a gain. Do not mix active trials.
        let natural=daily_metrics && active && journal_ok && !blocked && !self.active_trial()
            && input.overlay_valid && input.frame.mode==Mode::Global && (0..=350).contains(&age)
            && matches!(input.source.as_str(),"top"|"window"|"acc") && sample.stat_power=="on"
            && !self.submitted.iter().any(|x|*x) && self.random.iter().all(Option::is_none)
            && sample.measured_ms.is_some_and(|t| t>0 && (0..=6000).contains(&now_boot.saturating_sub(t)));
        self.eff.eco.pairing.observe(input,&policies,&rows,measured,natural && !self.cfg.cpumax_half_step && self.cfg.cpumax_random_drop_pct==0);
        self.eff.study.observe(input,&self.eff.eco.map,&policies,&rows,measured,
            gate.is_none() && !gpu_clamp && result=="matched" && !self.active_trial() && !self.cfg.has_app_mode(input.package.as_deref().unwrap_or(""))
            && input.frame.ai==[0;3] && input.frame.dynamic_delta==0 && !self.cfg.enabled("GPU_BOOST_OFF")
            && !self.cfg.enabled("THREAD_ALLOC") && !self.cfg.enabled("THREAD_ALLOC_GAME"));
        self.eff.shadow.observe(paths,input,&policies,&rows,settled,gate);
        if let Some(a)=self.eff.audit.as_mut(){
            // An observation cannot publish any information to the control path.
            let block=if !daily_metrics || self.cfg.fields.get("STRATEGY")!=Some("cap") || self.cfg.smart || !input.overlay_valid || input.frame.ai!=[0;3]
                || !matches!(input.frame.category,Some(2..=4)) || input.frame.screen_off || input.frame.dynamic_delta!=0
                || input.package.as_deref().is_none_or(|app| self.cfg.has_app_mode(app)
                    || self.cfg.members.get(crate::config::package(app)).copied()!=input.frame.category) || !matches!(input.source.as_str(),"top"|"window")
                || !matches!(input.frame.mode,Mode::Global) || sample.stat_power!="on" {Some(Block::Protected)}
            else if !active || !journal_ok || self.retry_handoff || !matches!(self.action,ControlAction::Apply) {Some(Block::Recovery)}
            else if self.submitted.iter().any(|x|*x) {Some(Block::Submitted)}
            else if self.cfg.cpumax_random_drop_pct>0 {Some(Block::Random)}
            else if self.cfg.cpumax_half_step || self.cfg.enabled("BIG_OFFLINE") || self.cfg.enabled("BIG_MIN") {Some(Block::Conflict)}
            else if self.cfg.fields.on("LIMITER",false) && !limiter {Some(Block::Unauthorized)}
            else if limiter || self.temporary.iter().any(Option::is_some) {Some(Block::Trial)}
            else if self.cfg.enabled("GPU_BOOST_OFF") || self.cfg.enabled("THREAD_ALLOC")
                || self.cfg.enabled("THREAD_ALLOC_GAME") || self.cfg.scene_limits(input).is_some()
                || matches!(result,"pending"|"unconfirmed"|"invalid") {Some(Block::Conflict)}
            else {gate.map(|x|match x {"missing"=>Block::Stale,"conflict"=>Block::Conflict,_=>Block::Protected})};
            a.observe(paths,input,&policies,&rows,settled,block,&self.eff.eco.map);
        }
        let gpu = Gpu {
            goal,
            request,
            result,
            measured,
            backend: gpu_backend,
            report: self.gpu,
        };
        let backend = self.events.backend();
        let count = self.events.stats.count + self.events.stream_seen();
        let lost = self.events.stats.lost + self.events.stream_lost();
        Ok(Receipt {
            tick: self.tick,
            observed,
            pid,
            scene: self.scene,
            action: self.action,
            failures: self.failures,
            game_cap: self.game_cap.is_some(),
            pending,
            receipt,
            holding,
            restoring,
            active,
            cfg: &self.cfg,
            input,
            backend,
            count,
            lost,
            stats: &self.events.stats,
            controls: &self.controls,
            limiter: &self.limiter,
            threads: &self.threads,
            min_state: self.min_state,
            ev_num,
            ev_why,
            rows,
            gpu,
            drift: &self.drift,
            kin,
            dropped: self.history.dropped,
            standby_enabled: self.standby.limits.enabled,
            sleeping: self.sleeping(),
            eff: &self.eff,
        })
    }
}

impl Receipt<'_> {
    pub(super) fn render(&self, fas: &str) -> String {
        let Self {
            observed,
            pending,
            receipt,
            holding,
            restoring,
            input,
            active,
            ..
        } = *self;
        let mut out = String::with_capacity(4608);
        let _ = writeln!(out, "snapshot_seq={}\nsnapshot_ms={observed}", self.tick);
        let pkg = input
            .package
            .as_deref()
            .filter(|v| input.screen == Some(true) && crate::config::valid_package(v))
            .unwrap_or("-");
        let game = self.scene == Scene::Game;
        let listed = self.cfg.is_game(pkg);
        let game_pkg = if game && input.confirmed && listed {
            pkg
        } else {
            "-"
        };
        let game_off = game && input.screen != Some(true);
        let _ = writeln!(
            out,
            "sf_options=1\nsoff_game={}\ngame_pkg={game_pkg}\nsoff_keep={}",
            u8::from(game_off),
            u8::from(self.scene == Scene::ScreenCap)
        );
        let src = if input.source.len() < 32
            && input
                .source
                .bytes()
                .all(|b| b.is_ascii_alphabetic() || b == b'_')
        {
            &input.source
        } else {
            "sys"
        };
        let category = input
            .frame
            .category
            .and_then(|i| crate::config::GROUPS.get(i))
            .copied()
            .unwrap_or("-");
        let game_cap = u8::from(self.game_cap);
        let _=writeln!(out,"cap_only=1\ncpu_downonly=1\nstrat={}\nfg={pkg}\nfgsrc={src}\ncat={category}\ngame_cap={game_cap}\nhandoff_pending={}\nwalt_cap_pending={}\ncpu_control={}\ncap_pending={}\nboot_full={}\ninterval={}",u8::from(self.cfg.smart),u8::from(restoring),u8::from(pending.walt),if restoring || holding {"pending"}else{"downonly"},pending.settling,self.cfg.boot,self.cfg.interval);
        let _=writeln!(out,"handoff_submitted={}\nhandoff_matched={}\nhandoff_external_overridden={}\nhandoff_released={}\nhandoff_stale_boot={}\nhandoff_unresolved={}",
            receipt.submitted,receipt.matched,receipt.external_overridden,
            receipt.released,receipt.stale_boot,receipt.unresolved);
        metrics(&mut out, &input.sample);
        let fgtype = if listed {
            0
        } else {
            match category {
                "video" => 2,
                "social" => 4,
                "reading" | "news" => 5,
                "audio" => 1,
                _ => -1,
            }
        };
        let cat = input
            .frame
            .category
            .and_then(|i| self.cfg.cat.get(i))
            .copied()
            .unwrap_or_default();
        let base = if self.cfg.smart { "fsm" } else { "global" };
        let (cpu_app, gpu_app) = match input.frame.mode {
            Mode::Target {
                uniform,
                big,
                little,
                gpu,
            } => (uniform > 0 || big > 0 || little > 0, gpu > 0),
            _ => (false, false),
        };
        let source = |app: bool, cat: bool| {
            if !active {
                self.scene.reason()
            } else if app {
                "app"
            } else if cat {
                "category"
            } else {
                base
            }
        };
        let cpu_src = source(
            cpu_app || input.frame.ai[..2] != [0, 0],
            input.frame.category.is_some(),
        );
        let gpu_src = source(gpu_app || input.frame.ai[2] > 0, cat.1 > 0);
        let fsm = if self.cfg.smart && (input.sample.measured_ms.is_some() || input.sample.fsm == 5)
        {
            input.sample.fsm
        } else {
            -1
        };
        let _=writeln!(out,"fgtype={fgtype}\nsrc={cpu_src}\ngsrc={gpu_src}\ncatcpu={}\ncatgpu={}\nsmart={fsm}\nfsm={fsm}\nkin_protocol=3\nprofile={}\nconfig_failures={}",
            cat.0[0],cat.1,if self.cfg.profile_id.is_empty(){"-"}else{&self.cfg.profile_id},self.failures);
        let _=writeln!(out,"ver={VERSION}\nstate={}\nreason={}\npid={}\ntick={}\nscreen={}\nmin_control=system\ncap_events={}\ncap_event_count={}\ncap_event_lost={}\ncap_event_errno={}\ncap_event_wakes={}\ncap_cpu_writes={}\ncap_gpu_writes={}\ncap_event_checks={}\nwalt_cap_active=0\ncminw=0\n",self.scene.state(),self.scene.reason(),self.pid,self.tick,match input.screen {Some(true)=>"on",Some(false)=>"off",None=>"unknown"},self.backend,self.count,self.lost,self.stats.errno,self.stats.wakes,self.stats.cpu,self.stats.gpu,self.stats.checks);
        let (scene_cat, scene_stage, scene_core) = match self.cfg.scene_limits(input) {
            Some(r) if self.cfg.smart => ("-", r.label(true), i32::from(r.core)),
            Some(r) => (r.label(false), "-", i32::from(r.core)),
            None => ("-", "-", -1),
        };
        let _=writeln!(out,"r4_scene=1\nscene_category={scene_cat}\nscene_stage={scene_stage}\nscene_core={scene_core}");
        self.controls.status(&mut out, self.min_state);
        self.limiter.status(&mut out);
        self.threads.status(&mut out);
        let (ev_num, ev_why) = (self.ev_num, self.ev_why);
        let _ = writeln!(out, "rnd_ev={ev_num}\nrnd_why={ev_why}");
        for row in &self.rows {
            let Cpu {
                id,
                goal,
                result,
                gate,
                reason,
                ref state,
                ..
            } = *row;
            let max = state.max_khz.unwrap_or(0);
            let _ = writeln!(out, "cpu_gate_{id}={gate}");
            let _=writeln!(out,"cpu_goal_{id}={goal}\ncpu_result_{id}={result}\ncpu_min_khz_{id}={}\ncpu_max_khz_{id}={max}\ncpu_cur_khz_{id}={}\ncpucur_{id}={max}",state.min_khz.unwrap_or(0),state.cur_khz.unwrap_or(0));
            if let Some(why) = reason {
                let _ = writeln!(out, "rnd_policy_{id}={why}");
            }
            self.drift[id as usize].append(&mut out, format_args!("cpu_{id}"));
        }
        let Gpu {
            goal,
            result,
            request,
            measured,
            backend,
            ..
        } = self.gpu;
        self.drift[16].append(&mut out, "gpu");
        let waiting = u8::from(result == "pending");
        let _=writeln!(out,"gpu_goal={goal}\ngpu_result={result}\ngpu_request={request}\ngpu_cap={request},{goal},{measured},{backend},{waiting}");
        self.kin.append(&mut out, self.cfg);
        out.push_str(fas);
        // Legacy including Kin and FAS goes first. Drop the entire optional
        // extension, never a partial receipt, if the protocol budget is tight.
        let legacy_len = out.len();
        let _ = writeln!(
            out,
            "control_action={}\nhistory_dropped={}",
            self.action.label(),
            self.dropped
        );
        let _ = writeln!(
            out,
            "standby_enabled={}\nstandby_active={}",
            u8::from(self.standby_enabled),
            u8::from(self.sleeping)
        );
        for row in &self.rows {
            let id = row.id;
            row.report.append(
                &mut out,
                Some(id),
                self.action,
                row.state.max_khz.unwrap_or(0),
                row.result,
            );
        }
        self.gpu
            .report
            .append(&mut out, None, self.action, measured, result);
        if out.len() > LIMIT {
            out.truncate(legacy_len);
        } else {
            let start=out.len();
            self.eff.render(&mut out);
            if out.len()==start {return out;}
            for row in &self.rows {
                if row.hw_min>0 {let _=writeln!(out,"cpu_hw_min_khz_{}={}",row.id,row.hw_min);}
            }
            if out.len()>LIMIT {out.truncate(start);} else {self.eff.study.render(&mut out);}
        }
        out
    }
}
