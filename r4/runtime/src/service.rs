// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0
//! One owner for the entire control session. Errors return through finish().
use crate::{config::{Config,Mode},daemon::{Daemon,Input,Scene},lifecycle,mono_ms,policy::Frame,read_small,Paths};
use sf_foreground::Observer;
use sf_sensors::Monitor;
use std::io;

fn elapsed_ms()->i64 {
    let mut v=libc::timespec{tv_sec:0,tv_nsec:0};
    // SAFETY: v is a writable timespec. BOOTTIME includes suspend like /proc/uptime.
    if unsafe{libc::clock_gettime(libc::CLOCK_BOOTTIME,&mut v)}==0 {
        v.tv_sec.saturating_mul(1000)+v.tv_nsec/1_000_000
    } else {mono_ms()}
}
fn boot_window(p:&Paths,cfg:&Config,now:i64)->bool {
    if cfg.boot==0{return false;}
    let Ok(raw)=read_small(&p.data.join("run/boot_boost_until"),32) else{return false;};
    let Ok(until)=String::from_utf8_lossy(&raw).trim().parse::<i64>()else{return false;};
    // service.sh sets this once per boot, not on every daemon restart.
    (1..=600).contains(&until.saturating_sub(now/1000))
}

#[derive(Default)]
struct Sampler {
    foreground:Observer,
    sensors:Monitor,
    previous:(Option<String>,Option<bool>),
    snapshot:Option<[u64;8]>,
}
impl Sampler {
    fn observe(&mut self,p:&Paths,d:&mut Daemon)->io::Result<i32> {
        let now=mono_ms();
        let held=d.current_scene()==Scene::Game;
        let identity=Config::identity(p);
        if self.snapshot!=Some(identity) {self.foreground.invalidate();self.snapshot=Some(identity);}
        let Some(c)=d.prepare(p) else {
            d.sampled(p,&Input{now,..Input::default()},false)?;
            return Ok(500);
        };
        self.foreground.set_acc(c.fields.on("FG_ACC",true));
        let focus=self.foreground.sample_with_game(&p.root,now,held,|name|c.is_game(name));
        let pair=(focus.package.clone(),focus.screen_on);
        let changed=self.previous!=pair;
        self.previous=pair;
        let name=focus.package.as_deref().unwrap_or_default();
        let mode=c.mode(name);
        let off=focus.screen_on==Some(false);
        let ts=elapsed_ms();
        let boot=boot_window(p,c,ts);
        let confirmed=focus.confirmed && (!focus.overlay || c.is_game(name));
        let game=c.is_game(name);
        let daily=confirmed && !game && mode!=Mode::Full && !boot && focus.screen_on==Some(true);
        let category=if daily {c.category(name)} else {None};
        self.sensors.set_classified(category.is_some());
        let sample=self.sensors.step(&p.root,c.raw(),ts,off,daily,changed);
        let frame=Frame{screen_off:off,mode,category,profile_ok:!c.profile_id.is_empty(),
            temp_m:sample.temperature_milli,thermal_steps:sample.thermal_steps,
            battery_cut:sample.battery_cut,smart_gpu:sample.smart_gpu,smart_cpu:sample.smart_cpu,
            dynamic_delta:sample.delta,exact_khz:sample.smart_max_khz,..Frame::default()};
        let mut input=Input{now:mono_ms(),screen:focus.screen_on,package:focus.package,confirmed,
            source:focus.source,boot,frame,fsm:sample.fsm,battery:sample.capacity,
            charging:sample.charging,psi_steps:sample.psi_steps,..Input::default()};
        if self.foreground.changed(&p.root){input.confirmed=false;input.screen=None;}
        d.sampled(p,&input,Config::identity(p)==identity)?;
        Ok(if off {1600} else if game {410} else {350})
    }
}

pub(crate) fn run(p:&Paths)->io::Result<()> {
    if lifecycle::paused(p) {println!("paused");return Ok(());}
    if lifecycle::blocked(p){return Err(io::ErrorKind::PermissionDenied.into());}
    let mut daemon=Daemon::claim(p)?;
    let mut sampler=Sampler::default();
    let result=(||->io::Result<()> {
        if daemon.device().topology()?.is_empty(){return Err(io::ErrorKind::NotFound.into());}
        while !daemon.stopping(){
            let delay=sampler.observe(p,&mut daemon)?;
            if !daemon.stopping(){daemon.idle_once(p,delay)?;}
        }
        Ok(())
    })();
    // Do not let an error in sampling, event polling or status publication skip handback.
    daemon.finish()?;
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::Fields;
    #[test]
    fn service_marker_controls_boot_window(){
        let root=std::env::temp_dir().join(format!("soc-boot-{}",std::process::id()));
        let p=Paths::at(&root);std::fs::create_dir_all(p.data.join("run")).unwrap();
        let c=Config::parse(Fields::default());
        assert!(!boot_window(&p,&c,20_000));
        std::fs::write(p.data.join("run/boot_boost_until"),"80\n").unwrap();
        assert!(boot_window(&p,&c,79_999));assert!(!boot_window(&p,&c,80_000));
        let off=Config::parse(Fields::parse("BOOT_FULL_S=0\n"));
        assert!(!boot_window(&p,&off,30_000));
        std::fs::remove_dir_all(root).unwrap();
    }
}
