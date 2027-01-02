// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0
//! A successful sysfs store can leave an unchanged aggregate. A second
//! identical external ceiling is only negative evidence for *repeating* the
//! write. It never retires an obligation or supplies a restoration value.
use super::{cpu, fs::Node, Engine, Row};

// This clock includes suspend. A duration or time failure can only cause
// the existing full retry path, never prove a release or authorize a store.
pub(super) fn now_ms()->i64 {
    let mut t=libc::timespec{tv_sec:0,tv_nsec:0};
    // SAFETY: writable stack timespec; kernel does not retain its address.
    if unsafe {libc::clock_gettime(libc::CLOCK_BOOTTIME,&mut t)}!=0 {return 0;}
    t.tv_sec.saturating_mul(1000).saturating_add(t.tv_nsec/1_000_000)
}

#[derive(Default)]
pub(super) struct Cooling {
    // In-memory only. Discard on a new session, reboot, an ordinary handoff,
    // an unexpected row or identity, or a change to the external vote.
    vote: Option<Vote>,
    pub(super) writes:u64,
    pub(super) skipped:u64,
}
struct Vote {
    row:Row,
    node:Node,
    members:u32,
    at:i64,
    step:u8,
}
impl Vote {
    fn delay(&self)->i64 { 3200 << self.step.min(3) }
    fn fresh(&self,now:i64)->bool {
        now>=self.at && self.at>0 && now-self.at<self.delay()
    }
}
impl Cooling {
    pub(super) fn clear(&mut self){self.vote=None;}
    pub(super) fn armed(&self)->bool {self.vote.is_some()}
    pub(super) fn previous_send(&self,row:&Row,node:Node)->bool {
        self.vote.as_ref().is_some_and(|v|v.row==*row && v.node.id==node.id)
    }
}
impl Engine {
    // A single, confirmed CPU request only. Never delay an unknown journal,
    // a readback still in flight on acquisition, a GPU or a multi-row release.
    fn same_ceiling(&self,row:&Row,node:Node)->Option<u32>{
        if !self.screen_off || self.startup || !row.cpu || !row.valid() || row.until!=0
            || row.boot.is_none() || row.boot!=self.journal.boot || row.id!=node.id
            || row.wanted!=node.raw || row.wanted!=row.previous || !node.writable()
            || self.journal.rows.as_slice()!=std::slice::from_ref(row)
            || self.journal.blocked(&self.root) {return None;}
        cpu::same_release_vote(&self.root,cpu::id(&row.path)?,node.raw,row.before)
    }
    pub(super) fn remember_repeat(&mut self,row:&Row,node:Node,now:i64){
        let Some(members)=self.same_ceiling(row,node).filter(|_|now>0) else {
            self.cooling.clear(); return;
        };
        let prior=self.cooling.vote.take().filter(|v|v.row==*row && v.node==node && v.members==members
            && v.at>0 && now>=v.at && now-v.at<=60000);
        self.cooling.vote=Some(Vote{row:row.clone(),node,members,at:now,
            step:prior.map_or(0,|v|(v.step+1).min(3))});
    }
    fn continuing(&self,row:&Row,node:Node,now:i64)->bool {
        self.cooling.vote.as_ref().is_some_and(|v|v.fresh(now) && v.node==node && v.row==*row
            && self.same_ceiling(row,node)==Some(v.members))
    }
    pub(super) fn skip_repeat(&mut self,row:&Row,node:Node,now:i64)->bool {
        if self.continuing(row,node,now){self.cooling.skipped=self.cooling.skipped.saturating_add(1);return true;}
        // Keep an expired, otherwise matching record only to advance the
        // bounded interval after a *new*, fully accepted and rechecked store.
        if !self.cooling.vote.as_ref().is_some_and(|v|now>=v.at && !v.fresh(now)
            && v.node==node && v.row==*row && self.same_ceiling(row,node)==Some(v.members)) {
            self.cooling.clear();
        }
        false
    }
    /// Revokes a timer, never the durable row. At the next full recovery
    /// both eligibility and the hardware readback must be reestablished.
    pub fn cancel_dark_repeat(&mut self){self.cooling.clear();}
    /// Read-only 1600ms checkpoint. Changes can revoke but never renew a timer.
    pub fn dark_repeat_unchanged(&mut self)->bool {
        let now=now_ms();
        if self.dark_repeat_at(now){return true;}
        if self.cooling.vote.as_ref().is_some_and(|v|v.fresh(now) || now<v.at) {
            self.cooling.clear();
        }
        false
    }
    fn dark_repeat_at(&self,now:i64)->bool {
        let Some(v)=self.cooling.vote.as_ref().filter(|v|v.fresh(now)) else{return false;};
        self.journal.checked(&self.root).is_ok() && self.root.node(&v.row.path)
            .is_ok_and(|n|self.continuing(&v.row,n,now))
    }
    /// (completed CPU handback stores, duplicate stores deferred, armed).
    pub fn restore_cost(&self)->(u64,u64,bool){
        (self.cooling.writes,self.cooling.skipped,self.cooling.armed())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{fs, io, path::PathBuf, sync::atomic::{AtomicU64,Ordering}};
    const MAX:&str="/sys/devices/system/cpu/cpufreq/policy0/scaling_max_freq";
    const MSM:&str="sys/kernel/msm_performance/parameters/cpu_max_freq";
    const SAME:&str="0:1996800 1:1996800 2:1996800 3:1996800 4:1996800 5:1996800 6:2649600 7:2649600";
    struct Fixture(PathBuf);
    impl Drop for Fixture {fn drop(&mut self){let _=fs::remove_dir_all(&self.0);}}
    impl Fixture {
        fn put(&self,name:&str,v:&str)->io::Result<()>{
            let path=self.0.join(name.trim_start_matches('/'));
            fs::create_dir_all(path.parent().unwrap())?;fs::write(path,v)
        }
        fn new()->io::Result<(Self,Engine,Row,Node)>{
            static SERIAL:AtomicU64=AtomicU64::new(0);
            let f=Self(std::env::temp_dir().canonicalize()?.join(format!("sf-tied-{}-{}",std::process::id(),SERIAL.fetch_add(1,Ordering::Relaxed))));
            fs::create_dir(&f.0)?;
            f.put("proc/sys/kernel/random/boot_id","11111111-2222-3333-4444-555555555555\n")?;
            f.put(MSM,SAME)?;
            for (name,value) in [("cpuinfo_min_freq","384000"),("cpuinfo_max_freq","3532800"),
                ("scaling_min_freq","556800"),("scaling_max_freq","2400000"),
                ("related_cpus","0 1 2 3 4 5"),("scaling_available_frequencies","384000 556800 1785600 1996800 2400000 3532800")] {
                f.put(&MAX.replace("scaling_max_freq",name),value)?;
            }
            let mut e=Engine::new(&f.0)?;e.recover()?;e.foreground_context(1);
            assert!(e.apply_cpu(0,1996800)?.submitted);
            e.set_screen_off(true);
            let row=e.journal.get(MAX).unwrap().clone();let node=e.root.node(MAX)?;
            assert_eq!((row.before,row.previous,row.wanted,row.until),(2400000,1996800,1996800,0));
            Ok((f,e,row,node))
        }
    }
    #[test]
    fn first_release_is_never_deferred_and_normal_stop_bypasses_wait()->io::Result<()> {
        let (_f,mut e,_,_)=Fixture::new()?;
        assert!(!e.dark_repeat_unchanged());assert!(e.dark_handoff()?.is_empty());
        assert_eq!(e.restore_cost(),(1,0,false));assert_eq!(e.root.node(MAX)?.raw,2400000);
        let (_f,mut e,r,n)=Fixture::new()?;e.remember_repeat(&r,n,now_ms());
        assert!(e.handoff()?.is_empty());assert_eq!(e.root.node(MAX)?.raw,2400000);
        assert_eq!(e.restore_cost(),(1,0,false));Ok(())
    }
    #[test]
    fn tied_handoff_does_not_invent_ownership_or_renew_itself()->io::Result<()> {
        let (f,mut e,r,n)=Fixture::new()?;
        let disk=fs::read(f.0.join("dev/soc_freqcap/caps.saved"))?;
        let mut t=5000;
        for wait in [3200,6400,12800,25600,25600] {
            e.remember_repeat(&r,n,t);
            assert!(e.dark_repeat_at(t+wait-1));assert!(!e.dark_repeat_at(t-1));
            assert!(e.skip_repeat(&r,n,t+wait-1));assert!(!e.dark_repeat_at(t+wait));
            assert!(!e.skip_repeat(&r,n,t+wait));t+=wait;
        }
        assert_eq!(fs::read(f.0.join("dev/soc_freqcap/caps.saved"))?,disk);
        assert_eq!(e.root.node(MAX)?,n);assert_eq!(e.pending().records,1);
        e.remember_repeat(&r,n,now_ms());f.put(MAX,"2400000")?;
        assert!(!e.dark_repeat_at(now_ms()));assert!(e.dark_handoff()?.is_empty());
        assert_eq!(e.handoff_report().matched,1);assert_eq!(e.restore_cost(),(0,5,false));Ok(())
    }
    #[test]
    fn vote_loss_alias_disagreement_and_bad_members_are_vetoes()->io::Result<()> {
        let (f,mut e,r,n)=Fixture::new()?;
        e.remember_repeat(&r,n,100);assert!(e.dark_repeat_at(101));
        for bad in ["", "0:1996800", "0:0", "bad", &SAME.replace("1:1996800","1:2400000"),
                    &format!("{SAME} 0:1996800"),&format!("{SAME} 17:0")] {
            f.put(MSM,bad)?;assert!(!e.dark_repeat_at(102),"{bad}");
        }
        f.put(MSM,SAME)?;assert!(e.dark_repeat_at(150));
        f.put(&MSM.replace("kernel/","module/"),"0:2400000")?;
        assert!(!e.dark_repeat_at(190));f.put(&MSM.replace("kernel/","module/"),SAME)?;
        let cpus=MAX.replace("scaling_max_freq","related_cpus");
        f.put(&cpus,"0-5")?;assert!(e.dark_repeat_at(200));
        for bad in ["0 0 1 2 3 4 5","0-4 2-5","0-5 garbage","0-16","0-4","1-5","0-3,4-5"] {
            f.put(&cpus,bad)?;assert!(!e.dark_repeat_at(201),"{bad}");
        }
        assert_eq!(e.restore_cost().0,0);Ok(())
    }
    #[test]
    fn never_raise_external_or_replacement_and_no_cache_on_restart()->io::Result<()> {
        for kind in ["lower","other","inode","missing","journal","restart","wake","floor","peer"] {
            let (f,mut e,r,n)=Fixture::new()?;e.remember_repeat(&r,n,now_ms());
            match kind {
                "lower"=>f.put(MAX,"1785600")?,
                "other"=>f.put(MAX,"2200000")?,
                "inode"|"missing"=>{
                    fs::rename(f.0.join(&MAX[1..]),f.0.join("old"))?;
                    if kind=="inode"{f.put(MAX,"1996800")?;}
                },
                "journal"=>f.put("dev/soc_freqcap/caps.saved","corrupt")?,
                "restart"=>{drop(e);e=Engine::new(&f.0)?;e.set_screen_off(true);},
                "wake"=>e.set_screen_off(false),
                "floor"=>f.put(&MAX.replace("scaling_max_freq","scaling_min_freq"),"2400000")?,
                _=>f.put("dev/soc_freqcap/soc-walt.saved","other")?,
            }
            assert!(!e.dark_repeat_unchanged(),"{kind}");
            if kind=="journal" {assert!(e.dark_handoff().is_err());continue;}
            if kind=="peer" {continue;}
            let left=e.dark_handoff()?;
            if matches!(kind,"floor"|"missing") {assert_eq!(left.records,1);continue;}
            assert!(left.is_empty());
            if matches!(kind,"restart"|"wake"){assert_eq!(e.restore_cost().0,1);continue;}
            assert_eq!(e.restore_cost().0,0);
            assert_eq!(e.root.node(MAX)?.raw,match kind {"lower"=>1785600,"inode"=>1996800,_=>2200000});
        }
        Ok(())
    }
    #[test]
    fn fast_check_never_accepts_a_pending_acquisition_or_a_new_clock_epoch()->io::Result<()> {
        let (_f,mut e,r,n)=Fixture::new()?;
        for edit in [0,1,2] {
            let mut bad=r.clone();match edit {0=>bad.until=1,1=>bad.boot=None,_=>bad.previous=2400000};
            e.remember_repeat(&bad,n,500);assert!(!e.dark_repeat_at(501));
        }
        e.remember_repeat(&r,n,500);assert!(!e.skip_repeat(&r,n,2));assert!(!e.cooling.armed());
        e.remember_repeat(&r,n,0);assert!(!e.cooling.armed());
        Ok(())
    }
}
