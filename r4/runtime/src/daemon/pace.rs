// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0
//! Extend one *wait*, never reuse a window to authorize work. An intermediate
//! checkpoint may veto the extension but cannot run policy or publish a frame.
use super::{Daemon, Input, Mode, Paths};
use sf_foreground::Observer;
use super::audit::Block;
// Only a proof that there is no physically possible in-budget second step.
// No positive permission comes from this predicate.
pub(super) fn wide_only(p:&super::Policy,base:i64)->bool{
    base>p.hw_min && p.hw_min>0 && base<=p.hw_max && !p.boost.contains(&base)
        && p.frequencies.contains(&base) && p.snap(base-1).is_some_and(|n|n>=p.hw_min && 100*n<86*base)
}

pub(crate) const EXTRA:i32=300;
#[derive(Default)]
pub(super) struct Pace {
    at:i64, stable:u8, ready:bool,
    previous:[(i64,i64);16],
    gpu:i64,
    accepted:u64, vetoed:u64,
}
impl Pace {
    pub(super) fn reset(&mut self){self.ready=false;self.at=0;self.stable=0;}
    pub(super) fn record(&mut self,at:i64,cpu:[(i64,i64);16],gpu:i64,ok:bool){
        if !ok || at<=0 {self.reset();return;}
        let same=self.at>0 && (1..=1200).contains(&at.saturating_sub(self.at))
            && self.previous==cpu && self.gpu==gpu;
        self.stable=if same {self.stable.saturating_add(1)} else {1};
        self.ready=self.stable>=4;
        self.previous=cpu;self.gpu=gpu;self.at=at;
    }
    pub(super) fn counts(&self)->(u64,u64){(self.accepted,self.vetoed)}
}
impl Daemon {
    #[cfg(test)]
    pub(super) fn pace_allowed(&self,input:&Input,age:i64)->bool {
        self.eff.eligible && self.pace_reason(input,age)==Block::Ready
    }
    pub(super) fn pace_reason(&self,input:&Input,age:i64)->Block {
        let s=&input.sample;
        if self.cfg.fields.get("PROBE_CADENCE")!=Some("1") || input.frame.mode!=Mode::Global || input.frame.ai!=[0;3]
            || input.package.as_deref().is_none_or(|app|self.cfg.has_app_mode(app)
                || matches!(app,"com.tencent.mm"|"com.eg.android.AlipayGphone")){return Block::Protected;}
        if self.cfg.enabled("GPU_BOOST_OFF") || self.active_trial()
            || self.cfg.cpumax_random_drop_pct!=0 && (self.cfg.cpumax_random_evidence!=super::RandomEvidence::TimerOnly
                || !self.plans.iter().all(|p|p.clear_for_wait(input.now))){return Block::Conflict;}
        if !(0..=100).contains(&age) || s.power_mw<=0 || !s.measured_ms.is_some_and(|t|t>0 &&
            (0..=6000).contains(&crate::service::elapsed_ms().saturating_sub(t))){return Block::Stale;}
        if !(1_000..65_000).contains(&s.temperature_milli) || s.temperature_milli >= (self.cfg.fields.number("TH_HIGH",35,110,75)-5)*1000
            || s.thermal_steps!=0 || s.battery_cut!=0 || s.skin_c>=40 {return Block::Thermal;}
        if s.delta!=0 || s.psi_steps>0 || !(0..=10).contains(&s.psi_pct) || !(0..=1000).contains(&s.avg10x100)
            || s.adpf>0 {return Block::Pressure;}
        Block::Ready
    }
    pub(crate) fn can_checkpoint(&self)->bool {self.eff.pace.ready}
    pub(crate) fn cancel_pace(&mut self){self.eff.pace.reset();}
    pub(crate) fn defer_window(&mut self,p:&Paths,observer:&Observer,now:i64)->bool {
        let allowed=self.eff.pace.ready && (self.eff.eligible || self.eff.only_wait)
            && (300..=480).contains(&now.saturating_sub(self.eff.pace.at))
            && self.scene==super::Scene::Normal && !self.retry_handoff && !self.game_pending
            && !self.active_trial() && !self.sleeping() && self.permitted(p)
            && self.session.as_deref().is_some_and(|app|observer.checkpoint_lit(&p.root,app,now,
                |pkg| self.cfg.is_game(pkg) || self.cfg.has_app_mode(pkg)))
            && sf_sensors::charging_now(&p.root)==Some(false)
            && self.eff.pace.previous.iter().enumerate().all(|(id,&(lo,hi))|{
                hi==0 || self.e.cpu_bounds_match(id as u32,lo,hi)
            });
        let pace=&mut self.eff.pace;
        if allowed {pace.ready=false;pace.accepted=pace.accepted.saturating_add(1);} else {
            pace.vetoed=pace.vetoed.saturating_add(1);pace.reset();
        }
        allowed
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn four_complete_receipts_and_no_time_or_bound_edges(){
        let mut s=Pace::default();let mut cpus=[(0,0);16];cpus[0]=(300000,1800000);
        for i in 1..=4 {s.record(i*350,cpus,600000000,true);assert_eq!(s.ready,i==4);}
        cpus[0].0=633600;s.record(1750,cpus,600000000,true);assert!(!s.ready);
        for i in 6..=8 {s.record(i*350,cpus,600000000,true);}
        assert!(s.ready);s.record(3200,cpus,400000000,true);assert!(!s.ready);
        s.record(3200,cpus,400000000,true);assert_eq!(s.stable,1);
        s.record(5300,cpus,400000000,true);assert_eq!(s.stable,1);
        s.record(5700,cpus,400000000,false);assert_eq!(s.stable,0);
    }
}
