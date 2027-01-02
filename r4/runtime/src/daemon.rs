// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0
//! A single coordinator owns all frequency requests. An observer is only a
//! hint to obtain a new, complete input, never permission to write hardware.
use crate::{
    config::{Config, Mode, RandomEvidence},
    lifecycle::Owner,
    mono_ms,
    policy::Frame,
    Paths,
};
use sf_device::{Engine, Pending, Policy, Status};
use sf_events::Events;
use std::{fmt::Write, io};

mod control;
mod decision;
mod execute;
use decision::Previous;
pub use decision::Selector;
mod drift;
mod efficiency;
mod daily;
pub(crate) mod energy_map;
mod economy;
mod pairing;
mod study;
mod contact;
mod edge;
pub(crate) mod pace;
mod usage;
pub(crate) mod power_log;
mod shadow;
mod audit;
mod game;
mod history;
mod kin;
mod receipt;
mod plan;
#[cfg(test)]
mod replay;
mod report;
mod standby;
use control::ControlAction;
use history::History;
use plan::CpuPlan;
use report::Report;

#[derive(Clone,Copy)]
struct RandomTrial { base:i64, trial:i64, members:u32 }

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
    let _=writeln!(out,"smart_cpu_weighted={}\nsmart_cpu_peak={}",s.cpu_weighted,s.peak);
    if let Some(t)=s.tuning {
        let _=writeln!(out,"fsm_bounds={}\nfsm_learn={}\nlearn_gen={}\nlearn_origin={}\nlearn_sessions={}\nlearn_observations={}\nlearn_note={}\nacnf={}\nconf_model={}",
            u8::from(t.bounds),u8::from(t.learn),t.generation,t.origin,t.sessions,t.observations,t.note,t.confidence,t.confidence);
        let _=writeln!(out,"battery_bias={}\nlearn_progress={}\nlearn_rate={}\nlearning_weight={}\nkin_hot={}\nkin_lowbat={}",
            t.bias,t.progress,t.rate,t.weight,u8::from(t.hot),u8::from(t.low_battery));
    }
}

#[derive(Debug,Clone,Copy,PartialEq,Eq)]
pub enum Scene { Normal, ScreenCap, Game, Full, Charging, Boot, Camera, Off, Unknown, FocusGap, Recovery }
impl Scene {
    fn applies(self)->bool {matches!(self,Self::Normal|Self::ScreenCap)}
    fn state(self)->&'static str {
        match self {Self::Normal|Self::ScreenCap=>"normal",Self::Recovery=>"recovery",
            Self::FocusGap|Self::Unknown=>"unknown",Self::Game=>"game",_=>"full"}
    }
    fn reason(self)->&'static str {
        match self {Self::Normal|Self::ScreenCap=>"-",Self::Game=>"game",Self::Full=>"app_full",Self::Charging=>"charging",Self::Boot=>"boot",Self::Camera=>"camera",Self::Off=>"screen",Self::Unknown=>"unknown",Self::FocusGap=>"focus_wait",Self::Recovery=>"config"}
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
    armed:[u32;16],
}
impl Watch {
    fn new(enabled:bool)->Self {
        Self{stream:Events::start(0),stats:Stats::default(),active:false,perf_only:false,retry:0,enabled,armed:[0;16]}
    }
    fn suspend(&mut self) {
        self.armed=[0;16];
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
        self.active=true; self.armed=goals;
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
    fn wait(&mut self,delay:i32,touch:Option<i32>,edge:i32)->io::Result<u32>{
        let mut f=[libc::pollfd{fd:self.stream.fd(),events:libc::POLLIN,revents:0},
            libc::pollfd{fd:touch.unwrap_or(-1),events:libc::POLLIN,revents:0},
            libc::pollfd{fd:edge,events:libc::POLLIN,revents:0}];
        // SAFETY: three initialized descriptors borrowed only during poll.
        let n=unsafe{libc::poll(f.as_mut_ptr(),3,delay)};
        let f=&f[0];
        if n<0 {let e=io::Error::last_os_error();if e.kind()==io::ErrorKind::Interrupted{return Ok(0);}return Err(e);}
        if n==0 {return Ok(0);}
        if f.revents==0{return Ok(0);}
        self.stats.wakes+=1;
        let was=self.stream.backend();let lost=self.stream.lost();
        let bits=self.stream.drain();
        if self.stream.fd()<0 || self.stream.lost()>lost || f.revents&(libc::POLLERR|libc::POLLNVAL|libc::POLLHUP)!=0 {self.fail(mono_ms(),was);return Ok(0);}
        Ok(bits)
    }
}

#[derive(Clone, Copy)]
struct Temporary { applied:i64, baseline:i64, members:u32, park:bool }

pub struct Daemon {
    owner:Owner,
    selector:Selector,
    scene:Scene,
    verified_dark:bool,
    e:Engine,
    events:Watch,
    eff:efficiency::Efficiency,
    fas:sf_fas::Observer,
    controls:crate::controls::Controls,
    threads:crate::threads::Threads,
    limiter:crate::limiter::Limiter,
    contact:contact::Contact,
    fence:Option<sf_foreground::FocusFence>,
    trial_boot:i64,
    edge:edge::Edge,
    quiet:crate::limiter::QuietLoad,
    random_reason:&'static str,
    random:[Option<RandomTrial>;16],
    temporary:[Option<Temporary>;16],
    min_state:&'static str,
    trial:crate::frame_control::Controller,
    game_cap:Option<crate::frame_control::Request>,
    game_pending:bool,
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
    standby:standby::Standby,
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
        Ok(Self {owner,controls,threads,topology,edge:Default::default(),contact:Default::default(),fence:None,trial_boot:0,limiter:Default::default(),random:[None;16],temporary:[None;16],
            quiet:Default::default(),random_reason:"inactive",
            min_state:"off",trial:Default::default(),game_cap:None,game_pending:false,session:None,selector:Selector::default(),scene:Scene::Recovery,verified_dark:false,e:engine,
            eff:Default::default(),events:Watch::new(paths.root==std::path::Path::new("/")),fas:sf_fas::Observer::default(),stamp:None,cfg,started,tick:0,drift:Default::default(),submitted:[false;17],gpu_before:None,gpu_path:None,
            retry_handoff:!pending.is_empty(),gpu:Report::default(),gpu_request:0,cpu:[Report::default();16],
            failures:0,last_daily:None,plans:[CpuPlan::default();16],
            action:ControlAction::Handoff,history:History::default(),standby:Default::default()})
    }
    /// A partial read cannot unlock the previous scene or reset pending state.
    fn reload(&mut self,p:&Paths)->bool {
        let stamps=|| Config::identity(p);
        let before=stamps();
        if before[0]!=0 && self.stamp==Some(before) {self.failures=0;return true;}
        if let Ok(cfg)=Config::load(p) {
            if stamps()==before && before[0]!=0 && cfg.valid_strategy() {
                self.e.cancel_dark_repeat();
                self.controls.reset_conflicts();
                self.drift.iter_mut().for_each(drift::Drift::reset);
                self.quiet.clear();self.contact.reset();self.limiter.lost(mono_ms(),"guard");
                self.eff.invalidate();
                self.e.reset_cpu_observations();
                let audit=cfg.fields.get("ECO_AUDIT")==Some("1");
                if self.eff.audit.is_some() || audit || self.stamp.is_none() {
                    let _=std::fs::remove_file(p.runtime.join("eco.frame"));
                }
                self.eff.audit=audit.then(Box::default);
                self.cfg=cfg;self.stamp=Some(before);self.failures=0;self.last_daily=None;
                self.plans=[CpuPlan::default();16];return true;
            }
        }
        self.failures=self.failures.saturating_add(1);false
    }
    pub(crate) fn prepare(&mut self,p:&Paths)->Option<(&Config,&Engine,[u64;9])> {
        // reload already checked identity. Sampling cannot submit; recheck
        // after sampling, before every submission and before granting Kin.
        if !self.reload(p) || self.owner.should_stop() { return None; }
        Some((&self.cfg, &self.e, self.stamp?))
    }
    pub(super) fn dark_retry_scope(&self,p:&Paths)->bool {
        self.verified_dark && self.scene==Scene::Off && self.action==ControlAction::Handoff
            && self.failures==0 && !self.sleeping() && !self.game_pending && self.game_cap.is_none()
            && !self.active_trial() && self.random.iter().all(Option::is_none)
            && !self.controls.has_effects() && !self.threads.has_pending()
            && !self.cfg.enabled("THREAD_ALLOC") && !self.cfg.enabled("THREAD_ALLOC_GAME")
            && self.permitted(p)
    }
    pub(crate) fn repeat_checkpoint(&mut self,p:&Paths,plugged:Option<bool>,observer:&sf_foreground::Observer)->bool {
        if !self.retry_handoff || !self.e.restore_cost().2 {return false;}
        if plugged!=Some(false) || !self.dark_retry_scope(p) || !observer.idle_dark_hint(&p.root) {
            self.e.cancel_dark_repeat();return false;
        }
        // Expiry intentionally preserves only the backoff step; a normal
        // handoff can never be delayed by an expired/invalid marker.
        if !self.e.dark_repeat_unchanged(){return false;}
        self.eff.dark_checks=self.eff.dark_checks.saturating_add(1);
        true
    }
    pub(crate) fn patrol_due(&self,p:&Paths,plugged:Option<bool>)->bool {
        self.retry_handoff || self.stamp!=Some(Config::identity(p)) ||
            (self.cfg.fields.on("CHG_UNCAP",true) && plugged
                .is_some_and(|charging|charging!=(self.scene==Scene::Charging)))
    }
    // No lease, no outstanding handback, and no writer dependent on darkness.
    pub(crate) fn passive_dark(&self)->bool {
        // A listed game stays classified Game while dark. No client may
        // control it in this branch. A missing focus alone is not darkness.
        self.verified_dark && (self.scene==Scene::Off || self.plain_game_handoff())
            && self.action==ControlAction::Handoff && self.failures==0
            && !self.sleeping() && !self.retry_handoff && !self.game_pending && self.game_cap.is_none()
            && !self.e.has_records() && !self.controls.has_effects() && !self.threads.has_pending()
            && !self.cfg.enabled("THREAD_ALLOC") && !self.cfg.enabled("THREAD_ALLOC_GAME")
    }
    pub(crate) fn stopping(&self)->bool {self.owner.should_stop()}
    pub(crate) fn current_scene(&self)->Scene {self.scene}
    pub(crate) fn plain_game_handoff(&self)->bool {
        self.scene==Scene::Game && self.action==ControlAction::Handoff && !self.retry_handoff
            && self.failures==0 && !self.game_pending && self.game_cap.is_none() && !self.sleeping()
            && !self.e.has_records() && !self.controls.has_effects() && !self.threads.has_pending()
            && !self.cfg.enabled("FAS_ENABLED") && !self.cfg.enabled("THREAD_ALLOC_GAME")
            && !self.cfg.enabled("THREAD_ALLOC")
    }
    pub(crate) fn game_interval(&self)->Option<i32> { self.fas.interval_ms() }
    pub(crate) fn device(&self)->&Engine {&self.e}
    pub(crate) fn sampled(&mut self, p: &Paths, input: &Input, valid: bool) -> io::Result<String> {
        if !self.owner.alive() {
            return Err(io::ErrorKind::AlreadyExists.into());
        }
        let loaded = valid && self.permitted(p);
        if valid && !loaded {
            self.failures = self.failures.saturating_add(1);
        }
        let previous = Previous {
            scene: self.scene,
            last_daily: self.last_daily,
            same_session: self.session == input.package,
            retry: self.retry_handoff,
            journaled: self.e.has_records(),
            failures: self.failures,
        };
        let decision = self.selector.decide(&self.cfg, input, loaded, previous);
        self.verified_dark=loaded && input.screen==Some(false) && input.package.is_none();
        let frame = self.execute(p, input, decision)?;
        let mut text = self.observe_receipt(p, input)?.render(&frame.status);
        if self.cfg.enabled("LIMITER") {self.limiter.counters(&mut text);}
        self.owner.publish(&text)?;
        Ok(text)
    }
    pub(crate) fn watch_hint(&mut self,p:&Paths,on:bool){
        self.edge.arm(&p.root,mono_ms(),on && self.cfg.fields.on("FG_ACC",true));
    }
    pub(crate) fn foreground_edge(&mut self)->Option<bool> {
        let event=self.edge.changed(mono_ms());
        if event==Some(true) {self.eff.eco.early=self.eff.eco.early.saturating_add(1);}
        event
    }
    pub fn idle_once(&mut self,p:&Paths,delay:i32)->io::Result<()>{self.idle_mask(p,delay).map(|_|())}
    pub(crate) fn event_loss(&self)->u64 {self.events.stats.lost.saturating_add(self.events.stream_lost())}
    pub(crate) fn wake_count(&self)->u64 {self.events.stats.wakes}
    pub(crate) fn idle_mask(&mut self,p:&Paths,delay:i32)->io::Result<u32>{
        if self.owner.should_stop(){self.release_all(p)?;return Ok(0);}
        let mut mask=0;
        let now=mono_ms();self.owner.heartbeat(now)?;
        if self.sleeping() {
            if !self.standby.panel.as_ref().is_some_and(|panel|panel.wait_dark(delay.clamp(0,1600))) {
                self.end_sleep(p,"panel")?;
            } else if !self.sleep_valid(p) { self.end_sleep(p,"lease_or_power")?; }
        } else {
            let lost=self.events.stream_lost();
            let touch=self.active_trial().then(||self.contact.fd()).flatten();
            let bits=self.events.wait(delay.clamp(0,1600),touch,self.edge.fd())?;
            if self.events.stream.fd()>=0 && lost==self.events.stream_lost(){ mask=bits; }
        }
        // Pause/disable/signal require release; a lost lock must never restore.
        if !self.owner.alive(){return Err(io::ErrorKind::AlreadyExists.into());}
        if self.owner.should_stop(){self.release_all(p)?;return Ok(0);}
        Ok(mask)
    }
    pub fn uptime_ms(&self)->i64 {mono_ms().saturating_sub(self.started)}
}

#[cfg(test)]
mod tests {
    use super::*;
    use sf_sensors::Sample;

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
