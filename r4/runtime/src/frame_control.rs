// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0
//! The controller makes proposals. Only a read-back device lease proves ownership.
mod budget;
mod limits;
mod trial;
use budget::{Budget,Window};
use trial::{Ledger,Probe};
use crate::{config::Config, daemon::Input, read_small, threads::pressure::{Layout,Load,Meter}, Paths};
use sf_device::{Engine,Policy};
use std::{os::unix::fs::MetadataExt,path::Path};

const MS:i64=1_000_000;
pub(crate) type Request=(u32,i64,i64);
type Decision=Result<Option<Request>, &'static str>;

fn text(path:&Path, limit:usize)->Option<String> {
    String::from_utf8(read_small(path,limit).ok()?).ok()
}
fn number(path:&Path)->Option<i64> {text(path,63)?.trim_end().parse().ok()}

fn safe(p:&Paths,cfg:&Config,input:&Input)->Option<()> {
    let s=&input.sample;
    let temp=number(&p.root.join("sys/class/power_supply/battery/temp"))?;
    let psi=text(&p.root.join("proc/pressure/cpu"),1024)?;
    let mut some=psi.lines().filter_map(|l|l.strip_prefix("some "));
    let mut avg=some.next()?.split_ascii_whitespace().filter_map(|v|v.strip_prefix("avg10="));
    let pressure=avg.next()?.parse::<f64>().ok()?;
    let high=cfg.fields.number("TH_HIGH",35,110,75);
    let protect=cfg.fields.number("TH_PROTECT",0,110,0);
    let ceiling=if protect>0 {high.min(protect)} else {high};
    (s.stat_power=="handback" && !s.charging && s.vendor.is_some() && (16..=100).contains(&s.capacity)
        && (100..410).contains(&temp) && s.thermal_steps==0 && s.battery_cut==0
        && input.frame.thermal_steps==0 && (1..ceiling*1000).contains(&s.temperature_milli)
        && some.next().is_none() && avg.next().is_none() && (0.0..14.5).contains(&pressure)).then_some(())
}

#[derive(PartialEq, Eq)]
struct Axis { index:usize, floor:i64, node:(u64,u64) }
impl Axis {
    fn inspect(p:&Paths,e:&Engine,pol:&Policy,index:usize,expected:i64)->Option<(Self,i64)> {
        let dir=p.cpus().join(format!("cpufreq/policy{}",pol.id));
        let meta=dir.join("scaling_max_freq").symlink_metadata().ok()?;
        if !meta.is_file() || meta.mode()&0o222==0 || meta.ino()==0 || pol.hw_min<=0
            || number(&dir.join("cpuinfo_max_freq"))!=Some(pol.hw_max)
            || pol.frequencies.last()!=Some(&pol.hw_max) || pol.frequencies.len()>256
            || pol.boost.contains(&pol.hw_max) {return None;}
        let boost=dir.join("scaling_boost_frequencies");
        if boost.try_exists().ok()? && !text(&boost,4094)?.trim().is_empty() && pol.boost.is_empty(){return None;}
        let cpu=e.cpu(pol.id).ok()?;
        let floor=cpu.min_khz?;
        let demand=number(&dir.join("scaling_cur_freq"))?;
        if cpu.max_khz!=Some(expected) || !(pol.hw_min..expected).contains(&floor)
            || !(1..=expected).contains(&demand) || !(1..=expected).contains(&cpu.cur_khz?){return None;}
        Some((Self{index,floor,node:(meta.dev(),meta.ino())}, demand.max(cpu.cur_khz?)))
    }
    fn lower(&self,p:&Policy,current:i64,reference:Option<i64>)->Option<i64> {
        if current!=p.hw_max && reference.is_none(){return None;}
        let next=p.frequencies.iter().rev().copied().find(|v| *v<current && !p.boost.contains(v))?;
        (next>self.floor && next*100>=current*85 && next>=reference.unwrap_or(0)).then_some(next)
    }
}

// Prefer domains with real game work and spare capacity, not the highest CPU ID.
fn score(load:Load, i:usize, current:i64, next:i64, demand:i64)->Option<u64> {
    let share=u64::from(load.share[i]);
    let peak=i64::from(load.peak[i]);
    if share<150 || load.wait>=60 || peak*current>=next*700 || demand>=next {return None;}
    let room=1000-demand*1000/next;
    Some(share*(room as u64)*(1000-peak as u64))
}

#[derive(Default)]
pub(crate) struct Controller {
    game:String,
    retry:i64,
    at:i64,
    since:i64,
    identity:Option<(i32,u64,i64,Budget,u64)>,
    layout:Option<Layout>,
    policies:Vec<Policy>,
    references:[Option<i64>;16],
    meter:Meter,
    window:Window,
    thermal:budget::Thermal,
    reserves:[i64;16],
    axis:Option<Axis>,
    clean:bool,
    ledger:Ledger,
    pub reason:&'static str,
}

impl Controller {
    pub fn ready(&self,game:&str,now:i64)->bool {now>0 && (self.game!=game || now>=self.retry)}
    pub fn pause(&mut self,now:i64,reason:&'static str) {
        let delay=match reason {
            "external"|"readback"|"topology"=>30_000,
            "threads"|"scan_budget"|"no_headroom"|"tuning"=>60_000,
            "burst"|"frame_debt"|"average"|"queue"=>12_000,
            _=>6000,
        };
        *self=Self{game:std::mem::take(&mut self.game),retry:now.saturating_add(delay),reason,..Self::default()};
    }
    pub fn selected(&self)->Option<(&Policy,(u64,u64))> {
        let axis=self.axis.as_ref()?;
        Some((&self.policies[axis.index],axis.node))
    }
    pub fn decide(&mut self,p:&Paths,cfg:&Config,input:&Input,engine:&Engine,observer:&sf_fas::Observer,held:Option<Request>)->Option<Request> {
        let game=input.package.as_deref()?;
        if self.game!=game { *self=Self{game:game.into(),..Self::default()}; }
        if !self.ready(game,input.now) {return None;}
        match self.tick(p,cfg,input,engine,observer,held) {
            Ok(request)=>request,
            Err(reason)=>{self.pause(input.now,reason);None}
        }
    }
    fn tick(&mut self,p:&Paths,cfg:&Config,input:&Input,e:&Engine,observer:&sf_fas::Observer,held:Option<Request>)->Decision {
        if !input.confirmed || input.screen!=Some(true) || input.boot || input.camera || input.frame.camera
            || !cfg.is_game(&self.game) || cfg.has_app_mode(&self.game) || !cfg.enabled("FAS_ENABLED")
            || !cfg.opted("FAS_OBSERVE") || cfg.fields.get("FAS_OBSERVE")!=Some("0") {return Err("config");}
        let (at,fps)=observer.cadence().ok_or("stale")?;
        let now=if p.root==Path::new("/"){crate::service::elapsed_ms()}else{input.now};
        if at<=0 || !(0..=1000).contains(&now.saturating_sub(at)) || (self.at!=0 && !(0..=1000).contains(&(at-self.at))) {return Err("stale");}
        if self.since==0 {self.since=at;}
        if fps==0 {
            if held.is_some() || self.identity.is_some() || at-self.since>12_000 {return Err("cadence");}
            self.reason="cadence";
            return Ok(None);
        }
        safe(p,cfg,input).ok_or("safety")?;
        if self.at==at {return Ok(held);}
        let frame=observer.evidence().ok_or("evidence")?;
        let budget=Budget::read(cfg,i64::from(frame.fps),frame.period_ns).ok_or("tuning")?;
        let key=(frame.pid,frame.birth,frame.period_ns,budget,cfg.stamp);
        if self.identity.is_some_and(|old| old!=key) {return Err("cadence");}
        let pending=e.pending();
        if let Some((id,_,_))=held {
            if pending!=(sf_device::Pending{records:1,..Default::default()}) || !e.owns_cpu_request(id) {return Err("external");}
        } else if !pending.is_empty() {return Err("external");}
        let policies=e.topology().map_err(|_|"topology")?;
        let layout=Layout::read(p,&policies).ok_or("topology")?;
        if self.identity.is_none() {
            let soc=if p.root==Path::new("/") {
                limits::identify(["ro.soc.model","ro.board.platform","ro.chipname"].map(crate::export::prop))
            } else {text(&p.runtime.join("soc"),64).unwrap_or_default()};
            self.references=limits::targets(&policies,soc.trim());
            for (reserve,policy) in self.reserves.iter_mut().zip(&policies) {
                *reserve=budget.reserve(policy);
            }
            self.policies=policies;
            self.layout=Some(layout.clone());
            self.identity=Some(key);
            self.since=at;
        } else if self.layout.as_ref()!=Some(&layout) || self.policies!=policies {return Err("topology");}
        self.at=frame.at_ms;
        let warm=input.sample.temperature_milli>=cfg.fields.number("TH_LOW",30,105,68)*1000;
        let target_fps=self.thermal.target(budget,at,warm);
        let Some(load)=self.meter.sample(p,frame.pid,frame.birth,&layout,at)? else {self.reason="threads";return Ok(None)};
        if load.wait>=100 {return Err("queue");}
        let allowed=|i:usize,pol:&Policy| !input.sample.vendor.is_some_and(|votes| votes.iter().enumerate().any(|(cpu,&max)|
            layout.masks[i] & (1u64<<cpu)!=0 && max>0 && max<pol.hw_max));
        if self.axis.is_none() {
            self.axis=self.policies.iter().enumerate().filter_map(|(i,pol)| {
                if !allowed(i,pol){return None;}
                let (axis,demand)=Axis::inspect(p,e,pol,i,pol.hw_max)?;
                let next=axis.lower(pol,pol.hw_max,self.references[i])?;
                Some((score(load,i,pol.hw_max,next,demand+self.reserves[i])?,axis))
            }).max_by_key(|(s,_)|*s).map(|(_,a)|a);
            self.reason="no_headroom";
            if self.axis.is_some(){self.since=at;self.clean=true;self.reason="baseline";}
            else if at-self.since>8000 {return Err("no_headroom");}
            return Ok(None);
        }
        let axis=self.axis.as_ref().ok_or("topology")?;
        let i=axis.index;
        let pol=&self.policies[i];
        if !allowed(i,pol) || held.is_some_and(|(id,base,_)| (id,base)!=(pol.id,pol.hw_max)){return Err("external");}
        let current=held.map_or(pol.hw_max,|r|r.2);
        let (live,demand)=Axis::inspect(p,e,pol,i,current).ok_or("external")?;
        if live!=*axis {return Err("external");}
        if load.share[i]<100 || load.peak[i]>=850 {return Err("queue");}
        let next=axis.lower(pol,current,self.references[i]);
        let required=demand+self.reserves[i];
        // GPU pressure only vetoes a new downward probe. Never postpone a
        // relaxation, queue guard or mandatory handback.
        self.clean &= input.sample.gpu_busy<90;
        self.clean &= next.and_then(|v|score(load,i,current,v,required)).is_some() && !(load.weak && held.is_some());
        let feedback=self.window.push(frame.intervals,at,budget,target_fps,held.is_some())?;
        self.reason=if held.is_none(){"baseline"}else if self.window.settle_until!=0{"settling"}else{"stable"};
        let target=match feedback {
            budget::Feedback::Wait=>return Ok(held),
            budget::Feedback::Relax=>{
                // Returning the last step is a complete handback, not a new
                // request for the hardware maximum. It is never held back: the
                // ledger only makes the *next* downward probe wait.
                self.reason="relax";
                self.ledger.returned(at);
                pol.frequencies.iter().copied().find(|v| *v>current && *v<pol.hw_max && !pol.boost.contains(v))
                    .ok_or("frame_debt")?
            }
            budget::Feedback::Reduce=>{
                // One fast window during a loading screen or a scene change is
                // not proof of headroom; two comparable clean windows are.
                let proven=self.ledger.confirm(Probe::read(&load,i),self.clean);
                let free=self.ledger.permitted(at);
                let step=proven && free && Ledger::dwell(self.since,at);
                self.clean=true;
                if !step {
                    if !proven {self.reason="transition";}
                    else if !free {self.reason="backoff";}
                    if held.is_none() && at-self.since>8000 {return Err("no_headroom");}
                    return Ok(held);
                }
                self.ledger.stepped();
                self.reason="step";
                next.ok_or("no_headroom")?
            }
        };
        self.clean=true;
        self.window.isolate(at);
        self.since=at;
        Ok(Some((pol.id,pol.hw_max,target)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn opp_ladder_respects_irregular_gaps_boost_and_floor() {
        for top in [1_200_000,2_900_000,4_608_000,5_500_000] {
            let p=Policy{id:9,members:1,tier:2,hw_min:top/3,hw_max:top,opps:String::new(),
                frequencies:[40,70,80,85,90,95,100].map(|v|top*v/100).to_vec(),boost:vec![top*95/100]};
            let mut a=Axis{index:0,floor:top/3,node:(1,1)};
            assert_eq!(a.lower(&p,top,None),Some(top*90/100));
            assert_eq!(a.lower(&p,top*90/100,None),None);
            assert_eq!(a.lower(&p,top*90/100,Some(top*85/100)),Some(top*85/100));
            a.floor=top*90/100;
            assert_eq!(a.lower(&p,top,None),None);
        }
    }
    #[test]
    fn no_cross_package_cooldown() {
        let mut c=Controller{game:"dev.game".into(),..Controller::default()};
        c.pause(500,"stale");
        assert!(!c.ready("dev.game",6499));
        assert!(c.ready("dev.game",6500) && c.ready("dev.other",600));
    }
    #[test]
    fn a_session_reset_forgets_a_returned_probe_and_its_pause() {
        let at=10_000;
        let mut c=Controller{game:"dev.game".into(),..Controller::default()};
        c.ledger.returned(at);
        assert!(!c.ledger.permitted(at+1));
        // Any error path clears the trial bookkeeping, never postpones it.
        c.pause(at,"burst");
        assert!(c.ledger.permitted(0));
        assert!(!c.ready("dev.game",at+11_999) && c.ready("dev.game",at+12_000));
        // A different package is never blocked by this session's pause.
        assert!(c.ready("dev.other",at));
    }
    #[test]
    fn choose_spare_domain_not_hottest_thread() {
        let mut l=Load::default(); l.share[..3].copy_from_slice(&[100,380,520]);l.peak[2]=820;
        assert!(score(l,0,100,90,30).is_none());
        assert!(score(l,1,100,90,50).is_some());
        assert!(score(l,2,100,90,50).is_none());
        l.wait=100;
        assert!(score(l,1,100,90,50).is_none());
    }
}
