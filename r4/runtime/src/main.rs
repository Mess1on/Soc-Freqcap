// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0
use socfreqd_runtime::{dispatch,Paths,Config,daemon::{Daemon,Input},policy::Frame,mono_ms};
use sf_foreground::Observer;
use sf_sensors::Monitor;
use std::process::ExitCode;
use std::path::Path;
use std::time::Duration;

fn run_daemon()->Result<(),i32>{
    let paths=Paths::android();
    let mut daemon=Daemon::claim(&paths).map_err(|_|75)?;
    let mut foreground=Observer::default();
    let mut sensors=Monitor::default();
    let mut previous=(None::<String>,None::<bool>);
    let started=mono_ms();
    let mut boot_until=started.saturating_add(60_000);
    loop {
        if socfreqd_runtime::lifecycle::stopping(){break;}
        let now=mono_ms();
        let focus=foreground.sample(Path::new("/"),now,false);
        let package=focus.package.clone();
        let changed=previous.0!=package || previous.1!=focus.screen_on;
        previous=(package.clone(),focus.screen_on);
        let cfg=Config::load(&paths).map_err(|_|75)?;
        if cfg.boot>0 && now<started.saturating_add(i64::from(cfg.boot)*1000){boot_until=started+i64::from(cfg.boot)*1000;}
        let off=focus.screen_on==Some(false);
        let sample=sensors.step(Path::new("/"),cfg.raw(),now,off,true,changed);
        sensors.set_classified(cfg.category(package.as_deref().unwrap_or_default()).is_some());
        let input=Input {
            now,screen:focus.screen_on,package,confirmed:focus.confirmed,source:focus.source,
            boot:now<boot_until,camera:false,frame:Frame {
                screen_off:off,camera:false,profile_ok:!cfg.profile_id.is_empty(),
                mode:cfg.mode(focus.package.as_deref().unwrap_or_default()),
                category:cfg.category(focus.package.as_deref().unwrap_or_default()),
                temp_m:sample.temperature_milli,thermal_steps:sample.thermal_steps,
                battery_cut:sample.battery_cut,smart_gpu:sample.smart_gpu,
                smart_cpu:sample.smart_cpu,dynamic_delta:sample.delta,
                ai:[0;3],exact_khz:sample.smart_max_khz,
            },fsm:sample.fsm,battery:sample.capacity,charging:sample.charging,psi_steps:sample.psi_steps,
        };
        daemon.step(&paths,&input).map_err(|_|75)?;
        daemon.idle_once(&paths,if off{1600}else{250}).map_err(|_|75)?;
    }
    daemon.finish().map_err(|_|75)?;
    Ok(())
}
fn main()->ExitCode {
    let args:Vec<_>=std::env::args_os().skip(1).collect();
    if args.first().is_some_and(|v|v=="start") {
        return ExitCode::from(run_daemon().err().unwrap_or(0) as u8);
    }
    match dispatch(&Paths::android(),&args) {
        Some(code)=>ExitCode::from(code as u8),
        None=>{eprintln!("socfreqd: unsupported command; no device action performed");ExitCode::from(64)}
    }
}
