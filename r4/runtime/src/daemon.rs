// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0
//! A single coordinator owns all frequency requests. An observer is only a
//! hint to obtain a new, complete input, never permission to write hardware.
use crate::{config::{Config, Mode}, lifecycle::{self,Owner},mono_ms,policy::Frame,Paths,VERSION};
use policy_core::GpuPlan;
use sf_device::{Engine, Outcome, Pending, Status};
use sf_events::Events;
use std::{fmt::Write, io, time::Duration};

#[derive(Debug,Clone,Copy,PartialEq,Eq)]
pub enum Scene { Normal, ScreenCap, Game, Full, Boot, Camera, Off, Unknown, Recovery }
impl Scene {
    fn applies(self)->bool {matches!(self,Self::Normal|Self::ScreenCap)}
    fn state(self)->&'static str {
        match self {Self::Normal|Self::ScreenCap=>"normal",Self::Recovery=>"recovery",_=>"game"}
    }
    fn reason(self)->&'static str {
        match self {Self::Normal|Self::ScreenCap=>"-",Self::Game=>"game",Self::Full=>"app_full",Self::Boot=>"boot",Self::Camera=>"camera",Self::Off=>"screen",Self::Unknown=>"unknown",Self::Recovery=>"config"}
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
    pub fsm:i32,
    pub battery:i32,
    pub charging:bool,
    pub psi_steps:i32,
}
#[derive(Default)]
pub struct Selector {missing_since:Option<i64>,game:bool,previous:String}
impl Selector {
    pub fn classify(&mut self,c:&Config,input:&Input)->Scene {
        let Some(name)=input.package.as_deref().filter(|s|crate::config::valid_package(s)) else {
            self.missing_since=None;
            if self.game{return Scene::Game;}
            return if input.screen==Some(false){Scene::Off}else{Scene::Unknown};
        };
        if c.is_game(name) {self.game=true;self.missing_since=None;self.previous=name.into();return Scene::Game;}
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
        if input.screen==Some(false) {
            return if mode==Mode::Soff || (mode!=Mode::Keep && (c.fields.on("SCREEN_UNCAP",false) || c.fields.get("SCREEN_POLICY")==Some("uncap"))) {Scene::Off}else{Scene::ScreenCap};
        }
        if input.screen!=Some(true) || !input.confirmed {return Scene::Unknown;}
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
            failures:0,cpu_after:[0;16],errors:[0;16],last_epoch:0})
    }
    /// A partial read cannot unlock the previous scene or reset pending state.
    fn reload(&mut self,p:&Paths)->bool {
        let stamps=|| Config::identity(p);
        let before=stamps();
        if before[0]!=0 && self.stamp==Some(before) {self.failures=0;return true;}
        if let Ok(cfg)=Config::load(p) {
            if stamps()==before && before[0]!=0 && cfg.valid_strategy() {
                self.cfg=cfg;self.stamp=Some(before);self.failures=0;
                self.cpu_after=[0;16];self.errors=[0;16];return true;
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
        self.cpu_after=[0;16];self.errors=[0;16];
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
    pub(crate) fn prepare(&mut self,p:&Paths)->Option<(&Config,&Engine)> {
        (self.reload(p) && self.permitted(p)).then_some((&self.cfg,&self.e))
    }
    pub(crate) fn stopping(&self)->bool {self.owner.should_stop()}
    pub(crate) fn current_scene(&self)->Scene {self.scene}
    pub(crate) fn device(&self)->&Engine {&self.e}
    pub(crate) fn sampled(&mut self,p:&Paths,input:&Input,valid:bool)->io::Result<String>{
        if !self.owner.alive(){return Err(io::ErrorKind::AlreadyExists.into());}
        let loaded=valid && self.permitted(p);
        if valid && !loaded {self.failures=self.failures.saturating_add(1);}
        let next=if !loaded {Scene::Recovery}else{self.selector.classify(&self.cfg,input)};
        self.commit_step(p,input,loaded,next)
    }
    fn commit_step(&mut self,p:&Paths,input:&Input,loaded:bool,next:Scene)->io::Result<String>{
        self.tick+=1;
        if self.scene!=next && self.scene!=Scene::Recovery && !self.scene.applies() && next.applies(){
            self.e.defer_cpu(Duration::from_secs(3));
        }
        self.scene=next;
        self.e.set_screen_off(input.screen!=Some(true));
        if !loaded && self.failures<3 { self.events.suspend(); }
        else if !self.scene.applies() || self.retry_handoff {
            self.release()?;
            if self.retry_handoff && self.scene.applies(){self.scene=Scene::Recovery;}
        } else if let Err(err)=self.evaluate(p,input){
            self.scene=Scene::Recovery;
            self.release()?;return Err(err);
        }
        let game=if loaded && input.screen==Some(true) && self.scene==Scene::Game && input.confirmed && self.e.pending().is_empty() {
            input.package.as_deref().filter(|s|self.cfg.is_game(s) && self.cfg.mode(s)!=Mode::Full)
        }else{None};
        let frame=self.fas.step(&p.root,self.cfg.raw(),game,input.now);
        let mut text=self.status(input)?;
        text.push_str(&frame.status);
        if let Some(summary)=frame.history {
            lifecycle::write_atomic(&p.runtime,"fas.last",summary.as_bytes())?;
        }
        self.owner.publish(&text)?;Ok(text)
    }
    fn evaluate(&mut self,p:&Paths,input:&Input)->io::Result<()> {
        let now=input.now;
        let policies=self.e.topology()?;
        let mut goals=[0u32;16];
        self.events.stats.checks+=1;
        for policy in policies {
            let i=policy.id as usize;
            let min=self.e.cpu(policy.id)?.min_khz.unwrap_or(0);
            let target=input.frame.cpu(&self.cfg,&policy,min);
            if self.cpu[i].goal!=target { self.cpu_after[i]=0;self.errors[i]=0; }
            self.cpu[i]=Report{goal:target,result:"pending"};
            if target<=0 {self.cpu[i].result="floor";continue;}
            let due=now>=self.cpu_after[i];
            if due {
                if !self.before_submit(p)?{return Ok(());}
                let result=self.e.apply_cpu(policy.id,target)?;
                self.events.stats.cpu+=u64::from(result.submitted);
                self.cpu[i].result=observation(&result);
                if matches!(result.status,Status::Rejected|Status::Locked|Status::Unconfirmed){
                    self.errors[i]=(self.errors[i]+1).min(5);self.cpu_after[i]=now+(150<<self.errors[i]);
                }else if result.status==Status::Pending {self.cpu_after[i]=now+250;}
                else {self.errors[i]=0;self.cpu_after[i]=if result.submitted{now+150}else{0};}
            }
            for (id,goal) in goals.iter_mut().enumerate(){if policy.members & (1<<id)!=0{*goal=target as u32;}}
        }
        if self.scene==Scene::Normal{self.events.arm(now,goals);}else{self.events.suspend();}
        self.gpu=Report::default();self.gpu_request=0;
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

    fn status(&self,input:&Input)->io::Result<String>{
        let mut out=String::new();
        let pending=self.e.pending();
        let restoring=self.retry_handoff || (!self.scene.applies() && !pending.is_empty());
        let pkg=input.package.as_deref().filter(|v|crate::config::valid_package(v)).unwrap_or("-");
        let src=if input.source.len()<32 && input.source.bytes().all(|b|b.is_ascii_alphabetic() || b==b'_') {&input.source}else{"sys"};
        let category=input.frame.category.and_then(|i|crate::config::GROUPS.get(i)).copied().unwrap_or("-");
        let active=self.scene.applies() && !restoring && self.failures==0;
        let _=writeln!(out,"cap_only=1\ncpu_downonly=1\nstrat={}\nfg={pkg}\nfgsrc={src}\ncat={category}\ngame_cap=0\nhandoff_pending={}\nwalt_cap_pending={}\ncpu_control={}\ncap_pending={}\nboot_full={}\ninterval={}",u8::from(self.cfg.smart),u8::from(restoring),u8::from(pending.walt),if restoring{"pending"}else{"downonly"},pending.settling,self.cfg.boot,self.cfg.interval);
        let _=writeln!(out,"batt={}\ntemp={}\nchg={}\nth={}\nbcut={}\npsi={}\ndlt={}\nfsm={}\nkin_protocol=3\nprofile={}\nconfig_failures={}",input.battery,input.frame.temp_m/1000,u8::from(input.charging),input.frame.thermal_steps,input.frame.battery_cut,input.psi_steps,input.frame.dynamic_delta,input.fsm,if self.cfg.profile_id.is_empty(){"-"}else{&self.cfg.profile_id},self.failures);
        let _=writeln!(out,"ver={VERSION}\nstate={}\nreason={}\npid={}\ntick={}\nscreen={}\nmin_control=system\ncap_events={}\ncap_event_count={}\ncap_event_lost={}\ncap_event_errno={}\ncap_event_wakes={}\ncap_cpu_writes={}\ncap_gpu_writes={}\ncap_event_checks={}\nwalt_cap_active=0\ncminw=0\nkt_active=0\nkt_writes=0\n",self.scene.state(),self.scene.reason(),std::process::id(),self.tick,if input.screen==Some(true){"on"}else{"off"},self.events.backend(),self.events.stats.count+self.events.stream_seen(),self.events.stats.lost+self.events.stream_lost(),self.events.stats.errno,self.events.stats.wakes,self.events.stats.cpu,self.events.stats.gpu,self.events.stats.checks);
        for p in self.e.topology()? {
            let id=p.id as usize;
            let state=self.e.cpu(p.id)?;
            let goal=if active{self.cpu[id].goal}else{0};
            let max=state.max_khz.unwrap_or(0);
            let result=match (active,self.cpu[id].result) {
                (false,_)=>"inactive",(true,"matched") if max!=goal=>"unconfirmed",
                (true,"lower") if max<=0 || max>=goal=>"unconfirmed",(_,result)=>result,
            };
            let _=writeln!(out,"cpu_goal_{id}={goal}\ncpu_result_{id}={result}\ncpu_min_khz_{id}={}\ncpu_max_khz_{id}={max}\ncpu_cur_khz_{id}={}\ncpucur_{id}={max}",state.min_khz.unwrap_or(0),state.cur_khz.unwrap_or(0));
        }
        let gpu=self.e.gpu().ok().flatten();
        let measured=gpu.and_then(|x|x.max_hz).unwrap_or(0);
        let result=if !active{"inactive"}else if self.gpu.result=="matched" && self.gpu.goal!=measured {"unconfirmed"}else{self.gpu.result};
        let _=writeln!(out,"gpu_goal={}\ngpu_result={result}\ngpu_request={}\ngpu_cap={},{},{measured},{},0",self.gpu.goal,self.gpu_request,self.gpu_request,self.gpu.goal,u8::from(result=="matched"));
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
