// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0
//! A single coordinator owns all frequency requests. An observer is only a
//! hint to obtain a new, complete input, never permission to write hardware.
use crate::{config::{Config, Mode}, lifecycle::{self,Owner},mono_ms,policy::Frame,Paths,VERSION};
use policy_core::GpuPlan;
use sf_device::{Engine, Outcome, Pending, Status};
use sf_events::Events;
use std::{fmt::Write, io, time::Duration};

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

use sf_device::{CpuSnapshot, GpuAxis, GpuSnapshot, Policy};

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

// These are observations from status(), never the previous write request.
struct Readback<'a> {
    policy: &'a Policy,
    state: CpuSnapshot,
    goal: i64,
    result: &'static str,
}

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
        let _=writeln!(out,"fsm_bounds={}\nfsm_learn={}\nlearn_gen={}\nlearn_note={}\nacnf={}\nconf_model={}",
            u8::from(t.bounds),u8::from(t.learn),t.generation,t.note,t.confidence,t.confidence);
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
fn observation(o:&Outcome)->&'static str {
    match o.status {
        Status::Applied|Status::Matched=>"matched",Status::Lower=>"lower",Status::Floor=>"floor",
        Status::Pending=>"pending",Status::Locked=>"locked",Status::Rejected=>"rejected",
        Status::Unsupported=>"inactive",Status::Unconfirmed=>"unconfirmed",
    }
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
        self.stats.count=self.stats.count.saturating_add(self.stream.seen());
        self.stats.lost=self.stats.lost.saturating_add(self.stream.lost());
        self.stream.stop();self.stream=Events::start(0);self.active=false;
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

#[derive(Clone,Copy)]
struct Report {goal:i64, result:&'static str}
impl Default for Report {fn default()->Self {Self{goal:0,result:"inactive"}}}

pub struct Daemon {
    owner:Owner,
    selector:Selector,
    scene:Scene,
    e:Engine,
    events:Watch,
    fas:sf_fas::Observer,
    stamp:Option<[u64;9]>,
    cfg:Config,
    started:i64,
    tick:u64,
    retry_handoff:bool,
    gpu:Report,
    gpu_request:i64,
    cpu:[Report;16],
    failures:u32,
    cpu_after:[i64;16],
    errors:[u8;16],
    last_epoch:i64,
    last_daily:Option<i64>,
    /// Per-policy continuous dwell at the final cap, not an intermediate OPP.
    random_drop:[RandomDrop;16],
}
impl Daemon {
    pub fn claim(paths:&Paths)->io::Result<Self>{
        let owner=Owner::acquire(paths)?;
        if paths.root == std::path::Path::new("/") {owner.register()?;}
        let mut engine=Engine::new(&paths.root)?;
        let pending=engine.recover()?;
        let cfg=Config::load(paths)?;
        let started=mono_ms();
        Ok(Self {owner,selector:Selector::default(),scene:Scene::Recovery,e:engine,
            events:Watch::new(paths.root==std::path::Path::new("/")),fas:sf_fas::Observer::default(),stamp:None,cfg,started,tick:0,
            retry_handoff:!pending.is_empty(),gpu:Report::default(),gpu_request:0,cpu:[Report::default();16],
            failures:0,cpu_after:[0;16],errors:[0;16],last_epoch:0,last_daily:None,
            random_drop:[RandomDrop::default();16]})
    }
    /// A partial read cannot unlock the previous scene or reset pending state.
    fn reload(&mut self,p:&Paths)->bool {
        let stamps=|| Config::identity(p);
        let before=stamps();
        if before[0]!=0 && self.stamp==Some(before) {self.failures=0;return true;}
        if let Ok(cfg)=Config::load(p) {
            if stamps()==before && before[0]!=0 && cfg.valid_strategy() {
                self.cfg=cfg;self.stamp=Some(before);self.failures=0;self.last_daily=None;
                self.cpu_after=[0;16];self.errors=[0;16];self.random_drop=[RandomDrop::default();16];return true;
            }
        }
        self.failures=self.failures.saturating_add(1);false
    }
    fn before_submit(&mut self,p:&Paths)->io::Result<bool> {
        if self.permitted(p){return Ok(true);}
        self.scene=Scene::Recovery;
        self.events.suspend();
        if self.owner.should_stop(){self.release()?;}
        Ok(false)
    }
    fn release(&mut self)->io::Result<Pending>{
        if !self.owner.alive(){return Err(io::ErrorKind::AlreadyExists.into());}
        self.events.suspend();self.cpu=[Report::default();16];self.gpu=Report::default();self.gpu_request=0;
        self.cpu_after=[0;16];self.errors=[0;16];self.random_drop=[RandomDrop::default();16];
        self.retry_handoff=true;
        let left=self.e.handoff()?;
        self.retry_handoff=!left.is_empty() && !left.only_masked();Ok(left)
    }
    pub fn finish(mut self)->io::Result<Pending>{
        self.events.suspend();
        lifecycle::clean_shutdown(&self.owner,&mut self.e)?;
        Ok(self.e.pending())
    }
    fn permitted(&self,p:&Paths)->bool {
        self.owner.alive() && !lifecycle::stopping() && !lifecycle::blocked(p) &&
        !lifecycle::paused(p) && self.cfg.valid_strategy() && self.stamp==Some(Config::identity(p))
    }
    pub(crate) fn prepare(&mut self,p:&Paths)->Option<(&Config,&Engine,[u64;9])> {
        if !self.reload(p) || !self.permitted(p) { return None; }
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
        // A torn foreground sample is not a game exit. Hold *only* a
        // journaled cap for at most 1.5 s from the last confirmed daily
        // sample. No stale target, submit, restoration or AI capability.
        // A real handoff still runs the entire post-exit settling delay.
        let gap=next==Scene::Unknown && matches!(self.scene,Scene::Normal|Scene::FocusGap)
            && !self.retry_handoff && input.screen!=Some(false) && !input.boot && !input.camera
            && self.last_daily.is_some_and(|t| (0..=1500).contains(&input.now.saturating_sub(t)))
            && self.e.has_records();
        let next=if gap {Scene::FocusGap} else {next};
        if !matches!(self.scene,Scene::Recovery|Scene::FocusGap) && !self.scene.applies() && next.applies(){
            self.e.defer_cpu(Duration::from_secs(3));
        }
        if next!=Scene::Normal || self.scene!=Scene::Normal || !loaded || input.frame.camera {
            self.random_drop.fill(RandomDrop::default());
        }
        self.scene=next;
        self.e.set_screen_off(input.screen!=Some(true));
        if next==Scene::FocusGap || (!loaded && self.failures<3) { self.events.suspend(); }
        else if !self.scene.applies() || self.retry_handoff {
            self.release()?;
            if self.retry_handoff && self.scene.applies(){self.scene=Scene::Recovery;}
        } else if let Err(err)=self.evaluate(p,input){
            self.scene=Scene::Recovery;
            self.release()?;return Err(err);
        }
        self.last_daily=match self.scene {
            Scene::Normal if loaded && input.confirmed && input.screen==Some(true) => Some(input.now),
            Scene::FocusGap => self.last_daily,
            _ => None,
        };
        let game=if loaded && input.screen==Some(true) && self.scene==Scene::Game && input.confirmed && self.e.pending().is_empty() {
            input.package.as_deref().filter(|s|self.cfg.is_game(s) && self.cfg.mode(s)!=Mode::Full)
        }else{None};
        let frame=self.fas.step_prepared(&p.root,&self.cfg.fas,game,input.now);
        if let Some(summary)=frame.history {
            lifecycle::write_atomic(&p.runtime,"fas.last",summary.as_bytes())?;
        }
        let mut text=self.status(p,input)?;
        text.push_str(&frame.status);
        self.owner.publish(&text)?;Ok(text)
    }
    fn evaluate(&mut self,p:&Paths,input:&Input)->io::Result<()> {
        let now=input.now;
        let policies=self.e.topology()?;
        let mut goals=[0u32;16];
        // A policy absent from this patrol must not inherit a running timer.
        let previous=std::mem::take(&mut self.random_drop);
        // Screen-off must not create new frequency writes. Existing journal
        // ownership remains untouched and the normal handoff path still runs.
        let allow_extra=self.cfg.cpumax_random_drop_pct>0 && self.scene==Scene::Normal
            && !input.frame.camera && !input.frame.screen_off && now>0;
        let allow_ramp=self.cfg.cpumax_half_step && self.scene==Scene::Normal
            && !input.frame.camera && !input.frame.screen_off;
        self.events.stats.checks+=1;
        for policy in policies {
            let i=policy.id as usize;
            if self.scene==Scene::ScreenCap && !self.e.owns_cpu_request(policy.id) {
                self.cpu[i]=Report::default();continue;
            }
            // Only per-app AI needs a floor for planning. apply_cpu() checks
            // the live floor independently before every actual down-write.
            let min=if input.frame.ai[..2]!=[0,0] {self.e.cpu_min(policy.id).unwrap_or(0)} else {0};
            let target=input.frame.cpu(&self.cfg,&policy,min);
            if self.cpu[i].goal!=target { self.cpu_after[i]=0;self.errors[i]=0; }
            self.cpu[i]=Report{goal:target,result:"pending"};
            if target<=0 {self.cpu[i].result="floor";continue;}
            // Events report excursions even if the platform changed back before
            // the next read. The event threshold is always the final ceiling.
            for (id,goal) in goals.iter_mut().enumerate(){if policy.members & (1<<id)!=0{*goal=target as u32;}}
            let dwell=previous[i];
            let mut extra=None;
            if allow_extra && dwell.continuous(&policy,target,now) && self.e.holding_cpu(policy.id,target) {
                if now<dwell.until {
                    self.random_drop[i]=RandomDrop{last:now,..dwell};
                    self.cpu[i].result="matched";
                    continue;
                }
                extra=dwell.extra(&policy,self.cfg.cpumax_random_drop_pct);
            }
            if now>=self.cpu_after[i] {
                if !self.before_submit(p)?{return Ok(());}
                let result=self.e.patrol_cpu(policy.id,target,allow_ramp,extra)?;
                self.events.stats.cpu+=u64::from(result.submitted);
                // Intermediate success is not a final match or a Kin grant.
                self.cpu[i].result=if result.actual.is_some_and(|actual|actual>target) {
                    "pending"
                } else if result.actual.is_some_and(|actual|actual<target) {
                    "lower"
                } else {observation(&result)};
                if allow_extra && result.target==target && result.actual==Some(target)
                    && matches!(result.status,Status::Applied|Status::Matched) && self.e.owns_cpu_request(policy.id) {
                    self.random_drop[i]=RandomDrop::begin(&self.cfg,&policy,target,now);
                }
                if matches!(result.status,Status::Rejected|Status::Locked|Status::Unconfirmed){
                    self.errors[i]=(self.errors[i]+1).min(5);self.cpu_after[i]=now+(150<<self.errors[i]);
                }else if result.status==Status::Pending {self.cpu_after[i]=now+250;}
                else {self.errors[i]=0;self.cpu_after[i]=if result.submitted{now+150}else{0};}
            }
        }
        if self.scene==Scene::Normal{self.events.arm(now,goals);}else{self.events.suspend();}
        self.gpu=Report::default();self.gpu_request=0;
        if self.scene==Scene::ScreenCap && !self.e.owns_gpu_request(){return Ok(());}
        if let Ok(Some(g))=self.e.gpu(){
            match input.frame.gpu(&self.cfg,&g) {
                GpuPlan::Invalid=>self.gpu.result="invalid",
                GpuPlan::Reject{requested}=>{self.gpu_request=requested;self.gpu.result="rejected";}
                GpuPlan::Cap{requested,target}=>{
                    self.gpu_request=requested;
                    if !self.before_submit(p)?{return Ok(());}
                    let r=self.e.apply_gpu(target)?;
                    self.gpu=Report{goal:target,result:observation(&r)};
                    self.events.stats.gpu+=u64::from(r.submitted);
                }
            }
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

    fn status(&self,paths:&Paths,input:&Input)->io::Result<String>{
        let mut out=String::with_capacity(3072);
        let pending=self.e.pending();
        let holding=self.scene==Scene::FocusGap;
        let restoring=self.retry_handoff || (!holding && !self.scene.applies() && !pending.is_empty());
        let pkg=input.package.as_deref().filter(|v|input.screen==Some(true) && crate::config::valid_package(v)).unwrap_or("-");
        let game=self.scene==Scene::Game;
        let game_pkg=if game && input.confirmed && self.cfg.is_game(pkg) {pkg}else{"-"};
        let game_off=game && input.screen!=Some(true);
        let _=writeln!(out,"sf_options=1\nsoff_game={}\ngame_pkg={game_pkg}\nsoff_keep={}",
            u8::from(game_off),u8::from(self.scene==Scene::ScreenCap));
        let src=if input.source.len()<32 && input.source.bytes().all(|b|b.is_ascii_alphabetic() || b==b'_') {&input.source}else{"sys"};
        let category=input.frame.category.and_then(|i|crate::config::GROUPS.get(i)).copied().unwrap_or("-");
        let active=self.scene.applies() && !restoring && self.failures==0;
        let _=writeln!(out,"cap_only=1\ncpu_downonly=1\nstrat={}\nfg={pkg}\nfgsrc={src}\ncat={category}\ngame_cap=0\nhandoff_pending={}\nwalt_cap_pending={}\ncpu_control={}\ncap_pending={}\nboot_full={}\ninterval={}",u8::from(self.cfg.smart),u8::from(restoring),u8::from(pending.walt),if restoring || holding {"pending"}else{"downonly"},pending.settling,self.cfg.boot,self.cfg.interval);
        metrics(&mut out,&input.sample);
        let fgtype=if self.cfg.is_game(pkg) {0} else {match category {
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
        let _=writeln!(out,"ver={VERSION}\nstate={}\nreason={}\npid={}\ntick={}\nscreen={}\nmin_control=system\ncap_events={}\ncap_event_count={}\ncap_event_lost={}\ncap_event_errno={}\ncap_event_wakes={}\ncap_cpu_writes={}\ncap_gpu_writes={}\ncap_event_checks={}\nwalt_cap_active=0\ncminw=0\nkt_active=0\nkt_writes=0\n",self.scene.state(),self.scene.reason(),std::process::id(),self.tick,match input.screen {Some(true)=>"on",Some(false)=>"off",None=>"unknown"},self.events.backend(),self.events.stats.count+self.events.stream_seen(),self.events.stats.lost+self.events.stream_lost(),self.events.stats.errno,self.events.stats.wakes,self.events.stats.cpu,self.events.stats.gpu,self.events.stats.checks);
        let policies=self.e.topology()?;
        let mut rows=Vec::with_capacity(policies.len());
        for p in &policies {
            let id=p.id as usize;
            let state=self.e.cpu(p.id)?;
            let goal=if active{self.cpu[id].goal}else{0};
            let max=state.max_khz.unwrap_or(0);
            let result=match (active,self.cpu[id].result) {
                (false,_)=>"inactive",(true,"matched") if max!=goal=>"unconfirmed",
                (true,"lower") if max<=0 || max>=goal=>"unconfirmed",(_,result)=>result,
            };
            let _=writeln!(out,"cpu_goal_{id}={goal}\ncpu_result_{id}={result}\ncpu_min_khz_{id}={}\ncpu_max_khz_{id}={max}\ncpu_cur_khz_{id}={}\ncpucur_{id}={max}",state.min_khz.unwrap_or(0),state.cur_khz.unwrap_or(0));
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
        let waiting=u8::from(result=="pending");
        let _=writeln!(out,"gpu_goal={goal}\ngpu_result={result}\ngpu_request={request}\ngpu_cap={request},{goal},{measured},{backend},{waiting}");
        let journal_ok=!restoring && !pending.walt && !pending.msm && !pending.mtk && !pending.fault
            && pending.masked==0 && pending.settling==0;
        let gpu_clamp=result=="lower" || (measured>0 && measured<goal);
        let blocked=!journal_ok || gpu_clamp || gpu.is_none() || matches!(result,"pending"|"unconfirmed"|"invalid");
        self.kin_status(&mut out,paths,input,KinReadback{
            policies:&policies,rows:&rows,gpu:gpu.as_ref(),blocked,
        });
        Ok(out)
    }
    pub fn idle_once(&mut self,p:&Paths,delay:i32)->io::Result<()>{
        if self.owner.should_stop(){let _=self.release()?;return Ok(());}
        let now=mono_ms();self.owner.heartbeat(now)?;
        let _=self.events.wait(delay.clamp(0,1600))?;
        if now.saturating_sub(self.last_epoch)>60_000 {self.last_epoch=now;}
        // A stale configuration only revokes permission for a NEW write.
        // Dropping existing ownership here would raise Max on every reload.
        // Pause/disable/signal are explicit handoff requests. Lock loss is not.
        if !self.owner.alive(){return Err(io::ErrorKind::AlreadyExists.into());}
        if self.owner.should_stop() || lifecycle::blocked(p){let _=self.release()?;}
        Ok(())
    }
    pub fn uptime_ms(&self)->i64 {mono_ms().saturating_sub(self.started)}
}
