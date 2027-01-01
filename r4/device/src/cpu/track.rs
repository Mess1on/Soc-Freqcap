// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0
//! Normal foreground only. This memory can veto a write but never authorizes
//! restoration. The baseline and all authority stay in caps.saved.
use super::{Engine,Id,Node,Policy};

#[derive(Clone, Copy, Default)]
pub(crate) struct Track {
    last: Option<(Id,i64,u32)>,
    pub(crate) yielded: bool,
    bottom: i64,
    recovery: u8,
}
impl Track {
    pub(super) fn observe(&mut self, node:Node, p:&Policy, external:bool, owned:bool, waiting:bool, baseline:i64)->bool {
        let key=(node.id,node.raw,p.members);
        if waiting {return false;}
        let changed=external || (!owned && self.last.is_some_and(|v|v!=key));
        self.last=Some(key);
        if changed {self.yielded=true;self.recovery=0;}
        if !owned && node.raw<=p.hw_min {
            if self.bottom==0 {
                self.bottom=if baseline>p.hw_min {baseline} else {p.frequencies.last().copied().unwrap_or(p.hw_max)};
            }
            self.yielded=true;
            self.recovery=0;
        } else if self.bottom>0 {
            if changed || owned || node.raw<self.bottom {self.recovery=0;}
            else {
                self.recovery+=1;
                if self.recovery>=2 {*self=Self{last:Some(key),..Self::default()};}
            }
        }
        self.yielded || self.bottom>0
    }
    pub(super) fn written(&mut self,node:Node,p:&Policy,target:i64,actual:Option<i64>){
        if let Some(value)=actual {
            if value!=node.raw && value!=target {self.yielded=true;}
            self.last=Some((node.id,value,p.members));
        }
    }
}
impl Engine {
    /// Changes to demand, temperature and retry clocks are NOT new contexts.
    /// Flag persisted by the caller is refusal-only. No saved value is used as
    /// a goal or attributed to an owner by this code.
    pub fn foreground_context(&mut self,key:u64,refused:u16)->bool {
        if self.context==Some(key) {return false;}
        self.context=Some(key);
        for (i,t) in self.tracks.iter_mut().enumerate(){
            t.yielded=refused & (1<<i)!=0 || t.bottom>0;
        }
        self.reset_cpu_observations();
        true
    }
    pub fn refused_axes(&self)->u16 {
        self.tracks.iter().enumerate().fold(0,|v,(i,t)| v | (u16::from(t.yielded)<<i))
    }
    pub(crate) fn forget_positions(&mut self){
        for t in &mut self.tracks {t.last=None;t.recovery=0;}
    }
}
