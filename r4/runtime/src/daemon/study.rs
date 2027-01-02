// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0
//! Session-only comparison. No control output, task identity or new sampling.
//! Adjacent observations are correlations, not a measurement of saved energy.
use super::{energy_map::EnergyMap,receipt::Cpu,Input,Policy};
use std::fmt::Write;

#[derive(Default,Clone,Copy,PartialEq,Eq)]
struct Context {
    shape:u64, knee:i64, base:i64, next:i64, floor:i64, gpu:i64, generation:i64,
}
#[derive(Default,Clone,Copy)]
struct Sample {
    at:i64, freq:i64, mw:i64, temp:i32, voltage:i64, psi:i32,
    load:i32, render:i32, siblings:[i64;16],
}
impl Sample {
    fn comparable(&self,r:&Self)->bool {
        self.temp.abs_diff(r.temp)<=1500 && self.voltage.abs_diff(r.voltage)<=50000
            && self.psi.abs_diff(r.psi)<=100 && self.siblings==r.siblings
            && near(self.load,r.load,5) && near(self.render,r.render,6)
    }
}
fn near(a:i32,b:i32,t:u32)->bool {
    (a==-1 && b==-1) || ((0..=100).contains(&a) && (0..=100).contains(&b) && a.abs_diff(b)<=t)
}
#[derive(Default,Clone,Copy)]
struct Bin { ms:u64, area:u64 }
#[derive(Default,Clone,Copy)]
struct Axis {
    ctx:Context, first:Sample, last:Sample, bins:[Bin;2],
    above_ms:u64, valid_ms:u64, above_area:u64, total_area:u64, compared:u64, low_sum:u64, high_sum:u64, rejected:u64,
}
impl Axis {
    fn cut(&mut self){self.last=Sample::default();self.bins=[Bin::default();2];}
    fn observe(&mut self,ctx:Context,x:Sample){
        if self.ctx!=ctx { *self=Self{ctx,..Default::default()}; }
        let dt=x.at.saturating_sub(self.last.at);
        if self.last.at<=0 || !(100..=1500).contains(&dt) || x.at.saturating_sub(self.first.at)>60_000
            || !self.first.comparable(&x) || !self.last.comparable(&x) {
            self.cut();self.first=x;self.last=x;return;
        }
        let prev=std::mem::replace(&mut self.last,x);
        // Don't assign a transition to either frequency. Require stable endpoints.
        if prev.freq!=x.freq {
            if ![ctx.next,ctx.base].contains(&x.freq) {self.cut();}
            return;
        }
        // Keep exposure separate from matched comparisons. These are whole-
        // phone raw branch integrals while a domain is observed in a band,
        // never per-domain energy, never additive across domains.
        let area=((x.mw+prev.mw)*dt) as u64;
        self.total_area=self.total_area.saturating_add(area);
        if x.freq>ctx.knee {self.above_area=self.above_area.saturating_add(area);}
        self.valid_ms=self.valid_ms.saturating_add(dt as u64);
        if x.freq>ctx.knee {self.above_ms=self.above_ms.saturating_add(dt as u64);}
        if x.freq!=ctx.next && x.freq!=ctx.base {self.cut();return;}
        let bin=&mut self.bins[usize::from(x.freq==ctx.base)];
        bin.ms+=dt as u64;
        bin.area+=area;
        if self.bins.iter().any(|b|b.ms<4000){return;}
        let [a,b]=self.bins;
        // Unknown utilization in fixed mode is not evidence of a matched task.
        if x.load<0 || x.render<0 || a.ms.max(b.ms)>a.ms.min(b.ms)*2 {
            self.rejected=self.rejected.saturating_add(1);
        }else{
            self.compared=self.compared.saturating_add(1);
            self.low_sum=self.low_sum.saturating_add(a.area/(2*a.ms));
            self.high_sum=self.high_sum.saturating_add(b.area/(2*b.ms));
        }
        self.cut();
    }
}
#[derive(Default)]
pub(super) struct Study { axes:[Axis;16], valid:u16 }
impl Study {
    pub(super) fn boundary(&mut self){ self.valid=0;self.axes.fill(Axis::default()); }
    pub(super) fn observe(&mut self,x:&Input,map:&EnergyMap,ps:&[Policy],rows:&[Cpu],gpu:i64,ok:bool){
        let s=&x.sample;
        let mw=s.daily_mw.unwrap_or(0);let voltage=s.pack_uv.unwrap_or(0);
        if !ok || x.now<=0 || s.charging || x.screen!=Some(true) || !x.confirmed || s.stat_power!="on" || gpu<=0
            || !(1..=120000).contains(&mw) || !(2_500_000..=10_000_000).contains(&voltage)
            || !(1000..65000).contains(&s.temperature_milli) || s.psi_pct<0 || !(0..500).contains(&s.avg10x100)
            || s.psi_steps!=0 || s.thermal_steps!=0 || s.battery_cut!=0 || s.wait>0 || s.relief_mask!=0
            || s.adpf>0 || s.gpu_busy>=80 || s.peak>=55 || ps.len()!=rows.len() || ps.is_empty() || ps.len()>16 {
            self.pause();return;
        }
        let mut siblings=[0;16];let mut members=0;
        for (p,r) in ps.iter().zip(rows){
            let id=p.id as usize;let f=r.state.cur_khz.unwrap_or(0);
            if id>=16 || siblings[id]!=0 || p.members==0 || members&p.members!=0 || p.id!=r.state.id || r.result!="matched"
                || r.state.max_khz!=Some(r.goal) || f<=0 || f>r.goal || !p.frequencies.contains(&f) || p.boost.contains(&f)
                || !r.state.min_khz.is_some_and(|lo|lo>=p.hw_min && lo<=f) {self.pause();return;}
            siblings[id]=f;members|=p.members;
        }
        let mut valid=0;
        for (p,r) in ps.iter().zip(rows){
            let id=p.id as usize;
            let Some((knee,shape,generation))=map.study_point(p.id) else {continue};
            let Some(next)=p.snap(r.goal-1).filter(|n|*n<r.goal && *n>=r.state.min_khz.unwrap_or_default() && !p.boost.contains(n)) else {continue};
            let ctx=Context{shape,knee,generation,base:r.goal,next,floor:r.state.min_khz.unwrap_or_default(),gpu};
            let mut row=Sample{at:x.now,freq:siblings[id],mw,voltage,temp:s.temperature_milli,psi:s.avg10x100,load:s.cpu_busy,render:s.gpu_busy,siblings};
            row.siblings[id]=0;
            self.axes[id].observe(ctx,row);valid|=1<<id;
        }
        let mut gone=self.valid & !valid;
        while gone!=0 {let id=gone.trailing_zeros() as usize;self.axes[id]=Axis::default();gone&=gone-1;}
        self.valid=valid;
    }
    fn pause(&mut self){
        if self.valid!=0 {self.boundary();}
    }
    // Append only compact numeric aggregates to an existing private status
    // publication. No extra file, no app labels, no public API keys.
    pub(super) fn render(&self,s:&mut String){
        if self.valid==0 {return;}
        for (id,a) in self.axes.iter().enumerate(){
            if self.valid&(1<<id)==0 {continue;}
            let n=a.compared.max(1);
            let start=s.len();
            let _=writeln!(s,"study_{id}={},{},{},{},{},{},{},{},{},{},{}",a.ctx.knee,a.ctx.base,a.ctx.next,
                a.valid_ms,a.above_ms,a.compared,a.low_sum/n,a.high_sum/n,a.rejected,a.total_area/2000,a.above_area/2000);
            if s.len()>8191 {s.truncate(start);break;}
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    const C:Context=Context{shape:1,knee:1700,base:1800,next:1600,floor:500,gpu:600,generation:11};
    fn feed(a:&mut Axis,at:i64,f:i64,load:i32){
        a.observe(C,Sample{at,freq:f,mw:if f==1800 {2000}else{1700},load,render:10,..Default::default()});
    }
    #[test]
    fn compare_only_matched_non_overlapping_windows(){
        let mut a=Axis::default();
        for i in 1..=10{feed(&mut a,i*1000,if i<=5{1800}else{1600},20);}
        assert_eq!((a.valid_ms,a.above_ms,a.compared,a.low_sum,a.high_sum),(8000,4000,1,1700,2000));
        for i in 11..=20{feed(&mut a,i*1000,if i<=15{1800}else{1600},-1);}
        assert_eq!((a.compared,a.rejected),(1,1));
        a.observe(Context{generation:12,..C},Sample{at:21000,..Default::default()});
        assert_eq!((a.valid_ms,a.compared),(0,0));
    }
    #[test]
    fn fixed_mode_integrates_but_does_not_invent_load_or_cross_gaps(){
        let mut a=Axis::default();
        for i in 1..=10 {feed(&mut a,i*1000,if i<=5 {1800}else{1600},-1);}
        assert_eq!((a.valid_ms,a.above_ms,a.rejected,a.compared),(8000,4000,1,0));
        assert_eq!((a.total_area/2000,a.above_area/2000),(14800,8000));
        feed(&mut a,20000,1800,10);feed(&mut a,20500,1600,10);
        assert_eq!(a.total_area/2000,14800);
    }
    #[test]
    fn boundary_and_sibling_changes_break_a_pair(){
        let mut s=Study::default();let a=&mut s.axes[0];
        for i in 1..=5{feed(a,i*1000,1800,10);}
        for i in 6..=10{let mut row=Sample{at:i*1000,load:10,render:10,freq:1600,mw:1400,..Default::default()};row.siblings[1]=400;a.observe(C,row);}
        assert_eq!(a.compared,0);feed(a,3000,1800,10);assert_eq!(a.bins[0].ms,0);
        s.valid=1;let mut data=String::new();s.render(&mut data);assert!(data.contains("study_0=1700"));
        s.boundary();data.clear();s.render(&mut data);assert!(data.is_empty());assert_eq!(s.axes[0].valid_ms,0);
    }
}
