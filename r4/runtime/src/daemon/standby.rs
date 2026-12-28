// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0
//! One tightening per continuous, verified dark session. No shadow ledger.
use super::{ControlAction, Daemon, Input, Paths, Report, Scene};
use crate::{lifecycle, mono_ms, read_small, service::elapsed_ms, stamp};
use sf_foreground::DarkPanel;
use std::{fmt::Write, fs, io, os::unix::fs::MetadataExt, path::Path};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Lease { pid: u32, start: u64, at: i64, forced: bool, future: bool, config: u64 }
fn text(path: &Path, limit: usize) -> Option<String> { String::from_utf8(read_small(path, limit).ok()?).ok() }
impl Lease {
    fn read(p: &Paths, since: i64) -> Option<Self> {
        let dir = p.data.join("run"); let file = dir.join("ds_idle");
        let meta = file.symlink_metadata().ok()?; let root = lifecycle::runtime_identity(&dir).ok()?;
        if !meta.is_file() || meta.nlink()!=1 || meta.mode()&0o022!=0 || meta.uid()!=fs::metadata(&dir).ok()?.uid() { return None; }
        let raw = text(&file, 180)?; let mut parts = raw.split_ascii_whitespace();
        if parts.next()? != "idle-v1" { return None; }
        let pid: u32=parts.next()?.parse().ok()?; let start:u64=parts.next()?.parse().ok()?;
        let boot=parts.next()?; let at:i64=parts.next()?.parse().ok()?;
        let forced=match parts.next()? {"1"=>true,"0"=>false,_=>return None};
        let future=match parts.next()? {"future"=>true,"clear"=>false,_=>return None};
        if parts.next().is_some() || pid<=1 || start==0 || at<=since || since<=0
            || !(0..=315).contains(&(elapsed_ms()/1000-at)) || boot.len()!=36
            || text(&p.root.join("proc/sys/kernel/random/boot_id"),64)?.trim()!=boot
            || text(&dir.join("dsleep.pid"),32)?.trim()!=pid.to_string() { return None; }
        let proc=p.root.join(format!("proc/{pid}")); let stat=text(&proc.join("stat"),4096)?;
        let (_,tail)=stat.rsplit_once(") ")?;
        if tail.starts_with(['Z','X']) || tail.split_ascii_whitespace().nth(19)?.parse::<u64>().ok()?!=start { return None; }
        let args=read_small(&proc.join("cmdline"),4096).ok()?;
        if !args.split(|b| *b == 0).any(|arg| matches!(arg,
            b"/data/adb/modules/soc_freqcap/scripts/deep_sleep.sh" |
            b"/data/adb/ap/modules/soc_freqcap/scripts/deep_sleep.sh" |
            b"/data/adb/ksu/modules/soc_freqcap/scripts/deep_sleep.sh")) { return None; }
        let config=stamp(&p.data.join("dsleep.conf"));
        let module_root=p.module.parent().unwrap_or(p.module.as_path());
        if config==0
            || ["NoActive","noactive"].iter().any(|s|module_root.join(s).try_exists().unwrap_or(true))
            || !crate::same_object(&meta, &file.symlink_metadata().ok()?)
            || lifecycle::runtime_identity(&dir).ok()? != root { return None; }
        Some(Self{pid,start,at,forced,future,config})
    }
}

#[derive(Default)]
pub(super) struct Standby {
    pub panel: Option<DarkPanel>, lease: Option<Lease>, since: i64, seen: u64, wake_until: i64,
    pub limits: crate::sleep_caps::Limits, config: u64, legacy: bool,
}
impl Daemon {
    pub(crate) fn sleeping(&self)->bool { self.standby.lease.is_some() }
    pub(crate) fn refresh_sleep(&mut self, p:&Paths) -> bool {
        let config=stamp(&p.data.join("dsleep.conf"));
        let legacy=self.cfg.fields.on("DEEP_SLEEP_FREQ",false);
        if config!=self.standby.config || legacy!=self.standby.legacy {
            self.standby.limits=crate::sleep_caps::Limits::read(p,&self.cfg.fields);
            self.standby.config=config;
            self.standby.legacy=legacy;
        }
        self.standby.limits.enabled
    }
    pub(crate) fn idle_changed(&self,p:&Paths)->bool {
        self.scene==Scene::ScreenCap && (self.standby.config!=stamp(&p.data.join("dsleep.conf")) ||
            (self.standby.since>0 && !self.sleeping() && self.standby.limits.enabled && stamp(&p.data.join("run/ds_idle"))!=self.standby.seen))
    }
    pub(crate) fn watch_panel(&mut self,panel:Option<DarkPanel>) { self.standby.panel=panel; }
    pub(crate) fn sleep_valid(&mut self,p:&Paths)->bool {
        let Some(old)=self.standby.lease else{return true};
        if !self.standby.limits.enabled || !self.standby.panel.as_ref().is_some_and(DarkPanel::dark)||!self.permitted(p)||sf_sensors::charging_now(&p.root)!=Some(false){return false;}
        let Some(new)=Lease::read(p,self.standby.since) else{return false};
        if (new.pid,new.start,new.config)!=(old.pid,old.start,old.config)||new.at<old.at{return false}; self.standby.lease=Some(new); true
    }
    pub(crate) fn end_sleep(&mut self,p:&Paths,reason:&str)->io::Result<()> {
        if !self.sleeping(){return Ok(())} let start=mono_ms(); let left=self.release()?;
        self.standby.wake_until=mono_ms()+1200; self.selector.daily.clear(); self.scene=Scene::Off;
        let r=self.e.handoff_report(); self.sleep_log(p,&format!("release reason={reason} handoff_ms={} restored={} external={} pending={}",mono_ms()-start,r.matched,r.external_overridden,left.records));
        self.standby.lease=None; self.standby.panel=None; Ok(())
    }
    pub(super) fn standby_action(&mut self,p:&Paths,input:&Input)->io::Result<()> {
        if self.scene==Scene::Normal&&mono_ms()<self.standby.wake_until{self.action=ControlAction::Handoff;}
        if !self.refresh_sleep(p) {
            self.end_sleep(p,"deep_freq_disabled")?; self.standby.since=0; self.standby.seen=0; return Ok(())
        }
        if self.action!=ControlAction::Hold||self.scene!=Scene::ScreenCap||input.screen!=Some(false)||input.sample.stat_power!="off"||input.sample.charging||input.boot||input.camera||input.frame.camera||self.controls.has_effects()||self.retry_handoff||self.failures!=0||self.cfg.fields.get("SCREEN_POLICY")==Some("uncap"){
            self.end_sleep(p,"scene")?; self.standby.since=0; self.standby.seen=0; return Ok(())
        }
        if self.sleeping(){if !self.sleep_valid(p){self.end_sleep(p,"revoked")?;}return Ok(())}
        if self.standby.since==0{self.standby.since=elapsed_ms()/1000;self.sleep_log(p,"screen_off");}
        let marker=stamp(&p.data.join("run/ds_idle")); if marker==0||marker==self.standby.seen{self.standby.seen=marker;return Ok(());}
        self.standby.seen=marker; let Some(lease)=Lease::read(p,self.standby.since)else{return Ok(())};
        if lease.config!=self.standby.config {return Ok(())}
        if elapsed_ms()/1000-lease.at>15{return Ok(())}; if self.standby.panel.is_none(){self.sleep_log(p,"skip reason=power_or_panel_unverified");return Ok(());}
        self.standby.lease=Some(lease); self.action=ControlAction::Standby; Ok(())
    }
    pub(super) fn tighten_sleep(&mut self,p:&Paths)->io::Result<()> {
        self.events.suspend(); let (Some(panel),Some(lease))=(&self.standby.panel,self.standby.lease)else{return Ok(())};
        let since=self.standby.since; let (owner,cfg,generation)=(&self.owner,&self.cfg,self.stamp);
        let permit=||panel.dark()&&Self::authorized(owner,cfg,generation,p)&&sf_sensors::charging_now(&p.root)==Some(false)&&elapsed_ms()/1000-lease.at<=15&&Lease::read(p,since)==Some(lease)&&panel.dark();
        let mut confirmed=0; let mut unresolved=false;
        let saver=crate::sleep_caps::Saver::read(p);
        let limits=self.standby.limits;
        for policy in &self.topology {
            if !permit() || unresolved {break;}
            let id=policy.id as usize;
            let Some(goal)=saver.cpu(policy).goal(limits,id) else {continue};
            if let Some(result)=self.e.sleep_cpu(policy,goal,permit)? {
                self.events.stats.cpu+=u64::from(result.submitted);
                self.submitted[id]=result.submitted;
                self.cpu[id]=Report::cpu(result.target,result);
                confirmed+=usize::from(result.status==sf_device::Status::Applied);
                unresolved|=result.submitted && result.status!=sf_device::Status::Applied;
            }
        }
        if !unresolved && permit() {
            if let Ok(Some(gpu))=self.e.gpu() {
                if let Some(goal)=saver.gpu(&gpu).goal(limits,16) {
                    if let Some(result)=self.e.sleep_gpu(&gpu,goal,permit)? {
                        self.events.stats.gpu+=u64::from(result.submitted);
                        self.submitted[16]=result.submitted;
                        self.gpu=Report::gpu(result.target,result);
                        self.gpu_request=result.target;
                        confirmed+=usize::from(result.status==sf_device::Status::Applied);
                        unresolved|=result.submitted && result.status!=sf_device::Status::Applied;
                    }
                }
            }
        }
        if unresolved||!permit(){return self.end_sleep(p,"unconfirmed");} self.sleep_log(p,&format!("deep=IDLE dsphase=idle dsidle=1 confirmed_axes={confirmed}"));if confirmed==0{self.standby.lease=None;}Ok(())
    }
    fn sleep_log(&self,p:&Paths,event:&str){
        if !self.owner.alive()||lifecycle::runtime_identity(&p.runtime).is_err(){return} let Some(tm)=crate::service::local_time()else{return};
        let mut line=format!("{:02}-{:02} {:02}:{:02}:{:02} {event}",tm.tm_mon+1,tm.tm_mday,tm.tm_hour,tm.tm_min,tm.tm_sec);
        if let Some(lease)=self.standby.lease{let _=write!(line," lease_s={} force_owned={} alarm={}",lease.at,u8::from(lease.forced),if lease.future{"future"}else{"clear"});}
        for policy in &self.topology{if let Ok(cpu)=self.e.cpu(policy.id){let _=write!(line," cpu{}_khz(max/cur)={}/{}",policy.id,cpu.max_khz.unwrap_or(-1),cpu.cur_khz.unwrap_or(-1));}}
        if let Ok(Some(gpu))=self.e.gpu(){let _=write!(line," gpu_hz(max/cur)={}/{}",gpu.max_hz.unwrap_or(-1),self.e.gpu_cur_hz(&gpu).unwrap_or(-1));}
        let pending=self.e.pending();let _=writeln!(line," ledger={} masked={} settling={}",pending.records,pending.masked,pending.settling);
        let mut log=text(&p.runtime.join("sleep.log"),32768).unwrap_or_default();while log.len()+line.len()>32768{let Some(n)=log.find('\n')else{log.clear();break};log.drain(..=n);}log.push_str(&line);let _=lifecycle::write_atomic(&p.runtime,"sleep.log",log.as_bytes());
    }
}
