// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0
//! Post-action, fixed-size diagnostics. Nothing in this file returns a cap,
//! grants a lease, adjusts the event deadline or records foreground identity.
use super::{energy_map::{self,EnergyMap},receipt::Cpu,Input,Paths,Policy};
use crate::limiter::{QuietLoad,wait_pct};
use std::fmt::Write;

#[derive(Clone,Copy,Debug,PartialEq,Eq)]
#[repr(usize)]
pub(super) enum Block {
    Ready, Protected, Recovery, Conflict, Submitted, Stale, Thermal, Pressure,
    Unowned, Floor, Table, Low, First, Residence, Busy, NoModel, ModelRisk, Wide, Changed, Unauthorized, Random, Trial, Disabled,
}
const N:usize=23;
const LABELS:[&str;N]=["ready","protected","recovery","conflict","submitted","stale","thermal","pressure",
    "unowned","floor","table","low","warmup","residence","busy","no_model","model_risk","wide","changed","unauthorized","random","trial","disabled"];
#[derive(Debug,Default)]
struct Counts([u64;N]);
impl Counts {
    fn hit(&mut self,why:Block){let x=&mut self.0[why as usize];*x=x.saturating_add(1);}
    fn list(&self,out:&mut String,name:&str){
        for (key,v) in LABELS.iter().zip(self.0){if v!=0{let _=writeln!(out,"{name}_{key}={v}");}}
    }
}
#[derive(Clone,Copy,Default,Debug,PartialEq,Eq)]
struct Key { id:u32, members:u32, shape:u64, floor:i64, base:i64, next:i64 }
#[derive(Default)]
struct Residence {at:i64, ticks:Vec<u64>}
fn ticks(raw:&str,p:&Policy)->Option<Vec<u64>> {
    if !raw.ends_with('\n') || p.frequencies.is_empty() || p.frequencies.len()>64 {return None;}
    let mut rows=vec![0;p.frequencies.len()];let mut seen=0u64;
    for l in raw.lines(){
        let mut it=l.split_ascii_whitespace();
        let freq=it.next()?.parse::<i64>().ok()?;
        let i=p.frequencies.binary_search(&freq).ok()?;
        if (seen>>i)&1!=0 {return None;}
        rows[i]=it.next()?.parse().ok()?;
        if it.next().is_some(){return None;}
        seen|=1<<i;
    }
    (seen.count_ones() as usize==rows.len()).then_some(rows)
}
fn share(prev:&[u64],curr:&[u64],table:&[i64],next:i64,dt:i64,hz:i64)->Option<u32>{
    if !(2000..=4000).contains(&dt) || !(10..=10000).contains(&hz) || prev.len()!=curr.len() || table.len()!=curr.len(){return None;}
    let (mut high,mut sum)=(0u64,0u64);
    for ((a,b),k) in prev.iter().zip(curr).zip(table){
        let d=b.checked_sub(*a)?;sum=sum.checked_add(d)?;
        if *k>next {high=high.checked_add(d)?;}
    }
    let expected=(dt*hz/1000) as u64;
    if sum.abs_diff(expected)>expected/5 || sum==0{return None;}
    Some((high*1000/sum) as u32)
}
impl Residence {
    fn update(&mut self,paths:&Paths,p:&Policy,k:Key,now:i64)->Result<Option<u32>,Block>{
        let dt=now.saturating_sub(self.at);
        if self.at>0 && (1..2000).contains(&dt){return Ok(None);}
        let dir=paths.cpus().join(format!("cpufreq/policy{}/stats",p.id));
        if !energy_map::strict_dir(&dir){return Err(Block::Residence);}
        let b=crate::read_small(&dir.join("time_in_state"),4096).map_err(|_|Block::Residence)?;
        let current=ticks(std::str::from_utf8(&b).map_err(|_|Block::Residence)?,p).ok_or(Block::Residence)?;
        // SAFETY: sysconf has no pointer arguments. CPUFreq exports USER_HZ.
        let hz=unsafe{libc::sysconf(libc::_SC_CLK_TCK)};
        let value=share(&self.ticks,&current,&p.frequencies,k.next,dt,hz);
        let first=self.at==0;self.at=now;self.ticks=current;
        if first {Ok(None)}else{value.map(Some).ok_or(Block::Residence)}
    }
}
#[derive(Default)]
struct Span {
    key:Key, all:u32, start:i64, since:i64, last:i64, checked:i64,
    pressure:i64, peak:u32, smooth:u32, samples:u32, high:u32,
    residence:Residence, quiet:QuietLoad, previous:Option<Block>,evidence:Option<(i64,i64)>,
}
#[derive(Default,Clone,Copy)]
struct Totals { samples:u64, normal_ms:u64, wide_ms:u64, rebounds:u64 }
#[derive(Default)]
pub(super) struct Audit {
    pace:Counts, preview:Counts, last:Option<Block>, active:Option<Box<Span>>,
    domains:[Totals;16], published:i64, retry:i64, cursor:usize,
    scanned:u64, aided:u64,
}

fn select(p:&Policy,row:&Cpu,held:u32)->Result<Key,Block>{
    let id=p.id;
    if id>=16 || row.state.id!=id || p.members==0 || p.members & !0xffff!=0{return Err(Block::Table);}
    if held&(1<<id)==0 || row.result!="matched" || row.state.max_khz!=Some(row.goal){return Err(Block::Unowned);}
    let base=row.goal;
    let floor=row.state.min_khz.ok_or(Block::Floor)?;
    let next=p.snap(base.saturating_sub(1)).filter(|v|*v<base).ok_or(Block::Table)?;
    if floor<p.hw_min || p.hw_min<=0 || next<=floor{return Err(Block::Floor);}
    if base>p.hw_max || !p.frequencies.contains(&base) || p.boost.contains(&base) || p.boost.contains(&next){return Err(Block::Table);}
    if !row.state.cur_khz.is_some_and(|cur|cur>=floor && cur<=base && p.frequencies.contains(&cur)){return Err(Block::Stale);}
    Ok(Key{id,members:p.members,shape:energy_map::shape(p),floor,base,next})
}
impl Span {
    fn sample(&mut self,p:&Paths,x:&Input,pol:&Policy,map:&EnergyMap)->Result<Option<Block>,Block>{
        let now=x.now;let k=self.key;
        if self.last>0 && !(1..=1500).contains(&now.saturating_sub(self.last)){return Err(Block::Changed);}
        self.last=now;
        let total=x.sample.psi_total_us.filter(|n|*n>=0).ok_or(Block::Stale)?;
        if self.checked>0 && total<self.pressure{return Err(Block::Stale);}
        if self.checked>0 && now-self.checked<500 {return Ok(None);}
        let dt=now-self.checked;
        let first=self.checked==0;let old=self.pressure;self.pressure=total;self.checked=now;
        let load=self.quiet.check(p,now,self.all);
        if !first {
            if load.is_err(){return Err(Block::Stale);}
            let peak=self.quiet.peak(self.all).ok_or(Block::Stale)?;
            if peak>=30 || wait_pct(old,total,dt).is_none_or(|n|n>=5){return Err(Block::Busy);}
            let local=self.quiet.peak(k.members).ok_or(Block::Stale)?;
            self.smooth=if self.samples==0{local}else{(self.smooth*3+local).div_ceil(4)};
            self.samples+=1;
            // Leave 15 percentage points of headroom even after moving down.
            // Demand is a veto only: never turn a utilization sample into kHz.
            self.peak=self.peak.max(local.max(self.smooth));
            if (self.peak as i64+15)*k.base > 70*k.next {return Err(Block::Busy);}
        }else if load!=Err("warmup") {return Err(Block::Stale);}
        let Some(high)=self.residence.update(p,pol,k,now)? else {return Ok(None)};
        self.high=high;
        if high<150 {return Err(Block::Low);}
        if self.samples<4 || now-self.start<3000{return Ok(Some(Block::First));}
        let model=map.assess(k.id,k.base,k.next);
        self.evidence=map.comparison(k.id,k.base,k.next);
        if model.is_none(){return Err(Block::NoModel);}
        let Some((perf,cost))=self.evidence else {return Ok(Some(Block::ModelRisk))};
        if perf<0 || cost<300 {return Ok(Some(Block::ModelRisk));}
        if 10*k.next<9*k.base{return Ok(Some(Block::Wide));}
        if model!=Some(true){return Ok(Some(Block::ModelRisk));}
        Ok(Some(Block::Ready))
    }
}
impl Audit {
    pub(super) fn pace(&mut self,why:Block){self.pace.hit(why);}
    pub(super) fn skipped(&mut self){self.aided=self.aided.saturating_add(1);}
    pub(super) fn boundary(&mut self){self.active=None;self.last=None;self.retry=0;self.cursor=0;}
    fn stop(&mut self,why:Block,now:i64){
        if let Some(s)=self.active.take(){
            self.cursor=(s.key.id as usize+1)%16;
            if matches!(s.previous,Some(Block::Ready|Block::Wide)) && matches!(why,Block::Pressure|Block::Busy){
                let t=&mut self.domains[s.key.id as usize];t.rebounds=t.rebounds.saturating_add(1);
            }
        }
        self.preview.hit(why);self.last=Some(why);
        if matches!(why,Block::Residence|Block::NoModel|Block::Stale|Block::Busy|Block::Low){self.retry=now.saturating_add(3000);}
    }
    #[allow(clippy::too_many_arguments)]
    pub(super) fn observe(&mut self,paths:&Paths,x:&Input,policies:&[Policy],rows:&[Cpu],held:u32,gate:Option<Block>,map:&EnergyMap){
        let now=x.now;let s=&x.sample;
        if let Some(stop)=gate {self.stop(stop,now);return;}
        if now<=0 || s.power_mw<=0 || s.psi_total_us.is_none() || s.psi_pct<0 || s.avg10x100<0 {self.stop(Block::Stale,now);return;}
        if !(1000..65000).contains(&s.temperature_milli) || s.skin_c>=40 || s.thermal_steps!=0 || s.battery_cut!=0 {self.stop(Block::Thermal,now);return;}
        if s.psi_pct>=5 || s.avg10x100>=500 || s.stall>=50 || s.peak>=55 || s.wait>0 || s.relief_mask!=0 || s.psi_steps!=0 || s.adpf>0 {self.stop(Block::Pressure,now);return;}
        if (1..=3000).contains(&self.retry.saturating_sub(now)){return;}
        self.retry=0;
        if policies.is_empty() || policies.len()!=rows.len() {self.stop(Block::Table,now);return;}
        let mut all=0;let mut choice=None;let mut reason=Block::Unowned;
        let seek=self.active.as_ref().map_or(self.cursor,|t|t.key.id as usize);
        let mut best=17;
        for (p,r) in policies.iter().zip(rows){
            if p.members==0 || all&p.members!=0 || p.members & !0xffff!=0 || p.id>=16 || p.id!=r.state.id {self.stop(Block::Table,now);return;}
            all|=p.members;
            let key=match select(p,r,held){
                Ok(key)=>key,Err(e)=>{if e!=Block::Unowned{reason=e;}continue;}
            };
            if self.active.is_none() && r.state.cur_khz!=Some(key.base) {reason=Block::Low;continue;}
            let distance=(p.id as usize+16-seek)%16;
            if distance<best {choice=Some((p,key));best=distance;}
        }
        let Some((p,key))=choice else {self.stop(reason,now);return;};
        if let Some(t)=self.active.as_ref(){
            if t.key!=key || t.all!=all || now-t.start>15000 {self.stop(Block::Changed,now);return;}
        }
        let span=self.active.get_or_insert_with(||Box::new(Span{key,all,start:now,..Default::default()}));
        let before=span.checked;
        let answer=span.sample(paths,x,p,map);
        if span.checked!=before {self.scanned=self.scanned.saturating_add(1);}
        match answer {
            Err(e)=>self.stop(e,now),
            Ok(None)=>{if span.previous.is_none(){self.last=Some(Block::First);}},
            Ok(Some(which))=>{
                self.last=Some(which);self.preview.hit(which);
                let t=&mut self.domains[key.id as usize];t.samples=t.samples.saturating_add(1);
                let dt=now.saturating_sub(span.since);
                if span.previous==Some(which) && (2000..=4000).contains(&dt){
                    if which==Block::Ready {t.normal_ms=t.normal_ms.saturating_add(dt as u64);}
                    if which==Block::Wide {t.wide_ms=t.wide_ms.saturating_add(dt as u64);}
                }
                span.since=now;span.previous=Some(which);
            }
        }
    }


    #[cfg(test)]
    pub(super) fn test_record(&self)->String{self.render(10,20,30)}
    fn render(&self, now:i64, owner:u32, stamp:u64)->String{
        let mut out=format!("audit_owner={owner},{stamp}\naudit_ms={now}\naudit_reason={}\naudit_load_reads={}\naudit_sampling_saved={}\n",
            self.last.map_or("none",|v|LABELS[v as usize]),self.scanned,self.aided);
        self.pace.list(&mut out,"pace");self.preview.list(&mut out,"audit");
        if let Some(s)=&self.active {
            let k=s.key;
            if let Some((perf,cost))=s.evidence{let _=writeln!(out,"audit_model_bp={perf},{cost}");}
            let _=writeln!(out,"audit_current={},{},{},{},{},{},{}",k.id,k.base,k.next,k.floor,s.peak,s.high,s.samples);
        }
        for (id,t) in self.domains.iter().enumerate(){
            if t.samples>0 {let _=writeln!(out,"audit_axis_{id}={},{},{},{}",t.samples,t.normal_ms,t.wide_ms,t.rebounds);}
        }
        out
    }
    pub(super) fn publish(&mut self,p:&Paths,now:i64){
        if now<=0 || (self.published>0 && (0..15000).contains(&now.saturating_sub(self.published))){return;}
        self.published=now;
        let text=self.render(now,std::process::id(),crate::stamp(&p.lock()));
        if text.len()<=4096 {let _=crate::lifecycle::write_atomic(&p.runtime,"eco.frame",text.as_bytes());}
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn residence_is_not_load_and_incomplete_tables_are_not_estimates(){
        let p=Policy{id:0,members:1,tier:0,hw_min:300000,hw_max:1800000,frequencies:vec![300000,1200000,1800000],boost:vec![],opps:String::new()};
        let a=ticks("1800000 0\n1200000 20\n300000 1\n",&p).unwrap();
        let b=ticks("300000 81\n1200000 100\n1800000 40\n",&p).unwrap();
        assert_eq!(share(&a,&b,&p.frequencies,1200000,2000,100),Some(200));
        for bad in ["300000 1\n1200000 20\n", "300000 0\n1200000 0\n1200000 0\n", "300000 0\n1200000 0\n1800000 2", "300000 1\n1200000 20\n1900000 1\n"]{assert!(ticks(bad,&p).is_none());}
        assert_eq!(share(&b,&a,&p.frequencies,1200000,2000,100),None);
        assert_eq!(share(&a,&b,&p.frequencies,1200000,4000,100),None);
        assert_eq!(share(&a,&b,&p.frequencies,1200000,2000,0),None);
    }
}
