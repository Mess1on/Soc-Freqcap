// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0
//! Dynamic ceiling: one owned policy and one real lower OPP, never a fixed MHz floor.
//! The coordinator is the sole actuator and owns withdrawal on all invalidations.
use crate::{daemon::Input, read_small, Paths};
use sf_device::Policy;
use std::fmt::Write;

const HOLD_MS: i64 = 3000;
pub(crate) const PROBE_MS: i64 = 1200;
pub(crate) const GUARD_POLL_MS: i32 = 180;
const MIN_INTERVAL_MS: i64 = 100;
const MAX_INTERVAL_MS: i64 = 1100;
const REARM_MS: i64 = 15_000;
const FAILURE_MS: i64 = 30_000;
pub(crate) const LOW_PCT: u32 = 30;
type Stat = [Option<[u64; 8]>; 16];

fn parse(text: &str) -> Option<Stat> {
    let mut cpus = [None; 16];
    for line in text.lines() {
        let mut fields = line.split_ascii_whitespace();
        let Some(id) = fields
            .next()
            .and_then(|s| s.strip_prefix("cpu"))
            .and_then(|s| s.parse::<usize>().ok())
        else {
            continue;
        };
        let row = cpus.get_mut(id)?;
        // guest and guest_nice are already included in user and nice.
        let mut ticks = [0; 8];
        let mut n = 0;
        for (i, field) in fields.take(8).enumerate() {
            ticks[i] = field.parse().ok()?;
            n += 1;
        }
        if n < 4 || row.replace(ticks).is_some() {
            return None;
        }
    }
    cpus.iter().any(Option::is_some).then_some(cpus)
}

fn load(old: &Stat, new: &Stat, mut mask: u32, average: bool) -> Option<u32> {
    let count = mask.count_ones();
    let (mut sum, mut peak) = (0u32, 0u32);
    // A missing or reset member cannot be treated as an idle CPU.
    while mask != 0 {
        let id = mask.trailing_zeros() as usize;
        mask &= mask - 1;
        let a = old.get(id)?.as_ref()?;
        let b = new[id].as_ref()?;
        let (mut busy, mut total) = (0u128, 0u128);
        for i in 0..8 {
            let delta = u128::from(b[i].checked_sub(a[i])?);
            total += delta;
            if i != 3 && i != 4 {
                busy += delta;
            } // idle and iowait
        }
        let pct = (busy * 100).checked_div(total)? as u32;
        sum += pct;
        peak = peak.max(pct);
    }
    if average {
        sum.checked_div(count)
    } else {
        (count > 0).then_some(peak)
    }
}

fn read_stat(p: &Paths) -> Option<Stat> {
    let bytes = read_small(&p.root.join("proc/stat"), 1024 * 1024).ok()?;
    parse(std::str::from_utf8(&bytes).ok()?)
}

// A short differential complements PSI (queueing) and the slower smart FSM.
// A missing or reset member vetoes the extra step, even if its peers are idle.
#[derive(Default)]
pub(crate) struct QuietLoad {
    previous: Option<(i64, u32, Stat)>,
    peaks: Option<(Stat, Stat)>,
}

impl QuietLoad {
    pub(crate) fn clear(&mut self) { self.previous = None; self.peaks = None; }

    /// Fresh peak for any policy mask from the last accepted differential.
    pub(crate) fn peak(&self, mask: u32) -> Option<u32> {
        let (old, new) = self.peaks?;
        load(&old, &new, mask, false)
    }

    pub(crate) fn check(&mut self, p: &Paths, now: i64, mask: u32) -> Result<(), &'static str> {
        if now <= 0 || mask == 0 { self.clear(); return Err("load_unknown"); }
        let Some(stat) = read_stat(p) else { self.clear(); return Err("load_unknown"); };
        // Do not silently exclude an online CPU if related_cpus was incomplete.
        let covered = stat.iter().enumerate().all(|(i, v)| v.is_some() == (mask & (1 << i) != 0));
        if !covered { self.clear(); return Err("load_unknown"); }
        let (at, old_mask, old) = self.previous.replace((now, mask, stat)).ok_or("warmup")?;
        if old_mask != mask || !(100..=1500).contains(&now.saturating_sub(at)) {
            self.peaks = None;
            return Err("warmup");
        }
        if load(&old, &stat, mask, false).is_none() {
            self.peaks = None;
            return Err("load_unknown");
        }
        self.peaks = Some((old, stat));
        Ok(())
    }
}

// Both the high-frequency test and the one-step budget use the original cap.
pub(crate) fn step(p: &Policy, base: i64, min: i64, cur: i64) -> Result<i64, &'static str> {
    if base <= 0 || base > p.hw_max || !p.frequencies.contains(&base) {
        return Err("invalid_base");
    }
    let high = base - base * 14 / 100;
    if p.boost.contains(&base){return Err("no_step");}
    if !(high..=p.hw_max).contains(&cur) {
        return Err("frequency");
    }
    let next = p.snap(base - 1).filter(|&v| v >= high && !p.boost.contains(&v)).ok_or("no_step")?;
    if min <= 0 || min < p.hw_min || next <= min {
        return Err("floor");
    }
    Ok(next)
}

#[derive(Default, Clone, Copy)]
struct Window {
    members: u32,
    online: u32,
    base: i64,
    low_ms: i64,
    high_samples: u8,
    peak: Option<u32>,
    baseline: u32,
    target: i64,
    deadline: i64,
    retry_at: i64,
    setbacks: u8,
    fingerprint: u64,
    min: i64,

}

impl Window {
    fn reset_samples(&mut self) {
        self.low_ms = 0;
        self.high_samples = 0;
        self.base = 0;
        self.min = 0;

    }

    fn stop(&mut self, now: i64, pressure: bool) {
        self.reset_samples();
        if self.deadline == 0 {
            return;
        }
        self.setbacks = if pressure {
            (self.setbacks + 1).min(4)
        } else {
            self.setbacks.saturating_sub(1)
        };
        self.retry_at = now.saturating_add(if pressure {
            FAILURE_MS.saturating_mul(1_i64 << self.setbacks.saturating_sub(1)).min(120_000)
        } else { REARM_MS });
        self.deadline = 0;
        self.target = 0;
    }
}

#[derive(Default)]
pub(crate) struct Limiter {
    prev: Stat,
    total_us: Option<i64>,
    at: i64,
    app: Option<String>,
    mode: i32,
    windows: [Window; 16],
    proposed: bool,
    confirmed: bool,
    /// Domain selected for this quiet episode; never move an active lease.
    selected: Option<u32>,
    /// Frequency table and membership generation, including all siblings.
    generation: u64,
    domain: Option<u32>,
    online: u32,
    retry:i64,
    started_at:i64,
    active_ms:u64,
    observations:[u64;8],
    /// Do not grant again in the same quiet episode after a timeout.
    spent: bool,
    started_count: u64,
    matched_count: u64,
    exited_count: u64,
    rejected_count: u64,
    pressure_count: u64,
    external_count: u64,
    touch_count: u64,
    last_policy: Option<u32>,
    last_normal: i64,
    last_trial: i64,
    why: Option<&'static str>,
}

// Sample.wait is FSM dwell, not PSI. The adaptation-only stall is in ms/s.
fn some_total(text: &str) -> Option<i64> {
    let mut fields = text
        .lines()
        .next()?
        .strip_prefix("some ")?
        .split_ascii_whitespace()
        .filter_map(|v| v.strip_prefix("total="));
    let value = fields.next()?;
    if fields.next().is_some() || !value.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    value.parse().ok()
}

pub(crate) fn wait_pct(before: i64, after: i64, dt: i64) -> Option<i64> {
    if before < 0 || after < before || !(100..=2500).contains(&dt) {
        return None;
    }
    let delta = after - before;
    if delta > dt * 1100 {
        return None;
    }
    Some((delta / (dt * 10)).min(100))
}

impl Limiter {
    pub(crate) fn select(policies:&[Policy])->Option<u32>{
        // Never infer a cluster from the index or number of cores.
        let p=policies.iter().min_by_key(|p|p.hw_max)?;
        let mut seen=0;
        for x in policies {
            if x.id>=16 || x.members==0 || x.members&seen!=0 || x.members&(1<<x.id)==0
                || x.hw_min<=0 || x.hw_max<=x.hw_min || x.frequencies.len()<2
                || x.frequencies[0]<x.hw_min || x.frequencies.last().is_none_or(|q|*q>x.hw_max)
                || !x.frequencies.windows(2).all(|q|q[0]<q[1]) || (x.id!=p.id && x.hw_max==p.hw_max) {return None;}
            seen|=x.members;
        }
        Some(p.id)
    }
    fn shape(policies:&[Policy])->u64 {
        policies.iter().fold(0u64,|h,p|h.rotate_left(11)^crate::daemon::energy_map::shape(p).rotate_left(p.id&63))
    }
    pub(crate) fn sample(&mut self, p:&Paths, input:&Input, policies:&[Policy]) {
        if input.sample.charging || input.sample.stat_power!="on" {self.lost(input.now,"charging");return;}
        let Some((stat,total))=Self::meters(p) else{self.lost(input.now,"sample_lost");return;};
        self.observe(stat,input,2,policies,total);
    }
    fn meters(p:&Paths)->Option<(Stat,i64)>{
        let bytes=read_small(&p.root.join("proc/pressure/cpu"),1024).ok()?;
        Some((read_stat(p)?,some_total(std::str::from_utf8(&bytes).ok()?)?))
    }
    pub(crate) fn interrupt(&mut self,now:i64){self.lost(now,"guard");}
    pub(crate) fn touch_edge(&mut self){self.spent=false;}
    pub(crate) fn stale(&self,id:u32,base:i64)->bool { self.last_policy!=Some(id) || self.last_normal!=base || !self.confirmed }

    pub(crate) fn lost(&mut self,now:i64,why:&'static str){
        if let Some(id)=self.selected.take(){
            let w=&mut self.windows[id as usize];let failed=!matches!(why,"trial_expired"|"touch"|"focus");
            w.stop(now,failed);self.retry=self.retry.max(w.retry_at);
            if self.confirmed {self.exited_count+=1;self.active_ms+=now.saturating_sub(self.started_at).clamp(0,PROBE_MS) as u64;}
            if matches!(why,"busy"|"pressure"){self.pressure_count+=1;}
            if why=="touch"{self.touch_count+=1;}
            if why=="external"{self.external_count+=1;}
            self.spent=true;
        }
        if let Some(i)=self.domain.take(){let w=&mut self.windows[i as usize];w.reset_samples();w.peak=None;}
        self.at=now;self.total_us=None;self.mode=0;self.proposed=false;self.confirmed=false;self.why=Some(why);
    }
    pub(crate) fn reject(&mut self,now:i64,why:&'static str){
        self.rejected_count+=1;self.lost(now,why);
    }
    pub(crate) fn submitted(&mut self,now:i64,ok:bool){
        self.started_count+=1;
        if ok {self.started_at=now;self.matched_count+=1;self.confirmed=true;self.proposed=false;}
    }
    pub(crate) fn remaining(&self,now:i64)->i64 {
        let Some(id)=self.selected else{return 0;};let w=self.windows[id as usize];
        if now<self.started_at || now<self.at {return 0;}
        w.deadline.saturating_sub(now).clamp(0,PROBE_MS)
    }
    pub(crate) fn unchanged(&self,policies:&[Policy],min:i64)->bool {
        self.selected.is_some_and(|id| self.confirmed && self.generation==Self::shape(policies)
            && self.windows[id as usize].min==min && Self::select(policies)==Some(id))
    }
    pub(crate) fn is_cooling(&self,now:i64)->bool {now<self.retry}
    pub(crate) fn active_pressure(&mut self,p:&Paths,now:i64)->bool{
        let Some(id)=self.selected else{return true;};let dt=now.saturating_sub(self.at);
        if dt<MIN_INTERVAL_MS{return dt<0;}
        if dt>MAX_INTERVAL_MS{return true;}
        let Some((stat,total))=Self::meters(p)else{return true;};
        let busy=self.stressed(&stat,total,dt,self.online,self.windows[id as usize].baseline);
        self.prev=stat;self.total_us=Some(total);self.at=now;busy
    }
    fn stressed(&self,stat:&Stat,total:i64,dt:i64,online:u32,baseline:u32)->bool {
        if online==0 || stat.iter().enumerate().any(|(i,v)|v.is_some()!=(online&(1<<i)!=0)) {return true;}
        let Some(peak)=load(&self.prev,stat,online,false) else{return true;};
        !matches!(self.total_us.and_then(|v|wait_pct(v,total,dt)),Some(0..=4)) || peak>=55 || (peak>=35 && peak>=baseline+15)
    }
    fn observe(&mut self,stat:Stat,input:&Input,mode:i32,policies:&[Policy],total:i64){
        let now=input.now;
        let Some(id)=Self::select(policies) else {self.lost(now,"domain");return;};
        let p=policies.iter().find(|p|p.id==id).unwrap();
        let online=policies.iter().fold(0,|m,x|m|x.members);
        if stat.iter().enumerate().any(|(i,x)| x.is_some()!=(online&(1<<i)!=0)) {self.lost(now,"sample_lost");return;}
        let generation=Self::shape(policies);
        let dt=now.saturating_sub(self.at);
        let same=self.domain==Some(id) && self.generation==generation && online==self.online && self.mode==mode && self.app==input.package
            && (MIN_INTERVAL_MS..=MAX_INTERVAL_MS).contains(&dt);
        let load=if same {load(&self.prev,&stat,online,false)} else {None};
        let queue=self.total_us.and_then(|x|wait_pct(x,total,dt));
        if !same {self.lost(now,"warmup");}
        if self.app!=input.package{self.spent=false;self.app.clone_from(&input.package);}
        self.at=now;self.generation=generation;self.mode=mode;self.domain=Some(id);self.online=online;
        self.total_us=Some(total);self.prev=stat;
        let w=&mut self.windows[id as usize];
        w.members=p.members;w.online=p.members;w.fingerprint=crate::daemon::energy_map::shape(p);w.peak=None;
        let Some(peak)=load else {if same {self.lost(now,"sample_lost");}return;};
        if !(0..5).contains(&input.sample.psi_pct) || !matches!(queue,Some(0..=4)) {self.lost(now,"pressure");return;}
        if w.deadline!=0 {
            if peak>=55 || (peak>=35 && peak>=w.baseline+15) {self.lost(now,"busy");return;}
            if now>=w.deadline {self.lost(now,"trial_expired");return;}
        } else {
            if peak>=LOW_PCT {
                // A new busy episode can rearm, but never in the same quiet span.
                self.spent=false;w.reset_samples();self.why=Some("busy");return;
            }
            if now<self.retry || now<w.retry_at {w.reset_samples();self.why=Some("backoff");return;}
            if w.base>0 {w.low_ms=(w.low_ms+dt).min(HOLD_MS);}
            self.why=Some("warmup");
        }
        w.peak=Some(peak);
    }
    pub(crate) fn target(&mut self,p:&Policy,base:i64,min:i64,cur:i64,live_max:i64)->Option<i64>{
        if self.domain!=Some(p.id){return None;}
        let i=p.id as usize;
        let w=self.windows.get_mut(i)?;
        if w.members!=p.members || w.online!=p.members || w.fingerprint!=crate::daemon::energy_map::shape(p){self.lost(self.at,"topology");return None;}
        if w.deadline!=0 {
            if w.base!=base || w.min!=min || self.at>=w.deadline || live_max!=w.target || !(min..=live_max).contains(&cur) {
                self.lost(self.at,"external");return None;
            }
            self.confirmed=true;return Some(w.target);
        }
        if self.spent {self.why=Some("spent");return None;}
        if self.at<self.retry || self.at<w.retry_at {return None;}
        if base<=0 || live_max!=base {w.reset_samples();self.why=Some("readback");return None;}
        if w.base!=base || w.min!=min {w.reset_samples();w.base=base;w.min=min;}
        let peak=w.peak.take()?;
        let next=match step(p,base,min,cur){
            Ok(n) if cur>n && cur<=base && p.frequencies.contains(&cur)=>n,
            result=>{w.high_samples=0;self.why=Some(result.err().unwrap_or("frequency"));return None;}
        };
        w.high_samples=(w.high_samples+1).min(2);
        if w.low_ms<HOLD_MS || w.high_samples<2{return None;}
        w.target=next;w.baseline=peak;w.deadline=self.at.saturating_add(PROBE_MS);
        self.started_at=self.at;self.selected=Some(p.id);self.proposed=true;
        self.last_policy=Some(p.id);self.last_normal=base;self.last_trial=next;
        Some(next)
    }

    // One classification per completed frame, not per domain. No foreground names.
    pub(crate) fn counters(&mut self,out:&mut String) {
        let slot=if self.confirmed {0} else {match self.why.unwrap_or("off") {
            "warmup"|"frequency"=>1,"pressure"|"busy"=>2,"guard"|"charging"|"touch"|"focus"|"off"=>3,
            "domain"|"model"|"no_step"|"floor"=>4,"unowned"|"external"|"readback"=>5,
            "spent"|"backoff"|"trial_expired"=>6,_=>7,
        }};
        self.observations[slot]=self.observations[slot].saturating_add(1);
        let start=out.len();
        let [a,b,c,d,e,f,g,h]=self.observations;
        let _=writeln!(out,"dc_observe={a},{b},{c},{d},{e},{f},{g},{h}");
        if self.started_count>0 || self.rejected_count>0 {
           let _=writeln!(out,"dc_counts={},{},{},{},{},{},{},{},{},{},{}",self.started_count,self.matched_count,self.exited_count,self.rejected_count,self.pressure_count,self.touch_count,self.external_count,self.active_ms,self.last_policy.unwrap_or(16),self.last_normal,self.last_trial);
        }
        if out.len()>8191 {out.truncate(start);}
    }
    pub(crate) fn status(&self, out: &mut String) {
        // sf-events observes frequency events, not reliable hardware cycle counts.
        let src = match self.mode {
            1 => "cluster",
            2 => "busiest",
            3 => "busiest_fallback",
            _ => "none",
        };
        let why = if self.confirmed {
            "matched"
        } else if self.proposed {
            "proposed"
        } else {
            self.why.unwrap_or("off")
        };
        let _ = writeln!(
            out,
            "lim={}\nlmsrc={src}\nlmwhy={why}",
            u8::from(self.confirmed)
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cluster_vs_busiest_excludes_iowait_and_guest() {
        let a = parse("cpu0 40 0 0 50 10\ncpu1 10 0 0 90").unwrap();
        let b = parse("cpu0 80 0 0 90 30 0 0 0 40\ncpu1 10 0 0 190").unwrap();
        assert_eq!(load(&a, &b, 3, true), Some(20));
        assert_eq!(load(&a, &b, 3, false), Some(40));
        assert_eq!(load(&a, &b, 7, true), None);
        assert_eq!(load(&b, &a, 3, false), None);
    }

    fn policy() -> Policy {
        Policy {
            id: 0,
            members: 1,
            tier: 0,
            hw_min: 500_000,
            hw_max: 2_000_000,
            frequencies: vec![500_000, 1_700_000, 1_800_000, 2_000_000],
            opps: String::new(),
            boost: vec![],
        }
    }

    #[test]
    fn sustained_low_load_one_step_then_withdraw() {
        let p = policy();
        let mut l = Limiter::default();
        for (i, busy) in [10usize, 20, 30, 40, 50, 140].into_iter().enumerate() {
            let mut input = Input {
                now: i as i64 * 1000,
                ..Input::default()
            };
            let stat = parse(&format!("cpu0 {busy} 0 0 {}", (i + 1) * 100 - busy)).unwrap();
            input.sample.psi_pct = 0;
            l.observe(stat, &input, 3, std::slice::from_ref(&p), 0);
            let cur = if i < 4 { 2_000_000 } else { 1_800_000 };
            assert_eq!(
                l.target(&p, 2_000_000, p.hw_min, cur, cur),
                (3..=4).contains(&i).then_some(1_800_000)
            );
        }
        assert_eq!(l.windows[0].retry_at, 35_000);
        l.lost(6000, "sample_lost");
        assert_eq!(l.windows[0].retry_at, 35_000);
        assert_eq!(step(&p, 2_000_000, 1_800_000, 2_000_000), Err("floor"));
        assert_eq!(step(&p, 2_000_000, p.hw_min, 1_700_000), Err("frequency"));
        assert_eq!(step(&p, 1_700_000, p.hw_min, 1_700_000), Err("no_step"));
    }

    #[test]
    fn short_wait_never_uses_full_or_fsm() {
        assert_eq!(some_total("some avg10=0.00\nfull total=100"), None);
        assert_eq!(wait_pct(10, 17510, 350), Some(5));
        assert_eq!(wait_pct(10, 9, 350), None);
        assert_eq!(wait_pct(0, 500000, 350), None);
    }

    #[test]
    fn cluster_peak_veto_and_fresh_base_after_expiry() {
        let mut p=policy();p.members=7;
        let mut l=Limiter::default();let mut x=Input::default();x.sample.psi_pct=0;
        for i in 1..=20 {
            x.now=i*350;
            let stat=parse(&format!("cpu0 {} 0 0 {}\ncpu1 0 0 0 {}",10*i,90*i,100*i)).unwrap();
            l.observe(stat,&x,1,std::slice::from_ref(&p),0);
            assert!(l.target(&p,p.hw_max,p.hw_min,p.hw_max,p.hw_max).is_none());
        }
        assert_eq!(l.domain,None);
    }
    #[test]
    fn different_numbers_one_step_never_renew_or_staircase(){
        let mut p=policy(); p.id=4;p.members=1<<4;
        p.frequencies=vec![500000,1260000,1630000,1720000,2000000];
        let mut big=policy();big.hw_max=3000000;big.frequencies.push(3000000);
        let policies=[big,p.clone()];let mut x=Input::default();x.sample.psi_pct=0;
        let mut l=Limiter::default();let mut leases=0;
        for i in 0..=170 {
            x.now=1000+i*350;
            let stat=parse(&format!("cpu0 {} 0 0 {}\ncpu4 {} 0 0 {}",5*i,95*i,5*i,95*i)).unwrap();
            l.observe(stat,&x,2,&policies,i*50);
            assert!(l.target(&policies[0],3000000,500000,3000000,3000000).is_none());
            let live=if (10..=12).contains(&i){1720000}else{2000000};
            if let Some(v)=l.target(&p,2000000,500000,live,live){
                assert_eq!(v,1720000);assert!((9..=12).contains(&i));
                if l.proposed {l.submitted(x.now,true);leases+=1;}
            }
            if i==9 {assert_eq!(l.remaining(x.now+1199),1);assert_eq!(l.remaining(x.now+1200),0);}
        }
        assert_eq!(leases,1);assert!(l.spent);assert_eq!(l.selected,None);
        let mut tie=p.clone();tie.id=5;tie.members=32;
        assert_eq!(Limiter::select(&[p.clone(),tie]),None);
        p.frequencies[3]=1719999;
        assert_eq!(step(&p,2000000,500000,2000000),Err("no_step"));
        p.frequencies[3]=1720000;p.boost.push(1720000);
        assert!(step(&p,2000000,500000,2000000).is_err());
    }

}
