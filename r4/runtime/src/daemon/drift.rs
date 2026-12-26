// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0
//! Diagnostic only. Never feed these observations into the control path.
use std::{cmp::Ordering, fmt::Write};

#[derive(Clone, Copy, Default)]
pub(super) struct Drift {
    key: Option<(i64,u32)>,
    side: Option<Ordering>,
    above: u64,
    below: u64,
    recovered: u64,
    last_ms: i64,
}

impl Drift {
    pub fn reset(&mut self) { self.key=None; self.side=None; }

    fn sample(&mut self, value:i64, goal:i64, now:i64) {
        let side=value.cmp(&goal);
        if self.side==Some(side) {return;}
        match side {
            Ordering::Equal => self.recovered+=1,
            Ordering::Less => self.below+=1,
            Ordering::Greater => self.above+=1,
        }
        if side!=Ordering::Equal {self.last_ms=now;}
        self.side=Some(side);
    }

    // First consume the old lease's observations, then arm only on a
    // confirmed write. A lost lease cannot authorize the next interval.
    pub fn observe(&mut self, key:(i64,u32), before:Option<i64>, after:i64,
                   owned:bool, confirmed_write:bool, now:i64) {
        let goal=key.0;
        if goal<=0 || after<=0 {self.reset();return;}
        if self.key!=Some(key) {self.reset();}
        if self.key.is_some() {
            if let Some(v)=before.filter(|v| *v>0) {self.sample(v,goal,now);}
            self.sample(after,goal,now);
        }
        if !owned {self.reset();}
        else if confirmed_write && after==goal {
            self.key=Some(key);self.side=Some(Ordering::Equal);
        }
    }

    pub fn append(&self, out:&mut String, axis:impl std::fmt::Display) {
        let _=writeln!(out,"drift_{axis}={},{},{},{},{}",self.above,self.below,self.recovered,
                       self.last_ms,u8::from(self.key.is_some()));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn edges_require_confirmed_write_and_continuity() {
        let mut d=Drift::default();
        d.observe((100,3),Some(150),100,true,false,1);
        d.observe((100,3),Some(120),100,true,true,2);
        d.observe((100,3),Some(130),130,true,false,3);
        d.observe((100,3),Some(130),100,true,true,4);
        d.observe((100,3),None,90,false,false,5);
        d.observe((100,3),Some(90),100,false,false,6);
        assert_eq!((d.above,d.below,d.recovered,d.last_ms),(1,1,1,5));
    }
    #[test]
    fn changed_identity_or_missing_readback_cancels_interval() {
        let mut d=Drift::default();
        for key in [(100,3),(100,4),(80,4)] {d.observe(key,Some(140),key.0,true,true,1);}
        d.observe((80,4),Some(140),0,true,false,2);
        d.observe((80,4),Some(140),80,true,true,3);
        assert_eq!(d.above,0);
    }
}
