// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0
//! A single coordinator owns all frequency requests. An observer is only a
//! hint to obtain a new, complete input, never permission to write hardware.
use crate::{config::{Config, Mode, RandomEvidence}, lifecycle::{self,Owner},mono_ms,policy::Frame,Paths,VERSION};
use policy_core::GpuPlan;
use sf_device::{CpuSnapshot, Engine, GpuAxis, GpuSnapshot, Pending, Policy, Status};
use sf_events::Events;
use std::{fmt::Write, io, time::Duration};

mod control;
mod history;
mod drift;
mod plan;
mod report;
use control::ControlAction;
use history::History;
use plan::{CpuPlan, Gate, Proposal};
use report::Report;

// These are observations from status(), never the previous write request.
struct Readback<'a> {
    policy: &'a Policy,
    state: CpuSnapshot,
    goal: i64,
    result: &'static str,
}

#[derive(Clone,Copy)]
struct RandomTrial { base:i64, trial:i64, members:u32 }

struct KinReadback<'a> {
    policies: &'a [Policy],
    rows: &'a [Readback<'a>],
    gpu: Option<&'a GpuSnapshot>,
    blocked: bool,
}

impl Readback<'_> {
    fn axis(&self, out:&mut String, paths:&Paths, axis:usize, votes:Option<&[i64;16]>) -> bool {
        use std::os::unix::fs::MetadataExt;
        let p=self.policy;
        let (id,lo,hi,goal)=(p.id,p.hw_min,p.hw_max,self.goal);
        let got=self.state.max_khz.unwrap_or(0);
        let floor=self.state.min_khz.unwrap_or(0);
        let dir=paths.cpus().join(format!("cpufreq/policy{id}"));
        let writable=dir.join("scaling_max_freq").symlink_metadata().is_ok_and(|m|
            m.is_file() && m.mode() & 0o222 != 0);
        // Engine may fall back to max(OPP) when cpuinfo_max is missing.
        // Such a fallback is not a confirmed hardware axis for Kin.
        let bound=|name:&str| crate::read_small(&dir.join(name),63).ok()
            .and_then(|b|std::str::from_utf8(&b).ok()?.trim_end().parse::<i64>().ok());
        let table=(3..=256).contains(&p.frequencies.len()) && p.frequencies.first()==Some(&lo)
            && (100_000..hi).contains(&lo) && hi<=8_000_000 && p.frequencies.contains(&goal)
            && bound("cpuinfo_min_freq")==Some(lo) && bound("cpuinfo_max_freq")==Some(hi);
        let pending=!writable || !table || floor<lo || floor>=goal || got<=floor || got>hi
            || !matches!(self.result,"matched"|"lower");
        let clamped=(got>0 && got<goal) || votes.is_some_and(|v|v.iter().enumerate().any(|(cpu,&cap)|
            p.members & (1<<cpu)!=0 && cap>0 && cap<hi && cap<=goal));
        let _=writeln!(out,"kin_cpu{axis}={id},{lo},{hi},{goal},{got},{},{},{}",
            u8::from(got<=0),u8::from(pending),u8::from(clamped));
        !pending && !clamped && got==goal && self.result=="matched"
    }
}

fn metrics(out:&mut String, s:&sf_sensors::Sample) {
    let chg=if s.stat_power=="unknown" {-1} else {i32::from(s.charging)};
    let temp=if s.temperature_milli>0 {s.temperature_milli/1000} else {-1};
    let _=writeln!(out,"batt={}\ntemp={temp}\nchg={chg}\nth={}\nbcut={}\npsi={}\ndlt={}",
        s.capacity,s.thermal_steps,s.battery_cut,s.psi_steps,s.delta);
    let _=writeln!(out,"skin={}\nadpf={}\nstall={}\npsib={}\navg10={}\npsiv={}\npsifrz={}\ncur={}\npw={}",
        s.skin_c,s.adpf,s.stall,s.psi_base,s.avg10x100,s.psi_pct,s.psi_frozen,s.current_ma,s.power_mw);
    let _=writeln!(out,"stat_power={}\nstat_meter={}\nstat_on_ms={}\nstat_off_ms={}\nstat_off_uah={}\nenergy_mj={}\nenergy_seconds={}",
        s.stat_power,s.meter,s.covered_ms,s.off_ms,s.off_uah,s.energy_mj,s.covered_ms/1000);
    let _=writeln!(out,"smart_cpu={}\nsmart_gpu={}\nsmart_temp={}\nprime={}\nfsmw={}\nrelief={}",
        s.cpu_busy,s.gpu_busy,s.smart_temp,s.prime,s.wait,s.relief_mask);
    if let Some(t)=s.tuning {
        let _=writeln!(out,"fsm_bounds={}\nfsm_learn={}\nlearn_gen={}\nlearn_origin={}\nlearn_sessions={}\nlearn_observations={}\nlearn_note={}\nacnf={}\nconf_model={}",
            u8::from(t.bounds),u8::from(t.learn),t.generation,t.origin,t.sessions,t.observations,t.note,t.confidence,t.confidence);
        let _=writeln!(out,"battery_bias={}\nlearn_progress={}\nlearn_rate={}\nlearning_weight={}\nkin_hot={}\nkin_lowbat={}",
            t.bias,t.progress,t.rate,t.weight,u8::from(t.hot),u8::from(t.low_battery));
    }
}

#[derive(Debug,Clone,Copy,PartialEq,Eq)]
pub enum Scene { Normal, ScreenCap, Game, Full, Boot, Camera, Off, Unknown, FocusGap, Recovery }
impl Scene {
    fn applies(self)->bool {matches!(self,Self::Normal|Self::ScreenCap)}
    fn state(self)->&'static str {
        match self {Self::Normal|Self::ScreenCap=>"normal",Self::Recovery=>"recovery",
            Self::FocusGap|Self::Unknown=>"unknown",Self::Game=>"game",_=>"full"}
    }
    fn reason(self)->&'static str {
        match self {Self::Normal|Self::ScreenCap=>"-",Self::Game=>"game",Self::Full=>"app_full",Self::Boot=>"boot",Self::Camera=>"camera",Self::Off=>"screen",Self::Unknown=>"unknown",Self::FocusGap=>"focus_wait",Self::Recovery=>"config"}
    }
}
#[derive(Debug,Clone,Default)]
pub struct Input {
    pub now:i64,
    pub screen:Option<bool>,
    pub package:Option<String>,
    pub confirmed:bool,
    pub source:String,
    pub boot:bool,
    pub camera:bool,
    pub frame:Frame,
    pub sample:sf_sensors::Sample,
    pub overlay_valid:bool,
}
#[derive(Default)]
pub struct Selector {missing_since:Option<i64>,game:bool,previous:String,daily:String}
impl Selector {
    pub fn classify(&mut self,c:&Config,input:&Input)->Scene {
        // Darkness hides the foreground. Never manufacture a new name or
        // reuse a torn observation, a game, a full-app or camera exit.
        if input.screen==Some(false) {
            self.missing_since=None;
            if self.game {return Scene::Game;}
            if self.daily.is_empty() || input.boot || input.camera || c.is_game(&self.daily) {
                return Scene::Off;
            }
            let keep=match c.mode(&self.daily) {
                Mode::Full|Mode::Soff=>false,
                Mode::Keep=>true,
                _=>match c.fields.get("SCREEN_POLICY") {
                    Some("cap")=>true, Some("uncap")=>false,
                    _=>!c.fields.on("SCREEN_UNCAP",false),
                },
            };
            return if keep {Scene::ScreenCap}else{Scene::Off};
        }
        self.daily.clear();
        let Some(name)=input.package.as_deref().filter(|s|crate::config::valid_package(s)) else {
            self.missing_since=None;
            return if self.game {Scene::Game}else{Scene::Unknown};
        };
        // FSM 5 describes demand, not permission to restore Max.
        if c.is_game(name) {
            self.game=true;self.missing_since=None;self.previous=name.into();return Scene::Game;
        }
        if self.game {
            if input.screen!=Some(true) || !input.confirmed {self.missing_since=None;return Scene::Game;}
            if self.previous!=name {self.missing_since=None;self.previous=name.into();}
            let elapsed=input.now.saturating_sub(*self.missing_since.get_or_insert(input.now));
            if input.source!="window" && elapsed<i64::from(c.grace)*1000 {return Scene::Game;}
            self.game=false;self.missing_since=None;
        }
        if input.boot {return Scene::Boot;}
        let mode=c.mode(name);
        if mode==Mode::Full {return Scene::Full;}
        if input.camera {return Scene::Camera;}
        if input.screen!=Some(true) || !input.confirmed {return Scene::Unknown;}
        if !input.frame.camera {self.daily.push_str(name);}
        Scene::Normal
    }
}
/// Only for the optional extra step. `now` and measured_ms are BOOTTIME,
/// not the coordinator's MONOTONIC dwell clock. Never use PSI as CPU load.
fn quiet_sample(s: &sf_sensors::Sample, smart: bool, now: i64) -> Result<(), &'static str> {
    if s.charging { return Err("charging"); }
    if s.stat_power != "on" || s.power_mw <= 0 { return Err("power_unknown"); }
    if s.psi_pct < 0 || s.avg10x100 < 0 { return Err("psi_unknown"); }
    if s.avg10x100 > 1000 || s.psi_pct > 10 { return Err("psi_high"); }
    if !s.measured_ms.is_some_and(|t| t > 0 && (0..=15_000).contains(&now.saturating_sub(t))) {
        return Err("stale");
    }
    if s.temperature_milli < 1000 { return Err("temp_unknown"); }
    if smart {
        if !(0..=1).contains(&s.fsm) { return Err("busy_stage"); }
        if s.wait != 0 { return Err("waiting"); }
        if s.relief_mask != 0 { return Err("relief"); }
        if s.cpu_busy < 0 || s.peak < 0 { return Err("load_unknown"); }
    }
    Ok(())
}

#[derive(Default)]
struct Stats {count:u64,lost:u64,wakes:u64,checks:u64,cpu:u64,gpu:u64,errno:i32}
struct Watch {
    stream:Events,
    stats:Stats,
    active:bool,
    perf_only:bool,
    retry:i64,
    enabled:bool,
}
impl Watch {
    fn new(enabled:bool)->Self {
        Self{stream:Events::start(0),stats:Stats::default(),active:false,perf_only:false,retry:0,enabled}
    }
    fn suspend(&mut self) {
        if !self.active {return;}
        self.stats.count=self.stats.count.saturating_add(self.stream.seen());
        self.stats.lost=self.stats.lost.saturating_add(self.stream.lost());
        self.stream=Events::start(0);self.active=false;
    }
    fn fail(&mut self,now:i64,backend:i32){
        self.stats.errno=self.stream.error().max(1);
        self.suspend();self.active=true;self.perf_only=backend==1;
        self.retry=now+if self.perf_only {0}else{60_000};
    }
    fn arm(&mut self,now:i64,goals:[u32;16]) {
        self.active=true;
        if !self.enabled{return;}
        if self.stream.backend()==0 && now>=self.retry {
            self.stream=Events::start(if self.perf_only{3}else{1});
            self.stats.errno=self.stream.error();
            if self.stream.backend()==0 {self.retry=now+60_000;self.perf_only=false;return;}
        }
        let was=self.stream.backend();if was==0{return;}
        for (i,hz) in goals.into_iter().enumerate() {self.stream.target(i as i32,hz);}
        if self.stream.fd()<0{self.fail(now,was);}
    }
    fn stream_seen(&self)->u64 { self.stream.seen() }
    fn stream_lost(&self)->u64 { self.stream.lost() }
    fn backend(&self)->&'static str {
        match self.stream.backend(){1=>"ebpf",2=>"perf",_ if self.active=>"poll",_=>"off"}
    }
    fn wait(&mut self,delay:i32)->io::Result<u32>{
        let mut f=libc::pollfd{fd:self.stream.fd(),events:libc::POLLIN,revents:0};
        // SAFETY: f is a single initialized descriptor for this bounded poll.
        let n=unsafe{libc::poll(&mut f,1,delay)};
        if n<0 {let e=io::Error::last_os_error();if e.kind()==io::ErrorKind::Interrupted{return Ok(0);}return Err(e);}
        if n==0 {return Ok(0);}
        self.stats.wakes+=1;
        let was=self.stream.backend();let lost=self.stream.lost();
        let bits=self.stream.drain();
        if self.stream.fd()<0 || self.stream.lost()>lost || f.revents&(libc::POLLERR|libc::POLLNVAL|libc::POLLHUP)!=0 {self.fail(mono_ms(),was);}
        Ok(bits)
    }
}

pub struct Daemon {
    owner:Owner,
    selector:Selector,
    scene:Scene,
    e:Engine,
    events:Watch,
    fas:sf_fas::Observer,
    controls:crate::controls::Controls,
    threads:crate::threads::Threads,
    limiter:crate::limiter::Limiter,
    quiet:crate::limiter::QuietLoad,
    random_reason:&'static str,
    random:[Option<RandomTrial>;16],
    temporary:[Option<i64>;16],
    min_state:&'static str,
    trial:crate::frame_control::Controller,
    game_cap:Option<(u32,i64,i64)>,
    session:Option<String>,
    topology:Vec<Policy>,
    stamp:Option<[u64;9]>,
    cfg:Config,
    started:i64,
    tick:u64,
    drift:[drift::Drift;17],
    submitted:[bool;17],
    gpu_before:Option<(&'static str,i64)>,
    gpu_path:Option<&'static str>,
    retry_handoff:bool,
    gpu:Report,
    gpu_request:i64,
    cpu:[Report;16],
    failures:u32,
    last_daily:Option<i64>,
    plans:[CpuPlan;16],
    action:ControlAction,
    history:History,
}
impl Daemon {
    pub fn claim(paths:&Paths)->io::Result<Self>{
        let owner=Owner::acquire(paths)?;
        if paths.root == std::path::Path::new("/") {owner.register()?;}
        crate::controls::Controls::recover(paths)?;
        let mut threads=crate::threads::Threads::default();
        threads.release(paths)?;
        let mut engine=Engine::new(&paths.root)?;
        let pending=engine.recover()?;
        let topology=engine.topology()?;
        let controls=crate::controls::Controls::discover(paths,&topology);
        let cfg=Config::load(paths)?;
        let started=mono_ms();
        Ok(Self {owner,controls,threads,topology,limiter:Default::default(),random:[None;16],temporary:[None;16],
            quiet:Default::default(),random_reason:"inactive",
            min_state:"off",trial:Default::default(),game_cap:None,session:None,selector:Selector::default(),scene:Scene::Recovery,e:engine,
            events:Watch::new(paths.root==std::path::Path::new("/")),fas:sf_fas::Observer::default(),stamp:None,cfg,started,tick:0,drift:Default::default(),submitted:[false;17],gpu_before:None,gpu_path:None,
            retry_handoff:!pending.is_empty(),gpu:Report::default(),gpu_request:0,cpu:[Report::default();16],
            failures:0,last_daily:None,plans:[CpuPlan::default();16],
            action:ControlAction::Handoff,history:History::default()})
    }
    /// A partial read cannot unlock the previous scene or reset pending state.
    fn reload(&mut self,p:&Paths)->bool {
        let stamps=|| Config::identity(p);
        let before=stamps();
        if before[0]!=0 && self.stamp==Some(before) {self.failures=0;return true;}
        if let Ok(cfg)=Config::load(p) {
            if stamps()==before && before[0]!=0 && cfg.valid_strategy() {
                self.controls.reset_conflicts();
                self.drift.iter_mut().for_each(drift::Drift::reset);
                self.quiet.clear();
                self.cfg=cfg;self.stamp=Some(before);self.failures=0;self.last_daily=None;
                self.plans=[CpuPlan::default();16];return true;
            }
        }
        self.failures=self.failures.saturating_add(1);false
    }
    fn before_submit(&mut self,p:&Paths)->io::Result<bool> {
        if self.permitted(p){return Ok(true);}
        self.revoke(p)?;Ok(false)
    }
    fn release_all(&mut self,p:&Paths)->io::Result<()> {
        if !self.owner.alive(){return Err(io::ErrorKind::AlreadyExists.into());}
        self.controls.release(p)?;
        self.threads.yield_tasks(p)?;
        self.release()?;
        Ok(())
    }
    fn revoke(&mut self,p:&Paths)->io::Result<()> {
        self.action=ControlAction::Hold;
        self.plans.fill(CpuPlan::default());
        self.random=[None;16];
        self.scene=Scene::Recovery;
        self.events.suspend();
        if self.owner.should_stop(){self.release_all(p)?;}
        Ok(())
    }
    fn release(&mut self)->io::Result<Pending>{
        self.action=ControlAction::Handoff;
        if !self.owner.alive(){return Err(io::ErrorKind::AlreadyExists.into());}
        self.events.suspend();self.cpu=[Report::default();16];self.gpu=Report::default();self.gpu_request=0;
        self.plans=[CpuPlan::default();16];self.random=[None;16];
        self.retry_handoff=true;
        self.temporary=[None;16];self.game_cap=None;
        let left=self.e.handoff()?;
        self.retry_handoff=!left.is_empty() && !left.only_masked();Ok(left)
    }
    pub fn finish(mut self)->io::Result<Pending>{
        self.events.suspend();
        lifecycle::clean_shutdown(&self.owner,&mut self.e)?;
        Ok(self.e.pending())
    }
    fn authorized(owner:&Owner,cfg:&Config,stamp:Option<[u64;9]>,p:&Paths)->bool {
        !owner.should_stop() && cfg.valid_strategy() && stamp==Some(Config::identity(p))
    }
    fn permitted(&self,p:&Paths)->bool {
        Self::authorized(&self.owner,&self.cfg,self.stamp,p)
    }
    pub(crate) fn prepare(&mut self,p:&Paths)->Option<(&Config,&Engine,[u64;9])> {
        // reload already checked identity. Sampling cannot submit; recheck
        // after sampling, before every submission and before granting Kin.
        if !self.reload(p) || self.owner.should_stop() { return None; }
        Some((&self.cfg, &self.e, self.stamp?))
    }
    pub(crate) fn patrol_due(&self,p:&Paths)->bool {
        self.retry_handoff || self.stamp!=Some(Config::identity(p))
    }
    pub(crate) fn stopping(&self)->bool {self.owner.should_stop()}
    pub(crate) fn current_scene(&self)->Scene {self.scene}
    pub(crate) fn device(&self)->&Engine {&self.e}
    pub(crate) fn sampled(&mut self,p:&Paths,input:&Input,valid:bool)->io::Result<String>{
        if !self.owner.alive(){return Err(io::ErrorKind::AlreadyExists.into());}
        let loaded=valid && self.permitted(p);
        if valid && !loaded {self.failures=self.failures.saturating_add(1);}
        let next=if !loaded {
            self.selector.daily.clear();Scene::Recovery
        }else{self.selector.classify(&self.cfg,input)};
        let next=if next==Scene::ScreenCap && (!self.scene.applies() || !self.e.has_records() || self.retry_handoff) {
            self.selector.daily.clear();Scene::Off
        }else{next};
        self.commit_step(p,input,loaded,next)
    }
    fn commit_step(&mut self,p:&Paths,input:&Input,loaded:bool,next:Scene)->io::Result<String>{
        self.tick+=1;
        self.submitted.fill(false);
        self.e.clear_patrol_diagnostics();
        self.gpu_before=None;
        if self.session!=input.package || self.scene!=next || !loaded {
            self.drift.iter_mut().for_each(drift::Drift::reset);
        }
        let next=control::bounded_gap(self.scene,next,input,self.last_daily,
                                      self.retry_handoff,self.e.has_records());
        if !matches!(self.scene,Scene::Recovery|Scene::FocusGap) && !self.scene.applies() && next.applies(){
            self.e.defer_cpu(Duration::from_secs(3));
        }
        let game=next==Scene::Game && loaded && input.confirmed && input.screen==Some(true)
            && !input.boot && !input.camera && !input.frame.camera && input.package.as_deref()
                .is_some_and(|s|self.cfg.is_game(s) && self.cfg.mode(s)!=Mode::Full);
        let daily=next==Scene::Normal && !self.retry_handoff && loaded && !self.cfg.smart
            && !input.camera && !input.frame.camera && input.confirmed && input.screen==Some(true);
        let continuing=game && self.scene==Scene::Game && self.session==input.package && !self.retry_handoff;
        if !continuing {self.trial=Default::default();}
        if self.game_cap.is_some() && !continuing {self.release()?;}
        // 智能场景的超大核覆盖由 evaluate 每轮维护；不能在其他智能帧
        // 先释放再重建，否则每次采样都会让核心闪断。
        // Keep all active smart-scene controls, including GPU-only scenes;
        // otherwise GPU Boost would be dropped whenever CORE follows policy.
        let scene_core_kept = loaded && next == Scene::Normal && self.cfg.smart
            && self.cfg.scene_limits(input).is_some();
        if !daily && !scene_core_kept {
            self.controls.set_scene_core(0, false);
            // Re-online CPUs and restore task groups before restoring affinity.
            self.controls.release(p)?;
            self.limiter=Default::default();
        }
        // Entering or remaining in a listed game must never retain Soc-owned
        // task placement from the previous scene. Restore it on the boundary;
        // repeated handoff frames are harmless and keep the invariant explicit.
        if !daily || self.session!=input.package || self.scene!=next {self.threads.yield_tasks(p)?;}
        let gated_switch = self.cfg.cpumax_random_evidence == RandomEvidence::Required && self.session != input.package;
        self.session.clone_from(&input.package);
        if next!=Scene::Normal || self.scene!=Scene::Normal || !loaded || input.frame.camera || gated_switch {
            self.quiet.clear();
            for plan in &mut self.plans { plan.clear_dwell(); }
        }
        // A Hold or Handoff must not replay the preceding frame's decision.
        self.random_reason = match self.cfg.cpumax_random_evidence {
            RandomEvidence::TimerOnly => "off",
            RandomEvidence::Invalid => "bad_config",
            RandomEvidence::Required => "inactive",
        };
        self.min_state="off";
        self.scene=next;
        self.e.set_screen_off(input.screen!=Some(true));
        self.action=ControlAction::decide(next,loaded,self.failures,self.retry_handoff);
        // The normal coordinator cannot Apply on a game frame. A listed game
        // therefore always follows the handoff path below.
        match self.action {
            ControlAction::Hold => self.events.suspend(),
            ControlAction::Handoff => {
                self.release()?;
                if self.retry_handoff && self.scene.applies(){self.scene=Scene::Recovery;}
            }
            ControlAction::Apply => {
                if let Err(err)=self.evaluate(p,input,daily){
                    self.scene=Scene::Recovery;
                    self.release_all(p)?;
                    return Err(err);
                }
            }
        }
        self.last_daily=match self.scene {
            Scene::Normal if loaded && input.confirmed && input.screen==Some(true) => Some(input.now),
            Scene::FocusGap => self.last_daily,
            _ => None,
        };
        let game=if game && self.e.pending().is_empty() {
            input.package.as_deref()
        } else {None};
        let mut frame=self.fas.step_prepared(&p.root,&self.cfg.fas,game,input.now);
        if let Some(summary)=frame.history {
            self.history.record(&self.owner,&p.runtime,input.now,summary.as_bytes())?;
        }
        // FAS is game-only and opt-in. Observation is a separate mode and
        // never acquires a frequency request or task-placement ownership.
        // FAS is game-only and opt-in. The planner already rejects excluded,
        // cooldown, non-game, and observation-only sessions; do not require its
        // transient state to be `observe` before the trial can start.
        let active=game.filter(|_|self.cfg.enabled("FAS_ENABLED")
            && self.cfg.fields.get("FAS_OBSERVE")!=Some("1") && self.permitted(p));
        let plan=if let Some(pkg)=active {
            if self.trial.ready(pkg,input.now) {self.threads.yield_tasks(p)?;}
            if self.threads.has_pending() { None } else {
                self.trial.decide(p,&self.cfg,input,&frame.status,&self.e,&self.fas)
            }
        } else {self.trial=Default::default();None};
        if self.game_cap.is_some() && (plan!=self.game_cap || !self.permitted(p)) {self.release()?;}
        let exclusive=active.is_some_and(|pkg|self.trial.ready(pkg,input.now));
        if let Some((id,base,target))=plan {
            let expected=if self.game_cap.is_some(){target}else{base};
            if self.e.cpu(id)?.max_khz==Some(expected) && self.permitted(p) && !self.retry_handoff {
                if self.game_cap.is_none() {
                    let got=self.e.apply_cpu(id,target)?;
                    if got.status==Status::Applied && got.actual==Some(target) && self.e.owns_cpu_request(id) {
                        self.game_cap=plan;
                    } else {self.release()?;}
                }
                if self.game_cap.is_some() && self.e.cpu(id)?.max_khz==Some(target) && self.permitted(p) {
                    let tier=self.topology.iter().find(|pol|pol.id==id).ok_or(io::ErrorKind::InvalidData)?.tier;
                    let mut status=String::new();
                    for line in frame.status.lines() {
                        if let Some((key,_))=line.split_once('=') {
                            if matches!(key,"fas_effective"|"fas_exclusive"|"fas_state"|"fas_policy"|"fas_actual"|"fas_target"|"fas_base"|"fas_reason") {continue;}
                        }
                        let _=writeln!(status,"{line}");
                    }
                    let _=writeln!(status,"fas_effective=1\nfas_exclusive=1\nfas_state=trial\nfas_reason=trial\nfas_policy=policy{id}\nfas_actual={target}\nfas_base={base}\nfas_target={target}\ncpu_cap0={tier},{target},{target},{target},fas,0,{base}");
                    frame.status=status;
                } else if self.game_cap.is_some(){self.release()?;}
            } else if self.game_cap.is_some(){self.release()?;}
        }
        // Rule refresh can yield/restore affinities.  Do not run it while
        // the official game scheduler owns the scene.
        if self.scene!=Scene::Game {self.threads.refresh_rules(p)?;}
        if active.is_some() && self.game_cap.is_none() {
            frame.status=if exclusive {
                frame.status.replace("fas_state=observe\n","fas_state=baseline\n")
                    .replace("fas_exclusive=0\n","fas_exclusive=1\n")
            } else {frame.status.replace("fas_state=observe\n","fas_state=cooldown\n")};
        }
        // A listed game is a hard handoff boundary.  The vendor game
        // scheduler owns task placement there: never apply THREAD_ALLOC_GAME,
        // affinity, cpuset, or any other Soc task hint in this scene.
        if daily && self.scene==Scene::Normal && !exclusive && !self.retry_handoff
            && self.controls.offline()==0 && self.cfg.enabled("THREAD_ALLOC") && self.permitted(p) {
            if let Some(generation)=self.stamp {
                let (owner,cfg)=(&self.owner,&self.cfg);
                self.threads.step(p,cfg,input,false,generation,
                    || Self::authorized(owner,cfg,Some(generation),p))?;
            } else {self.threads.yield_tasks(p)?;}
        }else if !exclusive {self.threads.yield_tasks(p)?;}
        let text=self.status(p,input,&frame.status)?;
        self.owner.publish(&text)?;Ok(text)
    }
    fn evaluate(&mut self,p:&Paths,input:&Input,daily:bool)->io::Result<()> {
        let now=input.now;
        let scene_limit=self.cfg.scene_limits(input);
        let scene_core=scene_limit.map_or(0,|r|r.core);
        // A smart scene may contain only a GPU percentage (CORE=0); run the
        // controls layer for any non-empty scene, not only core overrides.
        let controls_run=daily || (self.cfg.smart && scene_limit.is_some());
        self.controls.set_scene_core(scene_core, !daily && self.cfg.smart);
        if controls_run {
            if !self.before_submit(p)? { return Ok(()); }
            let cfg=&self.cfg;
            let owner=&self.owner;
            let stamp=self.stamp;
            let permit=||Self::authorized(owner,cfg,stamp,p);
            // Return an old affinity before changing the task's allowed mask.
            if scene_core==2 || (scene_core==0 && cfg.enabled("BIG_OFFLINE"))
                || self.controls.cpuset_change(p,cfg,&self.topology) {
                self.threads.yield_tasks(p)?;
            }
            if self.threads.has_pending() {
                // 系统正在切换任务组，先恢复原有核心和分组，不发起新的放置事务。
                self.controls.release(p)?;
            } else {
                self.controls.step(p,cfg,&self.topology,permit)?;
            }
        }
        let mut policies=self.e.topology()?;
        // A fully offline policy may vanish. Do not reclassify the remaining
        // cluster as the new prime domain or write a cap against a missing node.
        if self.controls.offline()!=0 {
            for pol in &mut policies {
                if let Some(old)=self.topology.iter().find(|x|x.id==pol.id && x.hw_max==pol.hw_max){pol.tier=old.tier;}
            }
        }
        let limiter_enabled=daily && self.cfg.enabled("LIMITER") && self.cfg.fields.on("LIMITER_APPS",true);
        if limiter_enabled {
            self.limiter.sample(p,&self.cfg,input,&policies);
        }else{self.limiter=Default::default();}
        let mut goals=[0u32;16];
        // Topology changes cannot transfer a dwell to an absent policy.
        let mut seen = 0u16;
        debug_assert_eq!(self.scene,Scene::Normal);
        let eligible=!input.frame.camera && !input.frame.screen_off;
        // The reason is a receipt, not a second sample at status publication.
        // Never read /proc/stat for this feature on the legacy or disabled path.
        let evidence_ok = match self.cfg.cpumax_random_evidence {
            RandomEvidence::TimerOnly => true,
            RandomEvidence::Invalid => false,
            RandomEvidence::Required => {
                let sample = if self.cfg.cpumax_random_drop_pct == 0 { Err("disabled") }
                    else if !eligible || !input.overlay_valid || input.source=="underlay" { Err("inactive") }
                    else if limiter_enabled { Err("limiter") }
                    else { quiet_sample(&input.sample, self.cfg.smart, crate::service::elapsed_ms()) };
                let check = match sample {
                    Err(reason) => { self.quiet.clear(); Err(reason) }
                    Ok(()) => {
                        let mask = policies.iter().fold(0, |mask, pol| mask | pol.members);
                        self.quiet.check(p, now, mask)
                    }
                };
                self.random_reason = check.err().unwrap_or("ok");
                check.is_ok()
            }
        };
        self.events.stats.checks+=1;
        for policy in policies {
            let i=policy.id as usize;
            if self.controls.offline() & policy.members!=0 {continue;}
            let min_requested=if !daily {scene_core==3} else {match scene_core {3=>true,1|2=>false,_=>self.cfg.enabled("BIG_MIN") && !self.cfg.enabled("BIG_OFFLINE")}};
            let requested=min_requested && self.controls.min
                && policy.members & self.controls.peak_mask()!=0 && policy.tier==0;
            // The limiter needs Min, Cur and Max from the same policy snapshot.
            // AI and BIG_MIN alone only need Min. The writer rechecks the floor.
            let live=if limiter_enabled && !requested {Some(self.e.cpu(policy.id)?)}else{None};
            let min=match live {
                Some(cpu)=>cpu.min_khz,
                None if requested || input.frame.ai[..2]!=[0,0]=>self.e.cpu_min(policy.id),
                None=>None,
            }.unwrap_or(0);
            let base=input.frame.cpu(&self.cfg,&policy,min);
            let park=requested && min>0 && min==policy.hw_min;
            if requested && !park {self.min_state="floor";}
            let trial=if park {Some(policy.hw_min)}else{
                live.and_then(|cpu|self.limiter.target(&policy,base,min,cpu.cur_khz.unwrap_or(0),cpu.max_khz.unwrap_or(0)))
            };
            let target=trial.unwrap_or(base);
            // 场景上限只下压当前有效目标，不覆盖应用倍率、热控、FAS 或硬件下限。
            let target=if target>0 {scene_limit.map_or(target,|r|r.ceiling(policy.tier,policy.hw_max,target)).max(policy.hw_min)} else {target};
            seen |= 1 << i;
            // Keep the trial identity separately: the last receipt is cleared
            // when an offline policy disappears, even if its lease is still live.
            if let Some(old)=self.temporary[i].filter(|&old|trial!=Some(old)) {
                if !self.before_submit(p)? {return Ok(());}
                if !self.e.withdraw_cpu(policy.id,old,base)? {
                    self.cpu[i]=Report::idle(old,"pending");
                    self.plans[i]=CpuPlan::default();continue;
                }
                self.temporary[i]=None;
                self.plans[i]=CpuPlan::default();
            }
            let strict_now=self.cfg.cpumax_random_evidence == RandomEvidence::Required;
            let extra_ok=eligible && !limiter_enabled && !requested && self.temporary[i].is_none();
            let common_ok=extra_ok && evidence_ok;
            let policy_peak=self.quiet.peak(policy.members);
            let policy_ok=if strict_now {
                common_ok && policy_peak.is_some_and(|v| v < crate::limiter::LOW_PCT)
            } else { common_ok };
            if !policy_ok {self.plans[i].clear_dwell();}
            // Return only our own previously confirmed random drop. After a
            // policy becomes busy, evidence is lost, the goal changes or the
            // strict mode is disabled, retract to the old baseline (or a
            // tighter new goal), never above it and never to hardware peak.
            if let Some(old)=self.random[i] {
                let same=old.base==target && old.members==policy.members;
                if !(strict_now && policy_ok && same) {
                    let goal=if target<=0 || old.base<=target {
                        old.base
                    } else if target>old.trial { target } else { 0 };
                    if goal==0 || goal<=old.trial {
                        // The new normal target already covers the old trial;
                        // let ordinary patrol lower or match without raising.
                        self.random[i]=None;
                        self.plans[i].clear_dwell();
                    } else {
                        if !self.before_submit(p)? {return Ok(());}
                        if self.e.withdraw_cpu(policy.id,old.trial,goal)? {
                            self.random[i]=None;
                            self.plans[i]=CpuPlan::default();
                            self.cpu[i]=Report::idle(target,if goal==target {"matched"} else {"lower"});
                            continue;
                        } else {
                            self.cpu[i]=Report::idle(old.trial,"pending");
                            self.plans[i].clear_dwell();
                            continue;
                        }
                    }
                }
            }
            if target<=0 {
                self.plans[i]=CpuPlan::default();
                self.cpu[i]=Report::idle(target,"floor");
                continue;
            }
            for (id,goal) in goals.iter_mut().enumerate() {
                if policy.members & (1<<id)!=0 { *goal=target as u32; }
            }
            // A local trial owns its whole step. When merely monitoring,
            // keep ordinary half steps but never arm a second (random) drop.
            let gate=Gate{half_step:eligible && trial.is_none(), random:policy_ok};
            let proposal=self.plans[i].propose(&self.cfg,&policy,target,now,gate,
                                                || self.e.holding_cpu(policy.id,target));
            self.cpu[i]=match proposal {
                Proposal::Waiting => Report::idle(target,"matched"),
                Proposal::Backoff => Report::idle(target,"pending"),
                Proposal::Patrol { half_step, extra } => {
                    if !self.before_submit(p)? { return Ok(()); }
                    let r=if park {self.e.park_peak(policy.id)?}
                        else {self.e.patrol_cpu(policy.id,target,half_step,extra)?};
                    self.submitted[i]=r.submitted;
                    if trial.is_some() && r.submitted {self.temporary[i]=trial;}
                    if strict_now {
                        if let Some(x)=extra {
                            if r.submitted && r.actual==Some(x) && self.e.owns_cpu_request(policy.id) {
                                self.random[i]=Some(RandomTrial{base:target,trial:x,members:policy.members});
                            }
                        }
                    }
                    if park {self.min_state=if r.actual==Some(target){"active"}else{Report::gpu(target,r).result};}
                    self.events.stats.cpu+=u64::from(r.submitted);
                    self.plans[i].record(&self.cfg,&policy,now,gate,r,
                                         || self.e.owns_cpu_request(policy.id));
                    Report::cpu(target,r)
                }
            };
        }
        for i in 0..self.plans.len() {
            if seen & (1<<i)==0 {
                self.plans[i]=CpuPlan::default();
                self.cpu[i]=Report::default();
            }
        }
        self.events.arm(now,goals);
        self.gpu=Report::default();self.gpu_request=0;
        let mut revoked=false;
        let result=self.e.plan_gpu(|g| {
            self.gpu_before=g.max_hz.map(|hz|(g.path,hz));
            match input.frame.gpu(&self.cfg,g,scene_limit.map_or(0,|r|i32::from(r.pct[4]))) {
                GpuPlan::Invalid=>self.gpu.result="invalid",
                GpuPlan::Reject{requested}=>{self.gpu_request=requested;self.gpu.result="rejected";}
                GpuPlan::Cap{requested,target}=>{
                    self.gpu_request=requested;
                    revoked = !Self::authorized(&self.owner,&self.cfg,self.stamp,p);
                    if !revoked {self.gpu.goal=target;return Some(target);}
                }
            }
            None
        })?;
        if revoked {return self.revoke(p);}
        if let Some(r)=result {
            self.submitted[16]=r.submitted;
            self.gpu=Report::gpu(self.gpu.goal,r);
            self.events.stats.gpu+=u64::from(r.submitted);
        }
        Ok(())
    }

    /// Separate provenance, observed policy and permission. A valid snapshot
    /// can still be read-only (e.g. a lower external Max, heat or handback).
    fn kin_status(&self,out:&mut String,paths:&Paths,input:&Input,readback:KinReadback<'_>) {
        let KinReadback{policies,rows,gpu,blocked}=readback;
        let c=&self.cfg;
        let s=&input.sample;
        let f=&input.frame;
        let stamp=self.stamp.and_then(|id| c.kin_loaded(id).map(|v|(v,c.overlay_stamp(id))));
        if let Some((loaded,overlay))=&stamp {
            let _=writeln!(out,"kin_loaded={loaded}\nkin_overlay={overlay:x}");
        }
        let selected=c.fields.contains("KIN_PROFILE_active") && c.fields.get("KIN_PROFILE_active")!=Some("off");
        let profile=f.profile_ok && !c.profile_id.is_empty()
            && crate::overrides::profile_hardware_ok(c,policies,gpu);
        let name=if profile {c.profile_id.as_str()} else {"off"};
        let _=writeln!(out,"kin_app_profile={}\nkin_profile={name}",u8::from(c.app_profile));

        let peak=policies.iter().map(|p|p.hw_max).max().unwrap_or(0);
        let vote=s.vendor.as_ref().and_then(|v|v.iter().copied().filter(|&n|n>0).min());
        let hr=vote.filter(|_|peak>0).map_or(-1,|v|(v*100/peak).min(100) as i32);
        // R3 disables legacy overrides. Unknown headroom (-1) is not a vote.
        let soft=(0..70).contains(&hr);
        let hard=(0..45).contains(&hr);
        let _=writeln!(out,"hr={hr}\nhrv={}\nhrs={}\nhrh={}",u8::from(hr>=0),u8::from(soft),u8::from(hard));
        let mut axes=false;
        let mut curves=false;
        if let [l,b]=rows {
            let (lp,bp)=(l.policy,b.policy);
            if lp.tier==3 && bp.tier==0 && lp.id<bp.id && lp.hw_max<bp.hw_max && lp.members & bp.members==0 {
                let little=l.axis(out,paths,0,s.vendor.as_ref());
                let big=b.axis(out,paths,1,s.vendor.as_ref());
                axes=little && big;
                let domains=[lp,bp].map(|p|(p.id,p.hw_min,p.hw_max));
                if c.smart && s.domains==Some(domains) && s.tuning.is_some_and(|t|t.bounds) {
                    if let Some(rows)=sf_sensors::kin_curves(domains.map(|(_,lo,hi)|(lo,hi)),s.alpha) {
                        for (i,[little,big,gpu]) in rows.iter().enumerate() {
                            let _=writeln!(out,"kin_curve{i}={little},{big},{gpu}");
                        }
                        curves=true;
                    }
                }
            }
        }
        let loaded=stamp.is_some() && self.failures==0 && input.overlay_valid && self.permitted(paths);
        let now=crate::service::elapsed_ms();
        let age=s.measured_ms.filter(|&at|at>0 && at<=now).map_or(-1,|at|now-at);
        let fresh=loaded && (0..=15_000).contains(&age) && self.scene==Scene::Normal
            && input.confirmed && input.screen==Some(true) && s.tuning.is_some()
            && s.temperature_milli>=1000 && (0..=100).contains(&s.capacity) && s.stat_power!="unknown";
        let external=blocked || !loaded || self.scene!=Scene::Normal || f.camera || f.mode!=Mode::Global
            || f.ai!=[0;3] || s.vendor.is_none() || (selected && !profile) || s.relief_mask!=0;
        let alpha=if c.smart && s.measured_ms.is_some() {s.alpha} else {-1};
        let _=writeln!(out,"alpha={alpha}\ntelemetry_ms={age}\nkin_fresh={}\nkin_external={}",
            u8::from(fresh),u8::from(external));
        let safe=fresh && axes && !external && !soft && !hard && s.battery_cut==0 && s.thermal_steps==0
            && s.temperature_milli<54_000 && s.capacity>20 && s.tuning.is_some_and(|t|!t.hot && !t.low_battery);
        let smart=curves && (0..=3).contains(&s.fsm) && s.wait==0 && s.cpu_busy>=0 && s.smart_temp>=0
            && c.fields.get("FSM_BOUNDS")==Some("1") && c.fields.get("FSM_LEARN")==Some("1")
            && s.tuning.is_some_and(|t|t.bounds && t.learn);
        if safe && c.fields.contains("STRATEGY") && (!c.smart || smart) {
            out.push_str("kin_tune_axes=1\n");
            if c.smart && c.learning_fields() {out.push_str("smart_tuning_protocol=2\n");}
        }
    }

    fn status(&mut self,paths:&Paths,input:&Input,fas:&str)->io::Result<String>{
        let mut out=String::with_capacity(4096);
        let observed=mono_ms();
        let _=writeln!(out,"snapshot_seq={}\nsnapshot_ms={observed}",self.tick);
        let pending=self.e.pending();
        let receipt=self.e.handoff_report();
        let holding=self.scene==Scene::FocusGap;
        let thread_handoff_pending=self.threads.has_pending();
        let restoring=self.retry_handoff || thread_handoff_pending || (!holding && !self.scene.applies() && self.game_cap.is_none() && !pending.is_empty());
        let pkg=input.package.as_deref().filter(|v|input.screen==Some(true) && crate::config::valid_package(v)).unwrap_or("-");
        let game=self.scene==Scene::Game;
        let listed=self.cfg.is_game(pkg);
        let game_pkg=if game && input.confirmed && listed {pkg}else{"-"};
        let game_off=game && input.screen!=Some(true);
        let _=writeln!(out,"sf_options=1\nsoff_game={}\ngame_pkg={game_pkg}\nsoff_keep={}",
            u8::from(game_off),u8::from(self.scene==Scene::ScreenCap));
        let src=if input.source.len()<32 && input.source.bytes().all(|b|b.is_ascii_alphabetic() || b==b'_') {&input.source}else{"sys"};
        let category=input.frame.category.and_then(|i|crate::config::GROUPS.get(i)).copied().unwrap_or("-");
        let active=self.scene.applies() && !restoring && self.failures==0;
        let game_cap=u8::from(self.game_cap.is_some());
        let _=writeln!(out,"cap_only=1\ncpu_downonly=1\nstrat={}\nfg={pkg}\nfgsrc={src}\ncat={category}\ngame_cap={game_cap}\nhandoff_pending={}\nthread_handoff_pending={}\nwalt_cap_pending={}\ncpu_control={}\ncap_pending={}\nboot_full={}\ninterval={}",u8::from(self.cfg.smart),u8::from(restoring),u8::from(thread_handoff_pending),u8::from(pending.walt),if restoring || holding {"pending"}else{"downonly"},pending.settling,self.cfg.boot,self.cfg.interval);
        let _=writeln!(out,"handoff_submitted={}\nhandoff_matched={}\nhandoff_external_overridden={}\nhandoff_released={}\nhandoff_stale_boot={}\nhandoff_unresolved={}",
            receipt.submitted,receipt.matched,receipt.external_overridden,
            receipt.released,receipt.stale_boot,receipt.unresolved);
        metrics(&mut out,&input.sample);
        let fgtype=if listed {0} else {match category {
            "video"=>2,"social"=>4,"reading"|"news"=>5,"audio"=>1,_=>-1,
        }};
        let cat=input.frame.category.and_then(|i|self.cfg.cat.get(i)).copied().unwrap_or_default();
        let base=if self.cfg.smart {"fsm"} else {"global"};
        let (cpu_app,gpu_app)=match input.frame.mode {
            Mode::Target{uniform,big,little,gpu}=>(uniform>0 || big>0 || little>0,gpu>0), _=>(false,false),
        };
        let source=|app:bool,cat:bool| if !active {self.scene.reason()} else if app {"app"}
            else if cat {"category"} else {base};
        let cpu_src=source(cpu_app || input.frame.ai[..2]!=[0,0],input.frame.category.is_some());
        let gpu_src=source(gpu_app || input.frame.ai[2]>0,cat.1>0);
        let fsm=if self.cfg.smart && (input.sample.measured_ms.is_some() || input.sample.fsm==5) {input.sample.fsm} else {-1};
        let _=writeln!(out,"fgtype={fgtype}\nsrc={cpu_src}\ngsrc={gpu_src}\ncatcpu={}\ncatgpu={}\nsmart={fsm}\nfsm={fsm}\nkin_protocol=3\nprofile={}\nconfig_failures={}",
            cat.0[0],cat.1,if self.cfg.profile_id.is_empty(){"-"}else{&self.cfg.profile_id},self.failures);
        let _=writeln!(out,"ver={VERSION}\nstate={}\nreason={}\npid={}\ntick={}\nscreen={}\nmin_control=system\ncap_events={}\ncap_event_count={}\ncap_event_lost={}\ncap_event_errno={}\ncap_event_wakes={}\ncap_cpu_writes={}\ncap_gpu_writes={}\ncap_event_checks={}\nwalt_cap_active=0\ncminw=0\n",self.scene.state(),self.scene.reason(),std::process::id(),self.tick,match input.screen {Some(true)=>"on",Some(false)=>"off",None=>"unknown"},self.events.backend(),self.events.stats.count+self.events.stream_seen(),self.events.stats.lost+self.events.stream_lost(),self.events.stats.errno,self.events.stats.wakes,self.events.stats.cpu,self.events.stats.gpu,self.events.stats.checks);
        let (scene_cat,scene_stage,scene_core)=match self.cfg.scene_limits(input) {
            Some(r) if self.cfg.smart => ("-",r.label(true),i32::from(r.core)),
            Some(r) => (r.label(false),"-",i32::from(r.core)),
            None => ("-","-",-1),
        };
        let _=writeln!(out,"r4_scene=1\nscene_category={scene_cat}\nscene_stage={scene_stage}\nscene_core={scene_core}");
        self.controls.status(&mut out,self.min_state);
        self.limiter.status(&mut out);
        let ev=if self.action != ControlAction::Apply && self.cfg.cpumax_random_evidence == RandomEvidence::Required {
            "inactive"
        } else { self.random_reason };
        self.threads.status(&mut out);
        let (policies,states)=self.e.patrol_snapshot()?;
        let all_busy=self.cfg.cpumax_random_evidence==RandomEvidence::Required
            && self.action==ControlAction::Apply && ev=="ok" && !policies.is_empty()
            && policies.iter().all(|p|self.quiet.peak(p.members)
                .is_some_and(|v|v>=crate::limiter::LOW_PCT));
        let (ev_num,ev_why)=if all_busy {(0,"cpu_busy")} else {(u8::from(ev=="ok"),ev)};
        let _=writeln!(out,"rnd_ev={ev_num}\nrnd_why={ev_why}");
        let mut rows=Vec::with_capacity(policies.len());
        for id in 0..16 {
            if !policies.iter().any(|p| p.id as usize==id) {
                self.drift[id].reset();self.e.take_patrol_max(id);
            }
        }
        for (p,state) in policies.iter().zip(states) {
            let id=p.id as usize;
            let active=active && self.controls.offline() & p.members==0;
            let goal=if active{self.cpu[id].goal}else{0};
            let max=state.max_khz.unwrap_or(0);
            let result=match (active,self.cpu[id].result) {
                (false,_)=>"inactive",(true,"matched") if max!=goal=>"unconfirmed",
                (true,"lower") if max<=0 || max>=goal=>"unconfirmed",(_,result)=>result,
            };
            let gate=self.e.cpu_gate(id as u32);
            // Always export a diagnostic reason. A missing gate means this policy
            // was not reached by the device write path in this frame, not success.
            let gate=if gate=="-" {
                match result { "pending"=>"not_attempted", "matched"=>"matched", "inactive"=>"inactive", _=>"unreported" }
            } else { gate };
            let _=writeln!(out,"cpu_gate_{id}={gate}");
            let _=writeln!(out,"cpu_goal_{id}={goal}\ncpu_result_{id}={result}\ncpu_min_khz_{id}={}\ncpu_max_khz_{id}={max}\ncpu_cur_khz_{id}={}\ncpucur_{id}={max}",state.min_khz.unwrap_or(0),state.cur_khz.unwrap_or(0));
            if self.cfg.cpumax_random_evidence == RandomEvidence::Required {
                let why=if !active {"inactive"}
                    else if result=="pending"||result=="unconfirmed" {"readback_pending"}
                    else if let Some(old)=self.random[id] {
                        if max==old.trial {"trial"} else if max<old.trial {"external_lower"} else {"readback_pending"}
                    } else if result=="lower" {"external_lower"}
                    else if self.quiet.peak(p.members).is_some_and(|v| v >= crate::limiter::LOW_PCT) {"cpu_busy"}
                    else {self.random_reason};
                let _=writeln!(out,"rnd_policy_{id}={why}");
            }
            let before=self.e.take_patrol_max(id);
            self.drift[id].observe((goal,p.members),before,max,self.e.owns_cpu_request(p.id),self.submitted[id],observed);
            self.drift[id].append(&mut out,format_args!("cpu_{id}"));
            rows.push(Readback{policy:p,state,goal,result});
        }
        let gpu=self.e.gpu().ok().flatten();
        let measured=gpu.as_ref().and_then(|x|x.max_hz).unwrap_or(0);
        let goal=if active {self.gpu.goal} else {0};
        let request=if active {self.gpu_request} else {0};
        let mut result=if !active {"inactive"} else {self.gpu.result};
        let backend=match gpu.as_ref().map(|g|g.axis) {
            Some(GpuAxis::Hz|GpuAxis::Mhz)=>1, Some(GpuAxis::PwrLevel)=>2,
            Some(GpuAxis::Ged)=>3, _=>0,
        };
        if result=="matched" && (goal<=0 || measured!=goal || backend==0 || !gpu.as_ref().is_some_and(|g|
            g.frequencies.contains(&goal) && g.min_hz.is_none_or(|floor|floor<=g.hw_min || floor<goal))) {
            result="unconfirmed";
        }
        let path=gpu.as_ref().map(|g|g.path);
        if self.gpu_path!=path {self.drift[16].reset();self.gpu_path=path;}
        let before=self.gpu_before.filter(|(p,_)|Some(*p)==path).map(|(_,v)|v);
        self.drift[16].observe((goal,backend),before,measured,self.e.owns_gpu_request(),self.submitted[16] && before.is_some(),observed);
        self.drift[16].append(&mut out,"gpu");
        let waiting=u8::from(result=="pending");
        let _=writeln!(out,"gpu_goal={goal}\ngpu_result={result}\ngpu_request={request}\ngpu_cap={request},{goal},{measured},{backend},{waiting}");
        let journal_ok=!restoring && !pending.walt && !pending.msm && !pending.mtk && !pending.fault
            && pending.masked==0 && pending.settling==0;
        let gpu_clamp=result=="lower" || (measured>0 && measured<goal);
        let blocked=self.controls.has_effects() || self.temporary.iter().any(Option::is_some) || !journal_ok || gpu_clamp || gpu.is_none() || matches!(result,"pending"|"unconfirmed"|"invalid");
        self.kin_status(&mut out,paths,input,KinReadback{
            policies:&policies,rows:&rows,gpu:gpu.as_ref(),blocked,
        });
        out.push_str(fas);
        // Legacy including Kin and FAS goes first. Drop the entire optional
        // extension, never a partial receipt, if the protocol budget is tight.
        let legacy_len=out.len();
        let _=writeln!(out,"control_action={}\nhistory_dropped={}",self.action.label(),self.history.dropped);
        for row in &rows {
            let id=row.policy.id;
            self.cpu[id as usize].append(&mut out,Some(id),self.action,
                                         row.state.max_khz.unwrap_or(0),row.result);
        }
        self.gpu.append(&mut out,None,self.action,measured,result);
        if out.len()>8191 { out.truncate(legacy_len); }
        Ok(out)
    }
    pub fn idle_once(&mut self,p:&Paths,delay:i32)->io::Result<()>{
        if self.owner.should_stop(){self.release_all(p)?;return Ok(());}
        let now=mono_ms();self.owner.heartbeat(now)?;
        let _=self.events.wait(delay.clamp(0,1600))?;
        // Pause/disable/signal require release; a lost lock must never restore.
        if !self.owner.alive(){return Err(io::ErrorKind::AlreadyExists.into());}
        if self.owner.should_stop(){self.release_all(p)?;}
        Ok(())
    }
    pub fn uptime_ms(&self)->i64 {mono_ms().saturating_sub(self.started)}
}

#[cfg(test)]
mod tests {
    use super::*;
    use sf_sensors::Sample;

    #[test]
    fn game_selector_keeps_handoff_through_switch_and_grace() {
        let mut c=Config::parse(crate::config::Fields::parse("INTERVAL=2\nGAME_GRACE_SEC=3\n"));
        c.games=vec![Box::<str>::from("game.a"),Box::<str>::from("game.b")].into_boxed_slice();
        let mut s=Selector::default();
        let mut i=Input {screen:Some(true), confirmed:true, source:"window".into(),
            package:Some("game.a".into()), ..Input::default()};
        assert_eq!(s.classify(&c,&i),Scene::Game);
        i.now=100; i.package=Some("game.b".into());
        assert_eq!(s.classify(&c,&i),Scene::Game);
        i.now=200; i.package=Some("com.example.app".into()); i.source="top".into();
        assert_eq!(s.classify(&c,&i),Scene::Game);
        i.now=3199;
        assert_eq!(s.classify(&c,&i),Scene::Game);
        i.now=3200;
        assert_eq!(s.classify(&c,&i),Scene::Normal);
        i.now=3300; i.package=Some("game.a".into());
        assert_eq!(s.classify(&c,&i),Scene::Game);
    }

    #[test]
    fn random_evidence_refuses_unknown_stale_and_busy_inputs() {
        let s = Sample {
            stat_power: "on", power_mw: 1400, temperature_milli: 43000, measured_ms: Some(5000),
            psi_pct: 10, avg10x100: 1000, fsm: 1, cpu_busy: 12, peak: 29, ..Sample::default()
        };
        for smart in [false, true] {
            let check = |v| quiet_sample(&v, smart, 20_000);
            assert_eq!(check(s), Ok(()));
            for stamp in [None, Some(0), Some(-1), Some(4999), Some(20_001)] {
                assert_eq!(check(Sample { measured_ms: stamp, ..s }), Err("stale"));
            }
            assert_eq!(check(Sample { charging:true, ..s }), Err("charging"));
            assert_eq!(check(Sample { stat_power:"sensor", power_mw:-1, ..s }), Err("power_unknown"));
            assert_eq!(check(Sample { stat_power:"plugged", ..s }), Err("power_unknown"));
            assert_eq!(check(Sample { power_mw:0, ..s }), Err("power_unknown"));
            assert_eq!(check(Sample { temperature_milli:0, ..s }), Err("temp_unknown"));
            assert_eq!(check(Sample { psi_pct:-1, ..s }), Err("psi_unknown"));
            assert_eq!(check(Sample { avg10x100:1001, ..s }), Err("psi_high"));
        }
        let check = |v| quiet_sample(&v, true, 20_000);
        assert_eq!(check(Sample { fsm: 2, ..s }), Err("busy_stage"));
        assert_eq!(check(Sample { wait: 1, ..s }), Err("waiting"));
        assert_eq!(check(Sample { cpu_busy: -1, ..s }), Err("load_unknown"));
        // Per-policy busy is checked against the fresh /proc/stat differential;
        // this common validator only rejects missing/invalid smart load fields.
        assert_eq!(check(Sample { peak: 30, ..s }), Ok(()));
        assert_eq!(check(Sample { relief_mask: 1, ..s }), Err("relief"));
        assert_eq!(quiet_sample(&Sample{ measured_ms: Some(0), ..s }, true, 0), Err("stale"));
    }
}
