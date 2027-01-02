// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0
//! One owner for the entire control session. Errors return through finish().
use crate::{config::{Config,Mode},daemon::{Daemon,Input,Scene},lifecycle,mono_ms,policy::Frame,read_small,Paths};
use sf_foreground::Observer;
use sf_sensors::Monitor;
use std::io;

pub(crate) fn elapsed_ms()->i64 {
    let mut v=libc::timespec{tv_sec:0,tv_nsec:0};
    // SAFETY: v is a writable timespec. BOOTTIME includes suspend like /proc/uptime.
    if unsafe{libc::clock_gettime(libc::CLOCK_BOOTTIME,&mut v)}==0 {
        v.tv_sec.saturating_mul(1000)+v.tv_nsec/1_000_000
    } else {0}
}
fn boot_window(p:&Paths,cfg:&Config,now:i64)->bool {
    if cfg.boot==0{return false;}
    let Ok(raw)=read_small(&p.data.join("run/boot_boost_until"),32) else{return false;};
    let Ok(until)=String::from_utf8_lossy(&raw).trim().parse::<i64>()else{return false;};
    // service.sh sets this once per boot, not on every daemon restart.
    (1..=600).contains(&until.saturating_sub(now/1000))
}

#[derive(Default)]
pub(crate) struct Sampler {
    foreground:Observer,
    scan:sf_foreground::Scan,
    pub(crate) sensors:Monitor,
    previous:(Option<String>,Option<bool>),
    sleep_events:crate::sleep::SleepEvents,
    snapshot:Option<[u64;9]>,
    idle_cycles:i32,
    strict_edge:bool,
    parsed:Option<sf_sensors::Prepared>,
    overrides:crate::overrides::Overrides,
}
impl Sampler {
    pub(crate) fn observe(&mut self,p:&Paths,d:&mut Daemon)->io::Result<i32> {
        d.retire_short_trial(p)?;
        if !d.sleep_valid(p) { d.end_sleep(p,"before_sample")?; }
        let verify_idle=d.idle_changed(p) || std::mem::take(&mut self.strict_edge);
        let now=mono_ms();
        let gaming=d.current_scene()==Scene::Game;
        let handback=gaming && d.plain_game_handoff() && !verify_idle;
        // During the short no-write gap, bypass negative look-up caching.
        let held=gaming || d.current_scene()==Scene::FocusGap;
        let Some((c,device,identity))=d.prepare(p) else {
            d.watch_hint(p,false);d.daily_boundary();
            self.snapshot=None;
            self.sensors.interrupt_meter();
            d.meter_frame(self.sensors.meter_summary());
            self.sleep_events.observe(p,None,false);
            d.sampled(p,&Input{now,..Input::default()},false)?;
            return Ok(500);
        };
        let new_generation=self.snapshot.is_some() && self.snapshot!=Some(identity);
        if self.snapshot!=Some(identity) {
            if self.snapshot.is_some() { self.sensors.interrupt_meter(); }
            self.foreground.invalidate();
            self.overrides=crate::overrides::Overrides::load(p,c,device)?;
            self.idle_cycles=0;
            self.parsed=sf_sensors::Prepared::parse(c.raw());
            self.snapshot=Some(identity);
        }
        let acc=c.fields.on("FG_ACC",true);
        self.foreground.set_acc(acc);
        let focus=if handback && !new_generation && !c.enabled("FAS_ENABLED") {
            self.foreground.released_game(&p.root,now,|name|c.is_game(name) && !c.has_app_mode(name))
        }else{self.foreground.patrol_strict(&p.root,now,held,verify_idle || gaming,|name|c.is_game(name),|name|!c.is_game(name) && self.overrides.limits(name)!=[0;3])};
        let changed=self.previous.0!=focus.package || self.previous.1!=focus.screen_on;
        if changed {self.previous=(focus.package.clone(),focus.screen_on);}
        let name=focus.package.as_deref().unwrap_or_default();
        let mode=c.mode(name);
        let off=focus.screen_on==Some(false);
        let ts=elapsed_ms();
        let boot=boot_window(p,c,ts);
        // Corroborated fullscreen content behind a floating monitor panel can
        // run its own policy, never end a game hold or authorize user edits.
        let underlay=focus.source=="underlay" && !gaming;
        let game=c.is_game(name);
        let confirmed=focus.confirmed && (!focus.overlay || underlay || game);
        let has_app_mode=c.has_app_mode(name);
        let eligible=confirmed && (!game || has_app_mode) && mode!=Mode::Full && !boot && focus.screen_on==Some(true);
        let cameras=c.fields.on("CAMERA_HOLD",true);
        let camera=cameras && eligible && (matches!(name,"com.android.camera"|"com.oplus.camera"|"com.coloros.camera"|
            "com.google.android.GoogleCamera"|"com.miui.camera"|"com.huawei.camera"|"com.vivo.camera"|"com.iqoo.camera"|
            "com.oneplus.camera"|"com.sec.android.app.camera"|"com.samsung.android.cameraxservice"|"com.meitu.meiyancamera"|
            "com.lemon.lv"|"com.ss.android.ugc.aweme.lite.camera") || c.fields.get("CAMERA_HOLD_PKGS").is_some_and(|list|
                list.split([',',' ']).any(|value|value==name)));
        let scan=self.scan.protected(&p.root,(eligible && cameras).then_some(name),ts,acc,focus.source=="acc");
        let daily=eligible && !scan;
        let category=if daily {c.category(name)} else {None};
        self.sensors.set_classified(category.is_some());
        // Monitor 已按配置和场景计算过 PSI、电量与温控，不能用另一套历史算法覆盖。
        let meter_before=self.sensors.meter_summary();
        let mut sample=self.sensors.step_prepared(&p.root,self.parsed.as_ref(),ts,off,daily,changed);
        if game && confirmed && !has_app_mode && !off && !boot && sample.stat_power=="handback" && c.enabled("FAS_ENABLED")
            && c.opted("FAS_OBSERVE") && c.fields.get("FAS_OBSERVE")==Some("0") {
            self.sensors.game_guards(&p.root,ts,&mut sample);
        }
        let mut ai=[0;3];
        if daily && mode!=Mode::Full && !camera && !focus.overlay {
            let row=self.overrides.limits(name);
            if row!=[0;3] {
                let verified=focus.source=="window" || {
                    let f=self.foreground.sample_with_game(&p.root,mono_ms(),true,|pkg|c.is_game(pkg));
                    f.source=="window" && !f.overlay && f.confirmed && f.screen_on==Some(true) && f.package==focus.package
                };
                if verified {ai=row.map(|v|v as i32);}
                else {self.foreground.invalidate();}
            }
        }
        let frame=Frame{screen_off:off,camera,mode,category,profile_ok:self.overrides.profile_ok(),ai,
            temp_m:sample.temperature_milli,thermal_steps:sample.thermal_steps,
            battery_cut:sample.battery_cut,smart_gpu:sample.smart_gpu,smart_cpu:sample.smart_cpu,
            dynamic_delta:sample.delta,exact_khz:sample.smart_max_khz};
        let mut input=Input{now:mono_ms(),screen:focus.screen_on,package:focus.package,confirmed,
            source:focus.source,boot,camera:scan,frame,sample,overlay_valid:self.overrides.verified && !focus.overlay};
        if let Err(lit)=self.foreground.recheck(&p.root){
            // A torn foreground is not necessarily a torn display. Discard
            // all identity-derived privileges, including a second AI query.
            input.confirmed=false;input.overlay_valid=false;input.package=None;
            input.source="sys".into();input.screen=lit.filter(|_|focus.screen_on==Some(true));
            input.frame.ai=[0;3];
        }
        self.sleep_events.observe(p,input.screen,input.sample.charging);
        let delay=if input.screen==Some(false) {
            let light=sample.stat_power=="off" && (0..i64::from(c.idle_current_ma)).contains(&sample.current_ma);
            self.idle_cycles=if light {self.idle_cycles.saturating_add(1)}else{0};
            let off_ms=off_period(c,self.idle_cycles,local_time().map(|tm|tm.tm_hour))*1000;
            if c.enabled("THREAD_ALLOC") || c.enabled("THREAD_ALLOC_GAME") {
                off_ms.min(c.fields.number("THREAD_SCAN_SEC",2,30,8)*1000)
            } else {off_ms}
        }else{self.idle_cycles=0;if game {410}else{350}};
        // Keep the existing failure-count semantics when the config changes
        // while slow foreground/sensor reads are in progress.
        let valid=Config::identity(p)==identity;
        let panel=if valid && input.screen==Some(false) && input.sample.stat_power=="off" && d.refresh_sleep(p) {
            self.foreground.dark_panel(&p.root)
        }else{None};
        // A torn focus or invalidated generation must not credit this interval.
        if !valid || ts<=0 || input.screen.is_none() || (!off && (game || camera || scan || focus.overlay
            || !input.confirmed || changed || gaming || boot || !eligible)) {
            self.sensors.discard_meter_interval(meter_before);
        }
        d.meter_frame(self.sensors.meter_summary());
        if new_generation {d.daily_boundary();}
        if valid {d.advance_usage(p,ts,&input);}
        d.record_daily(ts,valid,&input);
        d.window_causes(self.foreground.window_causes());
        let tick_end=mono_ms();d.cost_sample(tick_end,tick_end.saturating_sub(now));
        d.watch_panel(panel);
        d.watch_hint(p,valid && input.screen==Some(true) && self.foreground.has_hint());
        d.sampled(p,&input,valid)?;
        if changed || !valid || new_generation || verify_idle {d.cancel_pace();}
        if valid {d.publish_usage(p,ts,&input);}
        if d.current_scene()==Scene::Recovery {return Ok(500);}
        // Budget from start to start, not a full sleep after several window queries.
        if game {
            if let Some(interval)=d.game_interval() {
                let spent=mono_ms().saturating_sub(input.now).clamp(0,1000) as i32;
                return Ok((interval-spent).max(80));
            }
        }
        Ok(delay)
    }
}

pub(crate) fn local_time()->Option<libc::tm>{
    // Android's localtime_r uses the system timezone even on env_clear restart.
    let mut tm=std::mem::MaybeUninit::<libc::tm>::uninit();
    // SAFETY: the time pointer and output live until return. Only read on success.
    unsafe {
        let t=libc::time(std::ptr::null_mut());
        if t<0 || libc::localtime_r(&t,tm.as_mut_ptr()).is_null(){return None;}
        Some(tm.assume_init())
    }
}
fn off_period(c:&Config,cycles:i32,hour:Option<i32>)->i32 {
    let base=if cycles>=c.idle_hold {c.idle_interval}else{c.soff_interval};
    let (start,end)=(c.quiet_start,c.quiet_end);
    let night=hour.is_some_and(|h| if start>end {h>=start || h<end}else{(start..end).contains(&h)});
    if c.quiet_night && night {base.max(c.quiet_night_s)}else{base}
}

pub(crate) fn run(p:&Paths)->io::Result<()> {
    if lifecycle::paused(p) {println!("paused");return Ok(());}
    if lifecycle::upgrade_pending(p) || lifecycle::blocked(p){return Err(io::ErrorKind::PermissionDenied.into());}
    let mut daemon=Daemon::claim(p)?;
    let mut sampler=Sampler::default();
    let result=(||->io::Result<()> {
        if daemon.device().topology()?.is_empty(){return Err(io::ErrorKind::NotFound.into());}
        while !daemon.stopping(){
            let delay=sampler.observe(p,&mut daemon)?;
            // Long patrols only defer full sampling. Poll the cheap stop,
            // power and config signals separately. BOOTTIME includes suspend.
            let deadline=elapsed_ms().saturating_add(i64::from(delay));
            let mut left=delay;
            let mut merged=false;
            let mut extended=false;
            while !daemon.stopping() {
                let part=if daemon.active_trial(){daemon.dynamic_wait()}else{left.min(1600)};
                let sleeping=daemon.sleeping();
                let wakes=daemon.wake_count();
                let lost=daemon.event_loss();
                let mask=daemon.idle_mask(p,part)?;
                let edge=daemon.foreground_edge();
                if daemon.active_trial(){
                    let uncertain=mask!=0 || edge==Some(true) || lost!=daemon.event_loss();
                    if daemon.continue_dynamic(p,&sampler.foreground,&mut sampler.sensors,uncertain)? {continue;}
                    if edge==Some(true){sampler.foreground.invalidate();sampler.strict_edge=true;}
                    break;
                }
                if edge==Some(true){daemon.cancel_pace();sampler.foreground.invalidate();sampler.strict_edge=true;break;}
                if wakes!=daemon.wake_count() || lost!=daemon.event_loss() || mask!=0 {daemon.cancel_pace();}
                // A single-domain early signal can only be merged up to the
                // *original* 350 ms deadline. A second event always goes full.
                if !merged && delay==350 && !sleeping && !daemon.stopping()
                    && elapsed_ms()<deadline && !daemon.idle_changed(p)
                    && (if mask!=0 {daemon.redundant_vote(p,mask,mono_ms(),&sampler.foreground)}
                        else if daemon.wake_count()!=wakes {daemon.harmless_wake(p,&sampler.foreground)}
                        else {edge==Some(false) && daemon.may_absorb_sibling(p,&sampler.foreground)}) {
                    left=deadline.saturating_sub(elapsed_ms()).clamp(0, i64::from(part)) as i32;
                    if left>0 {daemon.count_merge();merged=true;continue;}
                }
                if sleeping && !daemon.sleeping() {
                    sampler.sleep_events.observe(p,None,false);
                    break;
                }
                // Recheck at the original 350 ms mark. On a quiet frame, only
                // extend the poll; no query, sensor integration or actuator may
                // run using old focus. Any event ends this second slice early.
                if delay==350 && !extended && !merged && !sleeping && mask==0 && edge.is_none()
                    && wakes==daemon.wake_count() && lost==daemon.event_loss() && !daemon.stopping()
                    && daemon.can_checkpoint() && elapsed_ms()>=deadline
                    && daemon.defer_window(p,&sampler.foreground,mono_ms()) {
                    extended=true;merged=true;
                    left=deadline.saturating_add(i64::from(crate::daemon::pace::EXTRA))
                        .saturating_sub(elapsed_ms()).clamp(0,i64::from(crate::daemon::pace::EXTRA)) as i32;
                    if left>0 {continue;}
                }
                if delay<=1600 || daemon.stopping() {break;}
                // Deep sleep must exit on power even with CHG_UNCAP disabled.
                // Reuse this sample for the cap patrol rather than probing twice.
                let plugged=sf_sensors::charging_now(&p.root);
                if plugged!=Some(false) {sampler.sensors.interrupt_meter();}
                if plugged==Some(true) {sampler.sleep_events.observe(p,Some(false),true);}
                // Do not postpone a first restore. Only the one confirmed,
                // previously submitted and still externally tied CPU row can
                // take this shortcut. No previous screen value grants work.
                if !sleeping && !daemon.stopping() && mask==0 && edge.is_none()
                    && wakes==daemon.wake_count() && lost==daemon.event_loss()
                    && daemon.repeat_checkpoint(p,plugged,&sampler.foreground) {
                    left=(deadline-elapsed_ms()).clamp(0,i64::from(left-part)) as i32;
                    if left==0 {break;}
                    continue;
                }
                if daemon.patrol_due(p,plugged) || daemon.idle_changed(p) {break;}
                // Sleep prevention is never weakened. Only an already released
                // machine can avoid the full RPC on *intermediate* wait slices.
                // Full observe will revalidate power even for the same panel.
                let hint=plugged==Some(false) && daemon.passive_dark()
                    && sampler.foreground.idle_dark_hint(&p.root);
                if hint {daemon.note_dark_hint();}
                if !hint && !sampler.foreground.still_dark(&p.root,mono_ms()) {
                    daemon.end_sleep(p,"screen")?;
                    sampler.sleep_events.observe(p,None,false);
                    break;
                }
                if daemon.sleeping() && !sampler.foreground.deep_idle() {
                    daemon.end_sleep(p,"idle_exit_or_busy")?;
                    sampler.sleep_events.observe(p,None,false);
                    break;
                }
                left=(deadline-elapsed_ms()).clamp(0,i64::from(left-part)) as i32;
                if left==0 {break;}
            }
        }
        Ok(())
    })();
    sampler.sleep_events.observe(p,None,false);
    // Do not let an error in sampling, event polling or status publication skip handback.
    // Recovery must never depend on archive I/O. Save the last published snapshot after release.
    daemon.finish_recording(p)?;
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::Fields;
    #[test]
    fn every_night_window_and_idle_boundary(){
        let mut c=Config::parse(Fields::parse("SOFF_INTERVAL=45\nIDLE_INTERVAL=90\nQUIET_NIGHT_S=600\n"));
        for start in 0..24 {for end in 0..24 {for hour in 0..24 {
            c.quiet_start=start;c.quiet_end=end;
            let night=(hour+24-start)%24 < (end+24-start)%24;
            for n in 0..=3 {
                let base=if n>=2 {90}else{45};
                assert_eq!(off_period(&c,n,Some(hour)),if night {600}else{base});
                assert_eq!(off_period(&c,n,None),base);
            }
        }}}
    }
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
