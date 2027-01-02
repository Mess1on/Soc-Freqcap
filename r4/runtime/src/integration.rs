// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0
//! Run the actual coordinator on per-test synthetic policies. No live root.
use crate::{daemon::{Daemon, Input, Scene},lifecycle,mono_ms,Paths};
use std::{fs,io,path::PathBuf,sync::atomic::{AtomicU64,Ordering},os::unix::fs::DirBuilderExt};
const C:&str="sys/devices/system/cpu/cpufreq";
const G:&str="sys/class/kgsl/kgsl-3d0/max_gpuclk";
const CONF:&str="STRATEGY=cap\nCPU_PCT_BIG=46\nCPU_PCT_LITTLE=55\nGPU_PCT=70\nBOOT_FULL_S=0\nCPU_MIN_LOCK=1\nGOV_WALT_FOLLOW=1\nAPP_PROFILE=0\nFAS_ENABLED=0\nCPUMAX_HALF_STEP=0\n";
struct Mirror(Paths);
impl Drop for Mirror {fn drop(&mut self){let _=fs::remove_dir_all(&self.0.root);}}
impl Mirror {
    fn new()->io::Result<Self>{
        static N:AtomicU64=AtomicU64::new(0);
        let root=std::env::temp_dir().join(format!("soc-r4-run-{}-{}",std::process::id(),N.fetch_add(1,Ordering::Relaxed)));
        fs::DirBuilder::new().mode(0o700).create(&root)?;
        let m=Self(Paths::at(&root.canonicalize()?));
        for (id,mask,min,max,table) in [(0,"0-5",787200,3628800,"384000 787200 1536000 1900800 1996800 2112000 3628800"),(6,"6 7",883200,4608000,"768000 883200 1632000 2112000 2438400 4396800 4608000")] {
            for (file,value) in [("scaling_min_freq",min),("scaling_max_freq",max),("cpuinfo_max_freq",max),("cpuinfo_min_freq",if id==0{384000}else{768000}),("cpuinfo_cur_freq",1497600)] {
                m.put(&format!("{C}/policy{id}/{file}"),&value.to_string())?;
            }
            for (k,v) in [("related_cpus",mask),("scaling_available_frequencies",table),("scaling_governor","walt")] {m.put(&format!("{C}/policy{id}/{k}"),v)?;}
        }
        for cpu in 0..8 {m.put(&format!("sys/devices/system/cpu/cpu{cpu}/cpu_capacity"),if cpu<6 {"792"} else {"1024"})?;}
        m.put(G,"900000000")?;
        m.put(&G.replace("max_gpuclk","gpu_available_frequencies"),"900000000 600000000 300000000")?;
        m.put(&G.replace("max_gpuclk","min_gpuclk"),"300000000")?;
        m.put("data/adb/soc_freqcap/socfreq.conf",CONF)?;
        m.put("data/adb/soc_freqcap/games.txt","dev.game\n")?;
        m.put("data/adb/soc_freqcap/app_modes.conf","dev.full=full\n")?;
        m.put("proc/sys/walt/sched_high_perf_cluster_freq_cap","1234567 2147483647\n")?;
        m.put("proc/sys/kernel/random/boot_id","11111111-2222-3333-4444-555555555555\n")?;
        fs::create_dir_all(m.0.runtime.parent().unwrap())?;
        Ok(m)
    }
    fn put(&self,relative:&str,v:&str)->io::Result<()>{
        let path:PathBuf=self.0.root.join(relative);
        fs::DirBuilder::new().mode(0o700).recursive(true).create(path.parent().unwrap())?;
        fs::write(path,v)
    }
    fn check(&self,l:&str,b:&str,g:&str){
        let value=|p:&str|fs::read_to_string(self.0.root.join(p)).unwrap().trim().to_owned();
        for (id,max,min) in [(0,l,"787200"),(6,b,"883200")] {
            assert_eq!(value(&format!("{C}/policy{id}/scaling_max_freq")),max);
            assert_eq!(value(&format!("{C}/policy{id}/scaling_min_freq")),min);
            assert_eq!(value(&format!("{C}/policy{id}/scaling_governor")),"walt");
        }
        assert_eq!(value(G),g);
        assert_eq!(value(&G.replace("max_gpuclk","min_gpuclk")),"300000000");
        assert_eq!(value("proc/sys/walt/sched_high_perf_cluster_freq_cap"),"1234567 2147483647");
        assert!(!self.0.runtime.join("soc-walt.saved").exists());
    }
    fn tick(&self,d:&mut Daemon,name:&str,delta:i64)->io::Result<String>{
        self.tick_at(d,name,mono_ms()+delta)
    }
    fn tick_at(&self,d:&mut Daemon,name:&str,now:i64)->io::Result<String>{
        let ok=d.prepare(&self.0).is_some();
        let input=Input{now,screen:Some(true),package:Some(name.into()),confirmed:true,source:"window".into(),..Input::default()};
        d.sampled(&self.0,&input,ok)
    }
}

#[test]
fn r3_downonly_then_game_and_full()->io::Result<()>{
    for scene in ["dev.game","dev.full"] {
        let m=Mirror::new()?;let mut d=Daemon::claim(&m.0)?;
        assert!(Daemon::claim(&m.0).is_err());
        let first=m.tick(&mut d,"dev.daily",50)?;
        for line in ["state=normal","cap_cpu_writes=2","cap_gpu_writes=1","cpu_goal_6=2112000","cpu_goal_0=1900800","cpu_min_khz_6=883200","gpu_result=matched","fas_api=2","cminw=0"] {
            assert!(first.lines().any(|s|s==line),"missing {line}: {first}");
        }
        m.check("1900800","2112000","600000000");
        fs::write(m.0.config(),CONF.replace("=46","=54").replace("=55","=56").replace("=70","=100"))?;
        // Include the interval between wake and sampling: `permitted` must be
        // false during a config change, but Max must remain at the lower cap.
        d.idle_once(&m.0,0)?;
        m.check("1900800","2112000","600000000");
        let status=m.tick(&mut d,"dev.daily",500)?;
        for line in ["cap_cpu_writes=2","cap_gpu_writes=1","cpu_result_6=lower","cpu_goal_6=2438400"] {
            assert!(status.lines().any(|s|s==line),"missing {line}: {status}");
        }
        m.check("1900800","2112000","600000000");
        m.put(&format!("{C}/policy0/scaling_max_freq"),"1536000")?;
        let off=m.tick(&mut d,scene,900)?;
        let expected=if scene=="dev.game" {"state=game\nreason=game\n"} else {"state=full\nreason=app_full\n"};
        assert!(off.contains(expected) && off.contains("cap_events=off\n"));
        // External lower MAX0 is retired as overridden, never raised by handoff;
        // CPU6 and GPU still restore to their exact baselines.
        contains_all(&off,&["handoff_pending=0","handoff_external_overridden=1","handoff_matched=2"]);
        m.check("1536000","4608000","900000000");
        m.put(&format!("{C}/policy0/scaling_max_freq"),"3628800")?;
        assert!(d.finish()?.is_empty());
        m.check("3628800","4608000","900000000");
    } Ok(())
}
#[test]
fn interrupted_then_recover_and_pause()->io::Result<()>{
    let m=Mirror::new()?;
    {let mut d=Daemon::claim(&m.0)?;m.tick(&mut d,"dev.daily",0)?;}
    m.check("1900800","2112000","600000000");
    assert!(m.0.runtime.join("caps.saved").is_file());
    let d=Daemon::claim(&m.0)?;m.check("3628800","4608000","900000000");d.finish()?;
    lifecycle::request_stop(&m.0,false)?;
    assert!(lifecycle::paused(&m.0));
    assert_eq!(crate::dispatch(&m.0,&["start".into()]),Some(0));
    assert_eq!(crate::dispatch(&m.0,&["uninstall".into()]),Some(0));
    assert!(!lifecycle::paused(&m.0));Ok(())
}
#[test]
fn config_fault_does_not_authorize_stale_targets()->io::Result<()>{
    let m=Mirror::new()?;let mut d=Daemon::claim(&m.0)?;m.tick(&mut d,"dev.daily",0)?;
    fs::write(m.0.config(),"STRATEGY=cap\nSTRATEGY=smart\n")?;
    for i in 1..=3 {m.tick(&mut d,"dev.daily",i*500)?;assert_eq!(d.current_scene(),Scene::Recovery);}
    m.check("3628800","4608000","900000000");assert!(d.finish()?.is_empty());Ok(())
}

impl Mirror {
    fn kin() -> io::Result<Self> {
        let m=Self::new()?;
        m.put("sys/class/backlight/panel0-backlight/brightness","100\n")?;
        m.put("dev/cpuset/top-app/cgroup.procs","33\n")?;
        m.put("proc/33/cmdline","dev.daily\0")?;
        m.put("sys/class/power_supply/battery/capacity","68\n")?;
        m.put("sys/class/power_supply/battery/status","Discharging\n")?;
        m.put("sys/class/thermal/thermal_zone1/type","cpu-0\n")?;
        m.put("sys/class/thermal/thermal_zone1/temp","45000\n")?;
        let pid=std::process::id();
        m.put(&format!("proc/{pid}/comm"),"socfreqd\n")?;
        m.put("proc/self/exe","fixture")?;
        fs::hard_link(m.0.root.join("proc/self/exe"),m.0.root.join(format!("proc/{pid}/exe")))?;
        Ok(m)
    }
    fn observe(&self,d:&mut Daemon,s:&mut crate::service::Sampler)->io::Result<String>{
        s.observe(&self.0,d)?;
        let text=fs::read_to_string(self.0.status())?;
        assert!(text.len()<=8191);
        let mut keys=std::collections::BTreeSet::new();
        for line in text.lines().filter(|l|!l.is_empty()) {
            let (k,_)=line.split_once('=').unwrap();
            assert!(keys.insert(k),"duplicate {k}");
        }
        Ok(text)
    }
}
fn contains_all(text:&str,want:&[&str]) {
    for &line in want {assert!(text.lines().any(|v|v==line),"missing {line}: {text}");}
}
fn no_kin_write(text:&str) {
    assert!(!text.contains("kin_tune_axes=1") && !text.contains("smart_tuning_protocol=2"),"{text}");
}

#[test]
fn charging_handoff_and_unplug_resume()->io::Result<()> {
    for mode in ["cap", "smart"] {
        let m=Mirror::kin()?;
        let cfg=CONF.replace("STRATEGY=cap", &format!("STRATEGY={mode}"));
        fs::write(m.0.config(),&cfg)?;
        let mut d=Daemon::claim(&m.0)?;
        let mut s=crate::service::Sampler::default();
        let bat="sys/class/power_supply/battery/status";
        let start=m.observe(&mut d,&mut s)?;
        contains_all(&start,&["state=normal","chg=0"]);
        if mode=="cap" {m.check("1900800","2112000","600000000");}
        for status in ["Charging\n","Full\n"] {
            m.put(bat,status)?;
            contains_all(&m.observe(&mut d,&mut s)?,&["state=full","reason=charging","chg=1","handoff_pending=0","game_cap=0"]);
            m.check("3628800","4608000","900000000");
        }
        m.put(bat,"Discharging\n")?;
        contains_all(&m.observe(&mut d,&mut s)?,&["state=normal","chg=0"]);
        fs::write(m.0.config(),format!("{cfg}CHG_UNCAP=0\n"))?;
        m.put(bat,"Charging")?;
        contains_all(&m.observe(&mut d,&mut s)?,&["state=normal","chg=1"]);
        assert!(d.finish()?.is_empty());
        let mut d=Daemon::claim(&m.0)?;
        let disabled=m.observe(&mut d,&mut s)?;
        contains_all(&disabled,&["state=normal","chg=1"]);
        if mode=="cap" {m.check("1900800","2112000","600000000");}
        fs::write(m.0.config(),format!("{cfg}CHG_UNCAP=1\n"))?;
        contains_all(&m.observe(&mut d,&mut s)?,&["state=full","reason=charging"]);
        m.check("3628800","4608000","900000000");
        assert!(d.finish()?.is_empty());
    }
    Ok(())
}

#[test]
fn kin_loaded_matches_probe_profile_and_overlay_race()->io::Result<()> {
    use crate::{active, stamp};
    let m=Mirror::kin()?;
    m.put("data/adb/modules/soc_freqcap/app_categories.conf","video=dev.daily\n")?;
    m.put("data/adb/soc_freqcap/defaults/app_categories.conf","video_cpu=55\n")?;
    m.put("data/adb/soc_freqcap/defaults/app_categories_bal.conf","video_cpu=45\n")?;
    let cfg=format!("{CONF}PERF_STRENGTH=75\nKIN_PROFILE_active=fast\nKIN_PROFILE_fast_little=1536000\nKIN_PROFILE_fast_big=1632000\nKIN_PROFILE_fast_gpu=600\n");
    fs::write(m.0.config(),cfg)?;
    let mut d=Daemon::claim(&m.0)?;
    let mut s=crate::service::Sampler::default();
    let text=m.observe(&mut d,&mut s)?;
    let id=[m.0.config(),m.0.module.join("app_categories.conf"),m.0.data.join("defaults/app_categories_bal.conf"),
        m.0.data.join("games.txt"),m.0.data.join("app_modes.conf")].map(|p|format!("{:x}",stamp(&p))).join(":");
    contains_all(&text,&[&format!("kin_loaded={id}"),"kin_profile=fast","kin_protocol=3","kin_fresh=1",
        "kin_cpu0=0,384000,3628800,1536000,1536000,0,0,0","kin_cpu1=6,768000,4608000,1632000,1632000,0,0,0",
        "kin_tune_axes=1","gpu_cap=630000000,600000000,600000000,1,0","gpu_result=matched","fgtype=2","src=category"]);
    assert!(!text.contains("smart_tuning_protocol=") && !text.contains("kin_curve"));
    m.check("1536000","1632000","600000000");
    let probe=format!("cap {} {id}\n",std::process::id());
    assert_eq!(active(&m.0,true),Some(probe));
    m.put("data/adb/soc_freqcap/ai_app_caps_cap.conf","dev.other=35:40:30\n")?;
    assert!(active(&m.0,true).is_none());
    m.observe(&mut d,&mut s)?;
    assert!(active(&m.0,true).is_some());
    m.put("data/adb/soc_freqcap/app_categories.conf","video=dev.daily\n")?;
    assert!(active(&m.0,true).is_none());
    assert_eq!(active(&m.0,false).as_deref(),Some("cap\n"));
    let t=m.observe(&mut d,&mut s)?;
    assert!(!t.contains(&format!("kin_loaded={id}")));
    assert!(d.finish()?.is_empty());
    m.check("3628800","4608000","900000000");
    Ok(())
}

#[test]
fn kin_headroom_ignores_legacy_thresholds()->io::Result<()> {
    // Even 44% of the BIG peak is above the LITTLE goal: isolate headroom
    // from direct vendor clamps on the voting axis.
    for (hr,soft,hard) in [(70,0,0),(69,1,0),(45,1,0),(44,1,1)] {
        let m=Mirror::kin()?;
        fs::write(m.0.config(),format!("{CONF}FSM_HR_SOFT=1\nFSM_HR_HARD=99\n"))?;
        m.put("sys/module/msm_performance/parameters/cpu_max_freq",&format!("0:{}",46_080*hr))?;
        let mut d=Daemon::claim(&m.0)?;
        let text=m.observe(&mut d,&mut crate::service::Sampler::default())?;
        contains_all(&text,&[&format!("hr={hr}"),"hrv=1",&format!("hrs={soft}"),&format!("hrh={hard}")]);
        if hr==70 {contains_all(&text,&["kin_tune_axes=1"]);} else {no_kin_write(&text);}
        assert!(d.finish()?.is_empty());
    }
    Ok(())
}

#[test]
fn inferred_game_keeps_max_capped_but_listed_game_hands_back()->io::Result<()> {
    let m=Mirror::kin()?;
    let cfg=format!("{}FSM_LEARN=1\nFSM_BOUNDS=1\nFSM_BATTERY_BIAS=0\nFSM_LEARN_PROGRESS=-1\nFSM_LEARN_RATE=80\n",CONF.replace("STRATEGY=cap","STRATEGY=smart"));
    fs::write(m.0.config(),&cfg)?;
    m.put("sys/class/kgsl/kgsl-3d0/gpu_busy_percentage","95")?;
    let mut d=Daemon::claim(&m.0)?;
    m.tick(&mut d,"dev.daily",0)?;
    m.check("1900800","2112000","600000000");
    let mut sensors=sf_sensors::Monitor::default();
    let at=crate::service::elapsed_ms();
    let mut sample=sf_sensors::Sample::default();
    // Six sustained GPU readings, then two confirmations. Keep the CPU
    // deltas valid so the FSM, not missing evidence, vetoes Kin.
    for i in 0..8 {
        let line=format!("{} 0 0 {}",100+20*i,100+80*i);
        m.put("proc/stat",&format!("cpu0 {line}\ncpu6 {line}\n"))?;
        sample=sensors.step(&m.0.root,&cfg,at-(7-i)*1500,false,true,false);
    }
    let frame=crate::policy::Frame{smart_cpu:sample.smart_cpu,smart_gpu:sample.smart_gpu,
        exact_khz:sample.smart_max_khz,temp_m:sample.temperature_milli,..Default::default()};
    let input=Input{now:mono_ms()+500,screen:Some(true),package:Some("dev.daily".into()),
        confirmed:true,source:"window".into(),frame,sample,overlay_valid:true,..Input::default()};
    let text=d.sampled(&m.0,&input,true)?;
    contains_all(&text,&["state=normal","reason=-","fsm=5","fsmw=0","smart_gpu=95","smart_cpu=20",
        "kin_fresh=1","kin_external=0","cpu_result_0=matched","cpu_result_6=matched","gpu_result=matched"]);
    no_kin_write(&text);
    m.check("1900800","2112000","600000000");
    contains_all(&m.tick(&mut d,"dev.game",1000)?,&["state=game","reason=game"]);
    m.check("3628800","4608000","900000000");
    assert!(d.finish()?.is_empty());Ok(())
}

#[test]
fn kin_smart_uses_real_curves_and_protections()->io::Result<()> {
    let m=Mirror::kin()?;
    let cfg=format!("{}FSM_LEARN=1\nFSM_BOUNDS=1\nFSM_BATTERY_BIAS=42\nFSM_LEARN_PROGRESS=753\nFSM_LEARN_RATE=0\nFSM_CPU_LIGHT_OTHER=55\nFSM_CPU_LIGHT_BIG=46\nFSM_GPU_LIGHT=70\n",CONF.replace("STRATEGY=cap","STRATEGY=smart"));
    fs::write(m.0.config(),&cfg)?;
    let mut d=Daemon::claim(&m.0)?;
    let mut s=crate::service::Sampler::default();
    // Prime real CPU deltas and the two-observation LIGHT confirmation.
    let at=crate::service::elapsed_ms();
    for i in 0..3 {
        let line=format!("{} 0 0 {}",100+20*i,100+80*i);
        m.put("proc/stat",&format!("cpu0 {line}\ncpu6 {line}\n"))?;
        if i<2 {s.sensors.step(&m.0.root,&cfg,at-3000+i*1500,false,true,false);}
    }
    let text=m.observe(&mut d,&mut s)?;
    contains_all(&text,&["fsm=1","fsmw=0","alpha=542","smart_cpu=20","learn_gen=0","learn_note=paused",
        "kin_tune_axes=1","smart_tuning_protocol=2","battery_bias=42","learn_progress=753","learning_weight=753","learn_rate=0"]);
    let curves=sf_sensors::kin_curves([(384000,3628800),(768000,4608000)],542).unwrap();
    for (i,[l,b,g]) in curves.into_iter().enumerate(){
        contains_all(&text,&[&format!("kin_curve{i}={l},{b},{g}")]);
    }
    m.check("1900800","2112000","600000000");
    // Only battery temperature changes: a cached CPU/GPU sample must not
    // mask charging heat or leave it latched after cooling/unplugging.
    m.put("sys/class/power_supply/battery/status","Charging")?;
    m.put("sys/class/power_supply/battery/temp","414")?;
    contains_all(&m.observe(&mut d,&mut s)?,&["chg=1","kin_hot=0","alpha=542"]);
    m.put("sys/class/power_supply/battery/temp","415")?;
    let charging=m.observe(&mut d,&mut s)?;
    contains_all(&charging,&["chg=1","temp=45","kin_hot=1","alpha=800","kin_lowbat=0"]);
    no_kin_write(&charging);
    m.put("sys/class/power_supply/battery/status","Discharging")?;
    contains_all(&m.observe(&mut d,&mut s)?,&["chg=0","kin_hot=0","alpha=542"]);
    m.put("sys/module/msm_performance/parameters/cpu_max_freq","0:1200000 6:2112000")?;
    let vote=m.observe(&mut d,&mut s)?;
    contains_all(&vote,&["hrs=1","hrh=1"]);no_kin_write(&vote);
    m.put("sys/class/power_supply/battery/capacity","12")?;
    m.put("sys/class/thermal/thermal_zone1/temp","80000")?;
    let hot=m.observe(&mut d,&mut s)?;
    contains_all(&hot,&["kin_hot=1","kin_lowbat=1"]);no_kin_write(&hot);
    fs::write(m.0.config(),format!("{cfg}FSM_LEARN_RATE=100\n"))?;
    let dup=m.observe(&mut d,&mut s)?;
    no_kin_write(&dup);assert!(!dup.contains("learn_rate="));
    m.put("proc/33/cmdline","dev.game\0")?;
    let game=m.observe(&mut d,&mut s)?;
    contains_all(&game,&["reason=game","kin_fresh=0","fgtype=0"]);no_kin_write(&game);
    assert!(d.finish()?.is_empty());Ok(())
}

const MONITOR: &str = "com.omarea.vtools";
const WM: &str = "dev/soc_freqcap/dumpsys_window";
fn monitor_dump(target: &str) -> String {
    let float = if target == MONITOR { String::new() } else {
        format!("* Task{{a A=10399:{MONITOR} visible=true visibleRequested=true mode=freeform}}\n")
    };
    format!("Display: mDisplayId=0\nmCurrentFocus=Window{{a u0 {MONITOR}/.Panel}}\nmFocusedApp=ActivityRecord{{b u0 {target}/.Main}}\n{float}* Task{{c A=10399:{target} visible=true visibleRequested=true mode=fullscreen}}\nmTopFullscreenOpaqueWindowState=Window{{d u0 {target}/.Main}}\n")
}

#[test]
fn scene_fullscreen_is_daily_but_overlay_cannot_authorize_kin() -> io::Result<()> {
    for (other, reason) in [("dev.game", "game"), ("dev.full", "app_full")] {
        let m = Mirror::kin()?;
        m.put("proc/33/cmdline", "com.omarea.vtools\0")?;
        m.put(WM, &monitor_dump(MONITOR))?;
        let mut d = Daemon::claim(&m.0)?;
        let mut sampler = crate::service::Sampler::default();
        for iteration in 0..3 {
            // Follow the actual service loop. A second immediate observe() lands
            // in the 150 ms per-policy guard following the initial write.
            if iteration > 0 { d.idle_once(&m.0, 350)?; }
            let full = m.observe(&mut d, &mut sampler)?;
            contains_all(&full, &["state=normal", "fg=com.omarea.vtools", "fgsrc=window", "cpu_result_0=matched", "cpu_result_6=matched", "gpu_result=matched", "cap_cpu_writes=2", "cap_gpu_writes=1"]);
            m.check("1900800", "2112000", "600000000");
        }
        m.put(WM, &monitor_dump("dev.daily"))?;
        let under = m.observe(&mut d, &mut sampler)?;
        contains_all(&under, &["state=normal", "fg=dev.daily", "fgsrc=underlay", "kin_fresh=0", "cap_cpu_writes=2", "cap_gpu_writes=1"]);
        no_kin_write(&under);
        m.check("1900800", "2112000", "600000000");
        m.put(WM, &monitor_dump(other))?;
        let handoff = m.observe(&mut d, &mut sampler)?;
        contains_all(&handoff, &[&format!("reason={reason}"), "handoff_pending=0"]);
        m.check("3628800", "4608000", "900000000");
        if other == "dev.game" {
            m.put(WM, &monitor_dump("dev.daily"))?;
            contains_all(&m.observe(&mut d, &mut sampler)?, &["reason=game"]);
            m.check("3628800", "4608000", "900000000");
        }
        assert!(d.finish()?.is_empty());
    }
    Ok(())
}

#[test]
fn focus_gap_neither_restores_nor_writes_and_is_bounded() -> io::Result<()> {
    let m = Mirror::new()?;
    let mut d = Daemon::claim(&m.0)?;
    // Tie the scripted gaps to the sample time, not to how long the fixture I/O took.
    let at = mono_ms();
    m.tick_at(&mut d, "dev.daily", at)?;
    for dt in [1, 440, 880] {
        let text = d.sampled(&m.0, &Input { now: at + dt, ..Input::default() }, true)?;
        contains_all(&text, &["state=unknown", "screen=unknown", "reason=focus_wait", "cpu_control=pending", "kin_fresh=0", "cap_cpu_writes=2", "cap_gpu_writes=1"]);
        no_kin_write(&text);
        m.check("1900800", "2112000", "600000000");
    }
    let resumed = m.tick_at(&mut d, "dev.chat", at + 1050)?;
    contains_all(&resumed, &["state=normal", "cpu_result_6=matched", "cap_cpu_writes=2", "cap_gpu_writes=1"]);
    let at = at+1050;
    let miss = |dt| Input { now: at + dt, screen: Some(true), ..Input::default() };
    contains_all(&d.sampled(&m.0, &miss(300), true)?, &["reason=focus_wait"]);
    m.put(&format!("{C}/policy6/scaling_max_freq"), "1632000")?;
    contains_all(&d.sampled(&m.0, &miss(1100), true)?, &["reason=focus_wait"]);
    m.check("1900800", "1632000", "600000000");
    contains_all(&d.sampled(&m.0, &miss(1700), true)?, &["reason=unknown"]);
    m.check("3628800", "1632000", "900000000");
    m.put(&format!("{C}/policy6/scaling_max_freq"), "2112000")?;
    assert!(d.finish()?.is_empty());
    Ok(())
}

#[test]
fn gpu_transition_respects_system_floor_then_recaps_without_touching_min() -> io::Result<()> {
    let m = Mirror::new()?;
    let mut d = Daemon::claim(&m.0)?;
    let at = mono_ms();
    m.tick_at(&mut d, "dev.daily", at)?;
    let min = G.replace("max_gpuclk", "min_gpuclk");
    // The platform can replace a limit and raise Min while launching a window.
    m.put(G, "900000000")?;
    m.put(&min, "700000000")?;
    let miss = Input { now:at+200, ..Input::default() };
    let gap = d.sampled(&m.0, &miss, true)?;
    contains_all(&gap, &["reason=focus_wait", "cap_gpu_writes=1"]);
    no_kin_write(&gap);
    let held = m.tick_at(&mut d, MONITOR, at+400)?;
    contains_all(&held, &["gpu_result=floor", "gpu_goal=600000000", "cap_gpu_writes=1"]);
    no_kin_write(&held);
    assert_eq!(fs::read_to_string(m.0.root.join(&min))?, "700000000");
    assert_eq!(fs::read_to_string(m.0.root.join(G))?, "900000000");
    m.put(&min, "300000000")?;
    // The device writer has a real monotonic anti-chatter guard after a write.
    std::thread::sleep(std::time::Duration::from_millis(210));
    let restored = m.tick_at(&mut d, MONITOR, at+700)?;
    contains_all(&restored, &["gpu_result=matched", "cap_gpu_writes=2"]);
    m.check("1900800", "2112000", "600000000");
    m.put(G, "300000000")?;
    contains_all(&m.tick_at(&mut d, MONITOR, at+1000)?, &["gpu_result=lower", "cap_gpu_writes=2"]);
    assert!(d.finish()?.is_empty());
    m.check("3628800", "4608000", "300000000");
    Ok(())
}

#[test]
fn real_handoff_preempts_transient_hold() -> io::Result<()> {
    for (name, reason) in [("dev.game", "game"), ("dev.full", "app_full"), ("dev.camera", "camera"), ("dev.dark", "screen")] {
        let m = Mirror::new()?;
        let mut d = Daemon::claim(&m.0)?;
        let at=mono_ms();
        m.tick_at(&mut d, "dev.daily", at)?;
        let miss = Input { now:at+200, ..Input::default() };
        contains_all(&d.sampled(&m.0, &miss, true)?, &["reason=focus_wait"]);
        let input = Input { now:mono_ms()+400, screen:Some(reason!="screen"), package:(reason!="screen").then(||name.to_owned()),
            confirmed:true, camera:reason=="camera", source:"window".into(), ..Input::default() };
        contains_all(&d.sampled(&m.0, &input, true)?, &[&format!("reason={reason}")]);
        m.check("3628800", "4608000", "900000000");
        assert!(d.finish()?.is_empty());
    }
    Ok(())
}

#[test]
fn screen_policy_matrix_uses_real_observer() -> io::Result<()> {
    for policy in ["cap", "uncap"] {
        for mode in ["global", "keep", "soff", "full", "game"] {
            let m=Mirror::kin()?;
            fs::write(m.0.config(),format!("{CONF}SCREEN_POLICY={policy}\n"))?;
            let pkg=if mode=="game" {"dev.game"}else{"dev.daily"};
            m.put("proc/33/cmdline",pkg)?;
            m.put(WM,&format!("mCurrentFocus=Window{{1 u0 {pkg}/.Main}}\n"))?;
            m.put("data/adb/soc_freqcap/app_modes.conf",&format!("dev.daily={mode}\n"))?;
            let mut d=Daemon::claim(&m.0)?;
            let mut s=crate::service::Sampler::default();
            let lit=m.observe(&mut d,&mut s)?;
            if mode=="game" { contains_all(&lit,&["state=game","reason=game","soff_game=0","game_pkg=dev.game"]); }
            if mode=="full" { contains_all(&lit,&["state=full","reason=app_full"]); }
            m.put("sys/class/backlight/panel0-backlight/brightness","0\n")?;
            m.put("dev/soc_freqcap/dumpsys_power","mWakefulness=Asleep\n")?;
            for _ in 0..2 {
                let off=m.observe(&mut d,&mut s)?;
                contains_all(&off,&["screen=off","fg=-","game_pkg=-","kin_fresh=0"]);
                no_kin_write(&off);
                let keep=mode=="keep" || (policy=="cap" && mode=="global");
                if keep {
                    contains_all(&off,&["state=normal","soff_keep=1","soff_game=0"]);
                    m.check("1900800","2112000","600000000");
                }else{
                    if mode=="game" {
                        contains_all(&off,&["state=game","soff_game=1","reason=game"]);
                        println!("DARK_FRAME_BEGIN\n{off}DARK_FRAME_END");
                    }else{contains_all(&off,&["state=full","reason=screen","soff_game=0"]);}
                    m.check("3628800","4608000","900000000");
                }
            }
            assert!(d.finish()?.is_empty());
            m.check("3628800","4608000","900000000");
        }
    }
    Ok(())
}

#[test]
fn bad_gpu_never_hides_owner_or_authorizes_write() -> io::Result<()> {
    for raw in [None,Some(""),Some("300000000 300000000"),Some("invalid"),Some("0 1"),Some("900000000 600000000 300000000")] {
        let m=Mirror::kin()?;
        let t=G.replace("max_gpuclk","gpu_available_frequencies");
        if let Some(v)=raw {m.put(&t,v)?;} else {fs::remove_file(m.0.root.join(t))?;}
        let mut d=Daemon::claim(&m.0)?;
        let frame=m.observe(&mut d,&mut crate::service::Sampler::default())?;
        let report=crate::export::report(&m.0,false)?;
        contains_all(&report,&["alive=1","cpu_6=4608000"]);
        if raw.is_some_and(|v|v.starts_with('9')) {
            contains_all(&report,&["gpu_ok=1"]);
        }else{
            contains_all(&report,&["gpu_ok=0"]);no_kin_write(&frame);
            m.check("1900800","2112000","900000000");
        }
        assert!(d.finish()?.is_empty());
    }
    Ok(())
}

#[test]
fn incomplete_scene_transaction_never_loads() -> io::Result<()> {
    let m=Mirror::new()?;
    let p=&m.0;
    for f in ["games.txt","app_categories.conf","app_modes.conf"] {
        let mark=p.data.join(".scene.pending");
        fs::create_dir(&mark)?;
        fs::write(p.data.join(f),"dev.example\n")?;
        assert!(crate::config::Config::load(p).is_err());
        assert_eq!(crate::config::Config::identity(p)[0],0);
        fs::remove_dir(mark)?;
        assert!(crate::config::Config::load(p).is_ok());
    }
    Ok(())
}

#[test]
fn optional_controls_require_consent_and_release_on_game_or_crash() -> io::Result<()> {
    let m=Mirror::new()?;
    let boost="sys/class/kgsl/kgsl-3d0/min_pwrlevel";
        m.put("sys/class/kgsl/kgsl-3d0/num_pwrlevels","3")?;
    let up=format!("{C}/policy0/walt/up_rate_limit_us");
    let cpu=|i|format!("sys/devices/system/cpu/cpu{i}/online");
    m.put("sys/devices/system/cpu/present","0-7")?;
    m.put("sys/devices/system/cpu/online","0-7")?;
    m.put(boost,"1")?;m.put(&up,"200")?;
    for i in [0,6,7]{m.put(&cpu(i),"1")?;}
    let legacy=format!("{CONF}KERNEL_TUNE=2\nGPU_BOOST_OFF=1\nBIG_OFFLINE=1\n");
    let opt=format!("{legacy}R4_OPT_KERNEL_TUNE=1\nR4_OPT_GPU_BOOST_OFF=1\nR4_OPT_GPU_FLOORS=1\nR4_OPT_BIG_OFFLINE=1\n");
    fs::write(m.0.config(),&legacy)?;
    let state=||[boost.to_owned(),up.clone(),cpu(0),cpu(6),cpu(7)].map(|f|fs::read_to_string(m.0.root.join(f)).unwrap().trim().to_string());
    let mut d=Daemon::claim(&m.0)?;
    let s=m.tick(&mut d,"dev.daily",10)?;
    contains_all(&s,&["r4_boost=1","r4_kernel=1","r4_offline=1"]);
    assert_eq!(state(),["1","200","1","1","1"]);
    fs::write(m.0.config(),&opt)?;
    let checking=m.tick(&mut d,"dev.daily",40)?;
    contains_all(&checking,&["gbo=checking","gbo_detail=settling"]);
    let s=m.tick(&mut d,"dev.daily",440)?;
    contains_all(&s,&["gbo=active","kt_active=1","r4_offline_state=offline"]);
    assert_eq!(state(),["2","750","1","0","0"]);
    assert!(m.0.runtime.join("controls.saved").exists());
    drop(d);
    let mut d=Daemon::claim(&m.0)?;
    assert_eq!(state(),["1","200","1","1","1"]);
    m.tick(&mut d,"dev.daily",100)?;
    m.put(&up,"320")?;
    m.tick(&mut d,"dev.game",400)?;
    assert_eq!(state(),["1","320","1","1","1"]);
    assert!(!m.0.runtime.join("controls.saved").exists());
    d.finish()?; Ok(())
}

#[test]
fn custom_tuning_and_foreign_offline_are_independent() -> io::Result<()> {
    let m=Mirror::new()?;
    m.put("sys/devices/system/cpu/present","0-7")?;
    m.put("sys/devices/system/cpu/online","0-6")?;
    for (cpu,v) in [(6,"1"),(7,"0")] {m.put(&format!("sys/devices/system/cpu/cpu{cpu}/online"),v)?;}
    let dir=format!("{C}/policy0/walt");
    let knobs=["up_rate_limit_us","down_rate_limit_us","hispeed_load"];
    for (k,v) in knobs.iter().zip(["0","0","90"]) {m.put(&format!("{dir}/{k}"),v)?;}
    let values=||knobs.map(|k|fs::read_to_string(m.0.root.join(format!("{dir}/{k}"))).unwrap().trim().to_owned());
    let cfg=format!("{CONF}KERNEL_TUNE=3\nR4_OPT_KERNEL_TUNE=1\nKT_UP1=630\nKT_DN1=1200\nKT_HISPEED=85\nBIG_OFFLINE=1\nR4_OPT_BIG_OFFLINE=1\n");
    fs::write(m.0.config(),cfg)?;
    let mut d=Daemon::claim(&m.0)?;
    let s=m.tick(&mut d,"dev.daily",30)?;
    contains_all(&s,&["kt_active=1","r4_offline_state=blocked"]);
    assert_eq!(values(),["630","1200","85"]);
    m.put(&format!("{dir}/hispeed_load"),"87")?;
    m.tick(&mut d,"dev.full",510)?;
    assert_eq!(values(),["0","0","87"]);
    for (id,v) in [(6,"1"),(7,"0")] {
        assert_eq!(fs::read_to_string(m.0.root.join(format!("sys/devices/system/cpu/cpu{id}/online")))?.trim(),v);
    }
    assert!(d.finish()?.is_empty());Ok(())
}

#[test]
fn prime_min_caps_only_max_and_respects_a_higher_floor() -> io::Result<()> {
    let m=Mirror::new()?;
    m.put("sys/devices/system/cpu/present","0-7")?;
    fs::write(m.0.config(),format!("{CONF}BIG_MIN=1\nR4_OPT_BIG_MIN=1\n"))?;
    let mut d=Daemon::claim(&m.0)?;
    let s=m.tick(&mut d,"dev.daily",10)?;
    contains_all(&s,&["r4_min_state=floor","cpu_max_khz_6=2112000","cpu_min_khz_6=883200"]);
    m.put(&format!("{C}/policy6/scaling_min_freq"),"768000")?;
    let s=m.tick(&mut d,"dev.daily",300)?;
    contains_all(&s,&["r4_min_state=active","cpu_max_khz_6=768000","cpu_min_khz_6=768000"]);
    fs::write(m.0.config(),CONF)?;
    let s=m.tick(&mut d,"dev.daily",700)?;
    contains_all(&s,&["cpu_max_khz_6=2112000","cpu_min_khz_6=768000"]);
    assert!(d.device().owns_cpu_request(6));
    d.finish()?;
    assert_eq!(fs::read_to_string(m.0.root.join(format!("{C}/policy6/scaling_max_freq")))?.trim(),"4608000");
    Ok(())
}

#[test]
fn smart_thermal_edge_and_fas_reload_are_visible_next_patrol() -> io::Result<()> {
    let m = Mirror::kin()?;
    let mut d = Daemon::claim(&m.0)?;
    let mut s = crate::service::Sampler::default();
    let enabled = CONF.replace("FAS_ENABLED=0", "FAS_ENABLED=1");
    let smart = enabled.replace("STRATEGY=cap", "STRATEGY=smart");
    contains_all(&m.observe(&mut d, &mut s)?, &["fas_state=off", "temp=45"]);
    fs::write(m.0.config(), &enabled)?;
    contains_all(&m.observe(&mut d, &mut s)?, &["fas_state=waiting", "fas_reason=not_game"]);
    fs::write(m.0.config(), &smart)?;
    contains_all(&m.observe(&mut d, &mut s)?, &["fas_state=smart", "temp=45"]);
    m.put("sys/class/thermal/thermal_zone1/temp", "80000")?;
    let hot = m.observe(&mut d, &mut s)?;
    contains_all(&hot, &["temp=80", "kin_hot=1"]);
    no_kin_write(&hot);
    fs::write(m.0.config(), format!("{smart}FAS_ENABLED=1\n"))?;
    contains_all(&m.observe(&mut d, &mut s)?, &["fas_state=off"]);
    assert!(d.finish()?.is_empty());
    Ok(())
}

#[test]
fn limiter_without_ai_uses_live_floor_and_withdraws_to_base() -> io::Result<()> {
    let m=Mirror::new()?;
    let base=CONF.replace("CPU_PCT_LITTLE=55","CPU_PCT_LITTLE=56");
    fs::write(m.0.config(),format!("{base}LIMITER=1\nR4_OPT_LIMITER=1\nR4_OPT_DYNAMIC=1\n"))?;
    m.put(&format!("{C}/policy0/cpuinfo_cur_freq"),"1996800")?;
    m.put("proc/pressure/cpu","some avg10=0.00 total=1000\n")?;
    let mut d=Daemon::claim(&m.0)?;
    let mut input=Input{now:mono_ms(),screen:Some(true),package:Some("dev.daily".into()),
        confirmed:true,source:"window".into(),..Input::default()};
    input.sample.stat_power="on";
    input.sample.psi_pct=0;
    for i in 1..=5 {
        m.put("proc/stat",&dynamic_stat(i))?;
        assert!(d.prepare(&m.0).is_some());
        d.sampled(&m.0,&input,true)?;
        m.check(if i<5 {"1996800"}else{"1900800"},"2112000","600000000");
        input.now+=1000;
    }
    fs::write(m.0.config(),base)?;
    assert!(d.prepare(&m.0).is_some());
    d.sampled(&m.0,&input,true)?;
    m.check("1996800","2112000","600000000");
    assert!(d.finish()?.is_empty());
    m.check("3628800","4608000","900000000");
    Ok(())
}

#[test]
fn limiter_rejects_next_opp_at_live_floor_without_ai() -> io::Result<()> {
    let m=Mirror::new()?;
    let base=CONF.replace("CPU_PCT_LITTLE=55","CPU_PCT_LITTLE=56");
    fs::write(m.0.config(),format!("{base}LIMITER=1\nR4_OPT_LIMITER=1\nR4_OPT_DYNAMIC=1\n"))?;
    // 硬件下限 384000，但在用下限正好为下一档；即使负载平稳也不得试压。
    let dir=format!("{C}/policy0");
    m.put(&format!("{dir}/scaling_min_freq"),"1900800")?;
    m.put(&format!("{dir}/cpuinfo_cur_freq"),"1996800")?;
    m.put("proc/pressure/cpu","some avg10=0.00 total=1000\n")?;
    let mut d=Daemon::claim(&m.0)?;
    let mut input=Input{now:mono_ms(),screen:Some(true),package:Some("dev.daily".into()),
        confirmed:true,source:"window".into(),..Input::default()};
    input.sample.stat_power="on";
    input.sample.psi_pct=0;
    for i in 1..=8 {
        m.put("proc/stat",&dynamic_stat(i))?;
        assert!(d.prepare(&m.0).is_some());
        let s=d.sampled(&m.0,&input,true)?;
        contains_all(&s,&["cpu_min_khz_0=1900800","cpu_max_khz_0=1996800","cpu_goal_0=1996800","lim=0"]);
        input.now+=1000;
    }
    assert!(d.finish()?.is_empty());
    assert_eq!(fs::read_to_string(m.0.root.join(format!("{dir}/scaling_min_freq")))?.trim(),"1900800");
    Ok(())
}

#[test]
fn opt_in_offline_and_boost_hand_back_on_screen_off_full_and_stop() -> io::Result<()> {
    for exit in ["screen", "full", "stop", "camera", "disable"] {
        let m=Mirror::new()?;
        let boost="sys/class/kgsl/kgsl-3d0/min_pwrlevel";
        m.put("sys/class/kgsl/kgsl-3d0/num_pwrlevels","3")?;
        let online=|id|format!("sys/devices/system/cpu/cpu{id}/online");
        m.put("sys/devices/system/cpu/present","0-7")?;
        m.put("sys/devices/system/cpu/online","0-7")?;
        m.put(boost,"1")?;
        for id in [0,6,7] {m.put(&online(id),"1")?;}
        let opt=format!("{CONF}GPU_BOOST_OFF=1\nR4_OPT_GPU_BOOST_OFF=1\nR4_OPT_GPU_FLOORS=1\nBIG_OFFLINE=1\nR4_OPT_BIG_OFFLINE=1\n");
        fs::write(m.0.config(),&opt)?;
        let mut d=Daemon::claim(&m.0)?;
        let first=m.tick(&mut d,"dev.daily",10)?;
        contains_all(&first,&["gbo=checking","r4_offline_state=offline"]);
        let s=m.tick(&mut d,"dev.daily",410)?;
        contains_all(&s,&["gbo=active","r4_offline_state=offline"]);
        let values=|| [boost.to_owned(),online(6),online(7)].map(|path|fs::read_to_string(m.0.root.join(path)).unwrap().trim().to_string());
        assert_eq!(values(),["2","0","0"]);
        if exit!="stop" {
            if exit=="disable" {fs::write(m.0.config(),CONF)?;}
            let input=Input{now:mono_ms()+900,screen:Some(exit!="screen"),camera:exit=="camera",
                package:Some(if exit=="full" {"dev.full"}else{"dev.daily"}.into()),confirmed:true,..Input::default()};
            let ok=d.prepare(&m.0).is_some();
            let s=d.sampled(&m.0,&input,ok)?;
            contains_all(&s,&["gbo=off","r4_offline_state=off"]);
            assert_eq!(values(),["1","1","1"],"{exit}");
        }
        assert!(d.finish()?.is_empty());
        assert_eq!(values(),["1","1","1"],"{exit}");
        assert!(!m.0.runtime.join("controls.saved").exists());
    }
    Ok(())
}

#[test]
fn random_external_cpumax_drop_waits_then_only_writes_max() -> io::Result<()> {
    let m=Mirror::kin()?;
    let cfg=format!("{CONF}CPUMAX_RANDOM_DROP_PCT=10\nCPUMAX_RANDOM_WAIT_MIN_S=10\nCPUMAX_RANDOM_WAIT_MAX_S=10\n");
    fs::write(m.0.config(),&cfg)?;
    // The module target is 46%/55%; external cpumax is at hardware max.
    let mut d=Daemon::claim(&m.0)?;
    let mut s=crate::service::Sampler::default();
    m.put(WM,"mCurrentFocus=Window{a u0 dev.daily/.Main}\n")?;
    let first=m.observe(&mut d,&mut s)?;
    contains_all(&first,&["state=normal","cpu_result_0=matched","cpu_result_6=matched"]);
    m.check("1900800","2112000","600000000");
    // A platform raise ends dwell; a fresh ordinary pass starts a new baseline.
    m.put(&format!("{C}/policy0/scaling_max_freq"),"3628800")?;
    m.put(&format!("{C}/policy6/scaling_max_freq"),"4608000")?;
    let raised=m.observe(&mut d,&mut s)?;
    contains_all(&raised,&["cpu_goal_0=1900800","cpu_goal_6=2112000","cpu_submitted_0=1",
        "cpu_submitted_6=1","cap_cpu_writes=4"]);
    std::thread::sleep(std::time::Duration::from_millis(220));
    let restored=m.observe(&mut d,&mut s)?;
    contains_all(&restored,&["cpu_goal_0=1900800","cpu_goal_6=2112000","cpu_result_0=matched","cpu_result_6=matched","cap_cpu_writes=4"]);
    m.check("1900800","2112000","600000000");
    let switched=m.tick(&mut d,"dev.other",900)?;
    contains_all(&switched,&["cap_cpu_writes=4"]);
    m.check("1900800","2112000","600000000");
    assert_eq!(fs::read_to_string(m.0.root.join(format!("{C}/policy0/scaling_min_freq")))?.trim(),"787200");
    assert_eq!(fs::read_to_string(m.0.root.join(format!("{C}/policy6/scaling_min_freq")))?.trim(),"883200");
    // Only after Max is back at the module target does the random timer start.
    let _waiting=m.observe(&mut d,&mut s)?;
    let at=crate::service::elapsed_ms();
    let input=Input{now:at+10_100,screen:Some(true),package:Some("dev.daily".into()),confirmed:true,source:"window".into(),..Input::default()};
    let after=d.sampled(&m.0,&input,true)?;
    let goal0=after.lines().find_map(|x|x.strip_prefix("cpu_goal_0=")).unwrap().parse::<i64>().unwrap();
    let goal6=after.lines().find_map(|x|x.strip_prefix("cpu_goal_6=")).unwrap().parse::<i64>().unwrap();
    assert!((1_000_000..=1_900_800).contains(&goal0));
    assert!((1_000_000..=2_112_000).contains(&goal6));
    assert_eq!(fs::read_to_string(m.0.root.join(format!("{C}/policy0/scaling_min_freq")))?.trim(),"787200");
    assert_eq!(fs::read_to_string(m.0.root.join(format!("{C}/policy6/scaling_min_freq")))?.trim(),"883200");
    assert!(d.finish()?.is_empty());
    Ok(())
}

#[test]
fn screen_off_does_not_create_new_half_step_or_random_write() -> io::Result<()> {
    let m=Mirror::kin()?;
    let cfg=CONF.replace("CPUMAX_HALF_STEP=0", "CPUMAX_HALF_STEP=1")
        + "CPUMAX_RANDOM_DROP_PCT=10\nCPUMAX_RANDOM_WAIT_MIN_S=10\nCPUMAX_RANDOM_WAIT_MAX_S=10\nSCREEN_POLICY=cap\n";
    fs::write(m.0.config(),&cfg)?;
    m.put(WM,"mCurrentFocus=Window{a u0 dev.daily/.Main}\n")?;
    let mut d=Daemon::claim(&m.0)?;
    let mut s=crate::service::Sampler::default();
    let lit=m.observe(&mut d,&mut s)?;
    contains_all(&lit,&["state=normal","screen=on","cap_cpu_writes=2","cap_gpu_writes=1"]);
    m.check("2112000","2438400","600000000");
    m.put("sys/class/backlight/panel0-backlight/brightness","0\n")?;
    m.put("dev/soc_freqcap/dumpsys_power","mWakefulness=Dozing\n")?;
    contains_all(&m.observe(&mut d,&mut s)?,&["screen=off","soff_keep=1"]);
    m.put(&format!("{C}/policy0/scaling_max_freq"),"3628800")?;
    m.put(&format!("{C}/policy6/scaling_max_freq"),"4608000")?;
    m.put(G,"900000000")?;
    // Go well beyond the post-submit guard and the random dwell deadline.
    let now=mono_ms();
    for dt in [350,30_000,120_000] {
        let off=d.sampled(&m.0,&Input{now:now+dt,screen:Some(false),..Input::default()},true)?;
        contains_all(&off,&["screen=off","soff_keep=1","cap_cpu_writes=2","cap_gpu_writes=1"]);
        m.check("3628800","4608000","900000000");
    }
    d.idle_once(&m.0,210)?; // GPU post-write guard uses the real monotonic clock.
    let wake=m.tick(&mut d,"dev.daily",120_350)?;
    contains_all(&wake,&["cpu_result_0=pending","cpu_gate_0=ramp","cpu_gate_6=ramp","cap_cpu_writes=4"]);
    m.check("2112000","2438400","600000000");
    let other=m.tick(&mut d,"dev.other",121_000)?;
    contains_all(&other,&["cpu_result_0=pending","cpu_plan_0=1996800","cpu_gate_0=ramp","cpu_result_6=matched","cap_cpu_writes=6"]);
    m.check("1996800","2112000","600000000");
    let stable=m.tick(&mut d,"dev.other",121_500)?;
    contains_all(&stable,&["cpu_result_0=matched","cpu_result_6=matched","cap_cpu_writes=7"]);
    m.check("1900800","2112000","600000000");
    assert!(d.finish()?.is_empty());
    m.check("3628800","4608000","900000000");
    Ok(())
}


// Controlled clock for the coordinator only; no sleeps, random ranges or
// hand-injected successful outcomes. Drive the real writer on a Mirror.
fn daily_at(m: &Mirror, d: &mut Daemon, now: i64) -> io::Result<String> {
    let valid = d.prepare(&m.0).is_some();
    d.sampled(&m.0, &Input { now, screen: Some(true), package: Some("dev.daily".into()),
        confirmed: true, source: "window".into(), ..Input::default() }, valid)
}

fn random_mirror(candidate: bool) -> io::Result<Mirror> {
    let m = Mirror::new()?;
    fs::write(m.0.config(), format!("{CONF}CPUMAX_RANDOM_DROP_PCT=10\nCPUMAX_RANDOM_WAIT_MIN_S=10\nCPUMAX_RANDOM_WAIT_MAX_S=10\n"))?;
    if candidate {
        for (id, table) in [
            (0, "384000 787200 1536000 1785600 1900800 1996800 2112000 3628800"),
            (6, "768000 883200 1632000 1977600 2112000 2438400 4396800 4608000")
        ] { m.put(&format!("{C}/policy{id}/scaling_available_frequencies"), table)?; }
    }
    Ok(m)
}

#[test]
fn continuous_owned_dwell_drops_once_and_restores_original_nodes() -> io::Result<()> {
    let m = random_mirror(true)?;
    let mut d = Daemon::claim(&m.0)?;
    let t = mono_ms();
    for i in 0..10 {
        let status = daily_at(&m, &mut d, t+i*1000)?;
        contains_all(&status, &["cpu_result_6=matched", "cap_cpu_writes=2"]);
        m.check("1900800", "2112000", "600000000");
    }
    let due = daily_at(&m, &mut d, t+10_000)?;
    contains_all(&due, &["control_action=apply", "cpu_plan_6=1977600", "cpu_goal_6=2112000",
        "cpu_device_6=applied", "cpu_submitted_6=1", "cpu_convergence_6=extra",
        "cpu_result_6=lower", "cpu_plan_0=1785600", "cap_cpu_writes=4"]);
    no_kin_write(&due);
    m.check("1785600", "1977600", "600000000");
    let later = daily_at(&m, &mut d, t+11_000)?;
    contains_all(&later, &["cap_cpu_writes=4", "cpu_submitted_6=0", "cpu_device_6=lower"]);
    m.check("1785600", "1977600", "600000000");
    let game = m.tick(&mut d, "dev.game", 12_000)?;
    contains_all(&game, &["control_action=handoff", "cpu_plan_6=0", "handoff_pending=0"]);
    m.check("3628800", "4608000", "900000000");
    assert!(d.finish()?.is_empty());
    Ok(())
}

fn quiet_tick(m: &Mirror, d: &mut Daemon, t: i64, step: i64, pkg: &str, hot: u32) -> io::Result<String> {
    let previous = fs::read_to_string(m.0.root.join("proc/stat")).unwrap_or_default();
    let mut stat = String::new();
    for id in 0..8 {
        let line = previous.lines().find(|l| l.starts_with(&format!("cpu{id} ")));
        let (mut busy, mut idle) = (100_i64, 100_i64);
        if let Some(line) = line {
            let mut words = line.split_ascii_whitespace();
            words.next();
            busy = words.next().unwrap_or("100").parse().unwrap();
            words.next(); words.next();
            idle = words.next().unwrap_or("100").parse().unwrap();
        }
        let burst = if hot & (1 << id) != 0 { 90 } else { 0 };
        busy += 5 + burst;
        idle += 95 - burst;
        stat.push_str(&format!("cpu{id} {busy} 0 0 {idle}\n"));
    }
    m.put("proc/stat", &stat)?;
    let valid = d.prepare(&m.0).is_some();
    let sample = sf_sensors::Sample { stat_power: "on", power_mw: 1500, temperature_milli: 43000,
        measured_ms: Some(crate::service::elapsed_ms()), psi_pct: 0, fsm: 1, cpu_busy: 4,
        peak: 4, ..Default::default() };
    d.sampled(&m.0, &Input { now:t+step*1000, screen:Some(true), package:Some(pkg.into()),
        confirmed:true, source:"window".into(), sample, overlay_valid:true, ..Input::default() }, valid)
}

#[test]
fn random_drop_evidence_requires_quiet_sample_and_resets_on_unknown() -> io::Result<()> {
    let m = random_mirror(true)?;
    fs::write(m.0.config(), format!("{CONF}CPUMAX_RANDOM_DROP_PCT=10\nCPUMAX_RANDOM_WAIT_MIN_S=10\nCPUMAX_RANDOM_WAIT_MAX_S=10\nCPUMAX_RANDOM_EVIDENCE=1\n"))?;
    let mut d = Daemon::claim(&m.0)?;
    let t = mono_ms();
    let first = quiet_tick(&m, &mut d, t, 0, "dev.daily", 0)?;
    contains_all(&first, &["rnd_ev=0", "rnd_why=warmup", "cpu_result_6=matched"]);
    // Keep every gap below 1500 ms. Bad evidence alone must cancel the due drop.
    for i in 1..=10 {
        let s = quiet_tick(&m, &mut d, t, i, "dev.daily", 0)?;
        contains_all(&s, &["rnd_ev=1", "rnd_why=ok", "cap_cpu_writes=2"]);
    }
    let unknown = d.sampled(&m.0, &Input {now:t+11_000, screen:Some(true), confirmed:true,
        source:"window".into(), package:Some("dev.daily".into()), overlay_valid:true, ..Input::default()}, true)?;
    contains_all(&unknown, &["rnd_ev=0", "rnd_why=power_unknown", "cpu_submitted_6=0"]);
    m.check("1900800", "2112000", "600000000");
    for i in 12..=22 {
        let s = quiet_tick(&m, &mut d, t, i, "dev.daily", 0)?;
        contains_all(&s, &[if i==12 {"rnd_why=warmup"} else {"rnd_why=ok"}, "cap_cpu_writes=2"]);
        m.check("1900800", "2112000", "600000000");
    }
    let due = quiet_tick(&m, &mut d, t, 23, "dev.daily", 0)?;
    contains_all(&due, &["cpu_plan_6=1977600", "cpu_device_6=applied",
        "cpu_convergence_6=extra", "cap_cpu_writes=4"]);
    m.check("1785600", "1977600", "600000000");
    let dark = d.sampled(&m.0, &Input {now:t+24_000, screen:Some(false), ..Input::default()}, true)?;
    contains_all(&dark, &["control_action=hold", "rnd_ev=0", "rnd_why=inactive", "cap_cpu_writes=4"]);
    m.check("1785600", "1977600", "600000000");
    let game = m.tick_at(&mut d, "dev.game", t+25_000)?;
    contains_all(&game, &["control_action=handoff", "rnd_ev=0", "rnd_why=inactive"]);
    m.check("3628800", "4608000", "900000000");
    assert!(d.finish()?.is_empty());
    Ok(())
}

#[test]
fn strict_dwell_rechecks_the_deadline_and_is_bound_to_foreground() -> io::Result<()> {
    for (case, why) in [("switch", "warmup"), ("busy", "cpu_busy"), ("reset", "load_unknown"),
                        ("partial", "load_unknown"), ("extra", "load_unknown"), ("missing", "load_unknown")] {
        let m = random_mirror(true)?;
        fs::write(m.0.config(), fs::read_to_string(m.0.config())? + "CPUMAX_RANDOM_EVIDENCE=1\n")?;
        let mut d = Daemon::claim(&m.0)?;
        let t = mono_ms();
        for i in 0..=10 {
            let s = quiet_tick(&m, &mut d, t, i, "dev.first", 0)?;
            contains_all(&s, &["cap_cpu_writes=2", if i==0 {"rnd_why=warmup"} else {"rnd_why=ok"}]);
        }
        let due = match case {
            "busy" => quiet_tick(&m, &mut d, t, 11, "dev.first", u32::MAX)?,
            "switch" => quiet_tick(&m, &mut d, t, 11, "dev.next", 0)?,
            _ => {
                if case=="missing" {fs::remove_file(m.0.root.join("proc/stat"))?;}
                else {
                    let mut stat=String::new();
                    let count=match case {"partial"=>7, "extra"=>9, _=>8};
                    for id in 0..count {
                        let ticks=if case=="reset" && id==6 {"1 0 0 1"} else {"155 0 0 1145"};
                        stat.push_str(&format!("cpu{id} {ticks}\n"));
                    }
                    m.put("proc/stat", &stat)?;
                }
                let sample = sf_sensors::Sample { stat_power:"on", power_mw:1500, temperature_milli:43000,
                    measured_ms:Some(crate::service::elapsed_ms()), psi_pct:0, ..Default::default() };
                d.sampled(&m.0, &Input {now:t+11_000, screen:Some(true), confirmed:true,
                    source:"window".into(), package:Some("dev.first".into()), sample, overlay_valid:true, ..Input::default()}, true)?
            }
        };
        contains_all(&due, &[&format!("rnd_why={why}"), "rnd_ev=0", "cap_cpu_writes=2"]);
        m.check("1900800", "2112000", "600000000");
        assert!(d.finish()?.is_empty());
    }
    Ok(())
}

#[test]
fn random_evidence_flag_off_keeps_legacy_timer_only_behavior() -> io::Result<()> {
    let m = random_mirror(true)?;
    let mut d = Daemon::claim(&m.0)?;
    let t = mono_ms();
    for i in 0..10 {
        let status = daily_at(&m, &mut d, t + i * 1000)?;
        contains_all(&status, &["rnd_ev=0", "rnd_why=off", "cpu_result_6=matched"]);
        m.check("1900800", "2112000", "600000000");
    }
    let due = daily_at(&m, &mut d, t + 10_000)?;
    contains_all(&due, &["cpu_plan_6=1977600", "cpu_convergence_6=extra", "cap_cpu_writes=4"]);
    m.check("1785600", "1977600", "600000000");
    assert!(d.finish()?.is_empty());
    Ok(())
}

#[test]
fn evidence_never_blocks_hard_caps_or_reports_a_stale_success() -> io::Result<()> {
    for (flag, why) in [("1", "inactive"), ("bad", "bad_config"), ("0\nCPUMAX_RANDOM_EVIDENCE=1", "bad_config")] {
        let m = random_mirror(true)?;
        let raw = fs::read_to_string(m.0.config())?;
        fs::write(m.0.config(), format!("{raw}CPUMAX_RANDOM_EVIDENCE={flag}\n"))?;
        let mut d = Daemon::claim(&m.0)?;
        let t = mono_ms();
        for i in 0..=12 {
            let s = daily_at(&m, &mut d, t + i * 1000)?;
            contains_all(&s, &[&format!("rnd_why={why}"), "rnd_ev=0", "cap_cpu_writes=2"]);
            m.check("1900800", "2112000", "600000000");
        }
        m.put(&format!("{C}/policy0/scaling_max_freq"), "3628800")?;
        let recap = daily_at(&m, &mut d, t+13_000)?;
        contains_all(&recap, &["cpu_submitted_0=1", "cpu_gate_0=recap", "cap_cpu_writes=3"]);
        m.check("1900800", "2112000", "600000000");
        let changed=m.tick_at(&mut d,"dev.other",t+14_000)?;
        contains_all(&changed, &["cpu_submitted_0=0", "cpu_submitted_6=0", "cap_cpu_writes=3"]);
        m.check("1900800", "2112000", "600000000");
        assert!(d.finish()?.is_empty());
    }
    Ok(())
}

#[test]
fn gap_resets_dwell_and_sparse_opps_never_overshoot() -> io::Result<()> {
    for candidate in [false, true] {
        let m = random_mirror(candidate)?;
        let mut d = Daemon::claim(&m.0)?;
        let t = mono_ms();
        daily_at(&m, &mut d, t)?;
        // 10.1 s in one jump must restart, not expire, the continuous dwell.
        for i in 0..10 {
            let s = daily_at(&m, &mut d, t+10_100+i*1000)?;
            contains_all(&s, &["cap_cpu_writes=2", "cpu_submitted_6=0"]);
            m.check("1900800", "2112000", "600000000");
        }
        let due = daily_at(&m, &mut d, t+20_100)?;
        if candidate {
            contains_all(&due, &["cap_cpu_writes=4", "cpu_convergence_6=extra"]);
            m.check("1785600", "1977600", "600000000");
        } else {
            contains_all(&due, &["cap_cpu_writes=2", "cpu_submitted_6=0"]);
            m.check("1900800", "2112000", "600000000");
        }
        assert!(d.finish()?.is_empty());
        m.check("3628800", "4608000", "900000000");
    }
    Ok(())
}

#[test]
fn equal_external_cap_never_starts_a_random_request() -> io::Result<()> {
    let m = random_mirror(true)?;
    m.put(&format!("{C}/policy6/scaling_max_freq"), "2112000")?;
    let mut d = Daemon::claim(&m.0)?;
    let t = mono_ms();
    for i in 0..=11 {
        let row = daily_at(&m, &mut d, t+i*1000)?;
        contains_all(&row, &["cpu_submitted_6=0", "cpu_device_6=matched"]);
    }
    m.check("1785600", "2112000", "600000000");
    assert!(d.finish()?.is_empty());
    m.check("3628800", "2112000", "900000000");
    Ok(())
}

#[test]
fn layered_action_and_block_reason_are_distinct() -> io::Result<()> {
    use std::os::unix::fs::PermissionsExt;
    for (cause, high, phase) in [("floor", "4608000", "blocked"),
        ("locked", "4608000", "blocked"), ("pending", "4396801", "pending")] {
        let m = Mirror::new()?;
        let max = format!("{C}/policy6/scaling_max_freq");
        let min = format!("{C}/policy6/scaling_min_freq");
        m.put(&max, high)?;
        if cause == "floor" { m.put(&min,"2112000")?; }
        if cause == "locked" { fs::set_permissions(m.0.root.join(&max), fs::Permissions::from_mode(0o400))?; }
        let mut d = Daemon::claim(&m.0)?;
        let first = m.tick(&mut d,"dev.daily",0)?;
        contains_all(&first, &["control_action=apply", "cpu_goal_6=2112000", "cpu_result_6=pending",
            &format!("cpu_device_6={cause}"), &format!("cpu_convergence_6={phase}"), "cpu_submitted_6=0",
            "cpu_plan_0=1900800", "cpu_device_0=applied", "cpu_convergence_0=matched", "cpu_submitted_0=1",
            "gpu_plan=600000000", "gpu_device=applied", "gpu_convergence=matched", "gpu_submitted=1"]);
        assert_eq!(fs::read_to_string(m.0.root.join(&max))?.trim(), high);
        assert_eq!(fs::read_to_string(m.0.root.join(&min))?.trim(), if cause=="floor" {"2112000"} else {"883200"});
        no_kin_write(&first);
        assert!(d.finish()?.is_empty());
    }
    Ok(())
}

#[test]
fn stale_frames_cannot_replay_receipts_or_submit_a_new_step() -> io::Result<()> {
    let m = Mirror::new()?;
    fs::write(m.0.config(), CONF.replace("HALF_STEP=0", "HALF_STEP=1"))?;
    let mut d = Daemon::claim(&m.0)?;
    let t = mono_ms();
    let step = daily_at(&m, &mut d, t)?;
    contains_all(&step, &["control_action=apply", "cpu_goal_6=2112000", "cpu_plan_6=2438400",
        "cpu_device_6=applied", "cpu_result_6=pending", "cpu_convergence_6=pending"]);
    for (dt, screen) in [(350, Some(false)), (30_000, Some(false))] {
        let dark = d.sampled(&m.0, &Input { now:t+dt, screen, ..Input::default() }, true)?;
        contains_all(&dark, &["control_action=hold", "cpu_plan_6=0", "cpu_device_6=inactive",
            "cpu_convergence_6=hold", "cpu_submitted_6=0", "gpu_submitted=0", "cap_cpu_writes=2"]);
        m.check("2112000","2438400","600000000");
    }
    let game = d.sampled(&m.0, &Input { now:t+31_000, screen:Some(true),
        package:Some("dev.game".into()), source:"top".into(), confirmed:false, ..Input::default() }, true)?;
    contains_all(&game, &["state=game", "game_pkg=-", "control_action=handoff", "cpu_convergence_6=inactive"]);
    no_kin_write(&game);
    m.check("3628800", "4608000", "900000000");
    assert!(d.finish()?.is_empty());
    Ok(())
}

#[test]
fn short_focus_gap_and_partial_config_are_holds_not_handoffs() -> io::Result<()> {
    let m = Mirror::new()?;
    let mut d = Daemon::claim(&m.0)?;
    let t = mono_ms();
    daily_at(&m, &mut d, t)?;
    let gap = d.sampled(&m.0, &Input { now:t+500, ..Input::default() }, true)?;
    contains_all(&gap, &["control_action=hold", "reason=focus_wait", "cpu_submitted_0=0"]);
    fs::write(m.0.config(), "STRATEGY=cap\nSTRATEGY=smart\n")?;
    for i in 1..=3 {
        let status = daily_at(&m, &mut d, t+500+i*500)?;
        if i<3 {
            contains_all(&status, &["control_action=hold", "state=recovery", "gpu_submitted=0"]);
            m.check("1900800","2112000","600000000");
        } else {
            contains_all(&status, &["control_action=handoff", "state=recovery"]);
            m.check("3628800","4608000","900000000");
        }
    }
    assert!(d.finish()?.is_empty());
    Ok(())
}

#[test]
fn all_sixteen_axes_fit_the_status_budget() -> io::Result<()> {
    let m = Mirror::kin()?;
    for id in 0..16 {
        let dir = format!("{C}/policy{id}");
        for (key, val) in [("scaling_min_freq", "787200"), ("scaling_max_freq", "10000000"),
            ("cpuinfo_max_freq", "10000000"), ("cpuinfo_min_freq", "384000"),
            ("scaling_available_frequencies", "384000 787200 1900800 10000000"),
            ("cpuinfo_cur_freq", "10000000")] {
            m.put(&format!("{dir}/{key}"), val)?;
        }
        m.put(&format!("{dir}/related_cpus"), &id.to_string())?;
    }
    let mut d = Daemon::claim(&m.0)?;
    let status = m.observe(&mut d, &mut crate::service::Sampler::default())?;
    contains_all(&status, &["cpu_goal_15=1900800", "cpu_device_15=applied", "cap_cpu_writes=16", "fas_api=2"]);
    println!("STATUS_16_BYTES={}",status.len());
    assert!(d.finish()?.is_empty());
    Ok(())
}


#[test]
fn strict_extra_drop_is_validated_per_cluster() -> io::Result<()> {
    let m = random_mirror(true)?;
    fs::write(m.0.config(), fs::read_to_string(m.0.config())? + "CPUMAX_RANDOM_EVIDENCE=1\n")?;
    let mut d = Daemon::claim(&m.0)?;
    let t = mono_ms();
    for i in 0..=11 { load_at(&m, &mut d, t, i, "dev.daily", 0)?; }
    m.check("1785600", "1977600", "600000000");
    // Only cpu6 (policy6) is busy: retract its extra drop, keep policy0's.
    let s = load_at(&m, &mut d, t, 12, "dev.daily", 1 << 6)?;
    contains_all(&s, &["rnd_policy_6=cpu_busy", "rnd_policy_0=trial"]);
    m.check("1785600", "2112000", "600000000");
    // It stays retracted while quiet, then busy on cpu0 retracts policy0 only.
    load_at(&m, &mut d, t, 13, "dev.daily", 0)?;
    m.check("1785600", "2112000", "600000000");
    load_at(&m, &mut d, t, 14, "dev.daily", 1 << 0)?;
    m.check("1900800", "2112000", "600000000");
    assert!(d.finish()?.is_empty());
    m.check("3628800", "4608000", "900000000");
    Ok(())
}

fn load_at(m: &Mirror, d: &mut Daemon, t: i64, step: i64, pkg: &str, hot: u32) -> io::Result<String> {
    quiet_tick(m, d, t, step, pkg, hot)
}

#[test]
fn strict_trial_retracts_on_lost_evidence_while_legacy_keeps_it() -> io::Result<()> {
    for strict in [true, false] {
        let m = random_mirror(true)?;
        let cfg = format!("{}CPUMAX_RANDOM_EVIDENCE={}\n", fs::read_to_string(m.0.config())?, u8::from(strict));
        fs::write(m.0.config(), cfg)?;
        let mut d = Daemon::claim(&m.0)?;
        let t = mono_ms();
        for i in 0..=11 { load_at(&m, &mut d, t, i, "dev.daily", 0)?; }
        m.check("1785600", "1977600", "600000000");
        let s = d.sampled(&m.0, &Input {
            now: t + 12_000, screen: Some(true), package: Some("dev.daily".into()),
            confirmed: true, source: "window".into(), overlay_valid: true, ..Input::default()
        }, true)?;
        if strict {
            contains_all(&s, &["rnd_ev=0", "rnd_why=power_unknown"]);
            m.check("1900800", "2112000", "600000000");
        } else {
            contains_all(&s, &["rnd_ev=0", "rnd_why=off"]);
            m.check("1785600", "1977600", "600000000");
        }
        assert!(d.finish()?.is_empty());
        m.check("3628800", "4608000", "900000000");
    }
    Ok(())
}

#[test]
fn strict_retraction_never_raises_an_external_lower_cap() -> io::Result<()> {
    let m = random_mirror(true)?;
    fs::write(m.0.config(), fs::read_to_string(m.0.config())? + "CPUMAX_RANDOM_EVIDENCE=1\n")?;
    let mut d = Daemon::claim(&m.0)?;
    let t = mono_ms();
    for i in 0..=11 { load_at(&m, &mut d, t, i, "dev.daily", 0)?; }
    m.check("1785600", "1977600", "600000000");
    m.put(&format!("{C}/policy6/scaling_max_freq"), "1632000")?;
    let s = load_at(&m, &mut d, t, 12, "dev.daily", 1 << 6)?;
    contains_all(&s, &["rnd_policy_6=external_lower","cpu_gate_6=system_lower","cpu_submitted_6=0"]);
    m.check("1785600", "1632000", "600000000");
    m.put(&format!("{C}/policy6/scaling_max_freq"), "1977600")?;
    let s=load_at(&m, &mut d, t, 13, "dev.daily", 0)?;
    contains_all(&s,&["cpu_gate_6=system_lower","cpu_submitted_6=0"]);
    m.check("1785600", "1977600", "600000000");
    assert!(d.finish()?.is_empty());
    // An external value equal to an abandoned trial cannot revive the old lease.
    m.check("3628800", "1977600", "900000000");
    Ok(())
}

#[test]
fn strict_trial_retracts_when_foreground_changes() -> io::Result<()> {
    let m = random_mirror(true)?;
    fs::write(m.0.config(), fs::read_to_string(m.0.config())? + "CPUMAX_RANDOM_EVIDENCE=1\n")?;
    let mut d = Daemon::claim(&m.0)?;
    let t = mono_ms();
    for i in 0..=11 { load_at(&m, &mut d, t, i, "dev.daily", 0)?; }
    m.check("1785600", "1977600", "600000000");
    let s = load_at(&m, &mut d, t, 12, "dev.next", 0)?;
    contains_all(&s, &["rnd_why=warmup"]);
    m.check("1900800", "2112000", "600000000");
    assert!(d.finish()?.is_empty());
    m.check("3628800", "4608000", "900000000");
    Ok(())
}


#[test]
fn strict_smart_cluster_busy_retracts_only_busy_cluster() -> io::Result<()> {
    let m = random_mirror(true)?;
    let cfg = fs::read_to_string(m.0.config())?.replace("STRATEGY=cap", "STRATEGY=smart")
        + "CPUMAX_RANDOM_EVIDENCE=1\n";
    fs::write(m.0.config(), cfg)?;
    let mut d = Daemon::claim(&m.0)?;
    let t = mono_ms();
    for i in 0..=11 { load_at(&m, &mut d, t, i, "dev.daily", 0)?; }
    m.check("1785600", "1977600", "600000000");
    let s = load_at(&m, &mut d, t, 12, "dev.daily", 1 << 6)?;
    contains_all(&s, &["rnd_policy_6=cpu_busy", "rnd_policy_0=trial"]);
    m.check("1785600", "2112000", "600000000");
    assert!(d.finish()?.is_empty());
    m.check("3628800", "4608000", "900000000");
    Ok(())
}

#[test]
fn stale_boot_rows_are_audited_without_writing_on_claim() -> io::Result<()> {
    let m = Mirror::new()?;
    {
        let mut d = Daemon::claim(&m.0)?;
        m.tick(&mut d, "dev.daily", 0)?;
        m.check("1900800", "2112000", "600000000");
    }
    m.put("proc/sys/kernel/random/boot_id", "aaaaaaaa-bbbb-cccc-dddd-eeeeeeeeeeee\n")?;
    let mut d = Daemon::claim(&m.0)?;
    assert_eq!(d.device().handoff_report().stale_boot, 3);
    // No row from the previous boot writes its old baseline back.
    m.check("1900800", "2112000", "600000000");
    let status = m.tick(&mut d, "dev.daily", 100)?;
    contains_all(&status, &["handoff_pending=0", "handoff_stale_boot=3", "handoff_matched=0"]);
    m.check("1900800", "2112000", "600000000");
    drop(d);
    Ok(())
}

include!("integration_app_priority.rs");

// Run the coordinator and its real ledger against isolated sysfs/proc fixtures.
#[test]
fn standby_requires_fresh_doze_and_releases_before_foreground_lookup() -> io::Result<()> {
    const BL: &str = "sys/class/backlight/panel0-backlight/brightness";
    const POWER: &str = "dev/soc_freqcap/dumpsys_power";
    const LEASE: &str = "data/adb/soc_freqcap/run/ds_idle";
    const BOOT: &str = "11111111-2222-3333-4444-555555555555";
    for exit in ["wake", "disabled", "worker", "external", "plugged", "off_by_default", "manual", "legacy"] {
        let m = Mirror::kin()?;
        let enabled = exit != "off_by_default";
        let raw = format!("{CONF}SCREEN_POLICY=cap\n");
        fs::write(m.0.config(), format!("{raw}DEEP_SLEEP_FREQ={}\n",u8::from(exit=="legacy")))?;
        m.put("data/adb/soc_freqcap/adapt.conf", "preset_sav_big=46\npreset_sav_little=55\npreset_sav_gpu=70\n")?;
        m.put(&G.replace("max_gpuclk", "gpu_available_frequencies"), "900000000 600000000 500000000 300000000")?;
        m.put(&G.replace("max_gpuclk", "gpuclk"), "300000000")?;
        let sleep = match exit {
            "off_by_default" | "legacy" => "enable=1\n",
            "manual" => "enable=1\nsleep_caps=0:43,6:36,gpu:56\n",
            _ => "enable=1\nsleep_caps=auto\n",
        };
        m.put("data/adb/soc_freqcap/dsleep.conf",sleep)?;
        let plan=crate::sleep_caps::report(&m.0)?;
        assert!(plan.contains("sleep_axis_0=little,3628800,1900800,1536000,"));
        assert!(plan.contains("sleep_axis_6=big,4608000,2112000,1632000,"));
        assert!(plan.contains("sleep_axis_gpu=gpu,900000000,600000000,500000000,"));
        m.put("data/adb/soc_freqcap/run/dsleep.pid", "92299\n")?;
        m.put("proc/92299/stat", &format!("92299 (sh) S {}234\n", "0 ".repeat(18)))?;
        m.put("proc/92299/cmdline", "sh\0/data/adb/modules/soc_freqcap/scripts/deep_sleep.sh\0")?;
        m.put(WM, "mCurrentFocus=Window{a u0 dev.daily/.Main}\n")?;
        let mut d = Daemon::claim(&m.0)?;
        let mut s = crate::service::Sampler::default();
        let lit = m.observe(&mut d, &mut s)?;
        contains_all(&lit, &[if enabled {"standby_enabled=1"} else {"standby_enabled=0"}]);
        m.put(BL, "0\n")?;
        m.put(POWER, "mWakefulness=Dozing\nmLightDeviceIdleMode=true\nmDeviceIdleMode=false\n")?;
        contains_all(&m.observe(&mut d, &mut s)?, &["soff_keep=1", "standby_active=0"]);
        m.check("1900800", "2112000", "600000000");
        // Worker timestamps are whole BOOTTIME seconds, strictly after screen-off.
        std::thread::sleep(std::time::Duration::from_millis(1020));
        let now = crate::service::elapsed_ms()/1000;
        let publish = |start, alarm: &str| m.put(LEASE, &format!("idle-v1 92299 {start} {BOOT} {now} 0 {alarm}\n"));
        publish(234, "future")?;
        assert_eq!(d.idle_changed(&m.0), enabled);
        contains_all(&m.observe(&mut d, &mut s)?, &["standby_active=0"]);
        m.put(POWER, "mWakefulness=Asleep\nmDeviceIdleMode=true\n")?;
        for (start, alarm) in [(233,"future"), (234,"soon"), (234,"unknown")] {
            publish(start, alarm)?;
            assert!(!m.observe(&mut d, &mut s)?.contains("standby_active=1"));
        }
        publish(234, "clear")?;
        let deep = m.observe(&mut d, &mut s)?;
        if !enabled {
            contains_all(&deep, &["standby_active=0", "control_action=hold"]);
            m.check("1900800", "2112000", "600000000");
            assert!(!m.0.runtime.join("sleep.log").exists());
            d.finish()?;
            continue;
        }
        contains_all(&deep, &["standby_active=1", "control_action=standby", "cap_cpu_writes=4", "cap_gpu_writes=2"]);
        m.check("1536000", "1632000", "500000000");
        publish(234, "future")?;
        contains_all(&m.observe(&mut d, &mut s)?, &["standby_active=1", "control_action=hold", "cap_cpu_writes=4"]);
        match exit {
            "wake" => m.put(BL, "120\n")?,
            "disabled" => m.put("data/adb/soc_freqcap/dsleep.conf","enable=0\nsleep_caps=auto\n")?,
            "manual" | "legacy" => m.put(BL, "120\n")?,
            "worker" => fs::remove_file(m.0.root.join("proc/92299/stat"))?,
            "plugged" => m.put("sys/class/power_supply/usb/online", "1\n")?,
            _ => {
                m.put(&format!("{C}/policy0/scaling_max_freq"), "1000000")?;
                m.put(G, "300000000")?;
                fs::create_dir_all(m.0.root.join("data/adb/modules/NoActive"))?;
            }
        }
        d.idle_once(&m.0, 0)?;
        assert!(!d.sleeping() && d.device().pending().is_empty());
        if exit == "external" { m.check("1000000", "4608000", "300000000"); }
        else { m.check("3628800", "4608000", "900000000"); }
        let log = fs::read_to_string(m.0.runtime.join("sleep.log"))?;
        assert!(log.contains("confirmed_axes=3") && log.contains("handoff_ms=") && log.contains("ledger=0"));
        assert!(d.finish()?.is_empty());
    }
    Ok(())
}

#[test]
fn game_feedback_uses_real_steps_and_releases_on_debt_or_external_cap() -> io::Result<()> {
    for exit in ["burst", "queue", "external", "excluded", "observe", "screen", "thermal", "focus", "charge", "vendor", "reuse", "unreadable", "reset", "pending", "relax", "scan_budget"] {
        let mut m=Mirror::new()?;
        let cfg=CONF.replace("FAS_ENABLED=0", &format!("FAS_ENABLED=1\nFAS_OBSERVE={}\nR4_OPT_FAS_OBSERVE=1",u8::from(exit=="observe")));
        let cfg=if exit=="relax" {format!("{cfg}FAS_CORRECT=0\n")} else {cfg};
        fs::write(m.0.config(),cfg)?;
        m.put("dev/soc_freqcap/soc","sm8750")?;
        m.put("dev/cpuset/top-app/cgroup.procs","765\n")?;
        m.put("proc/765/cmdline","dev.game\0")?;
        m.put("proc/765/status","Uid:\t10042 10042 10042 10042\n")?;
        let stat=format!("765 (GameThread) S {}42 0 0\n", "0 ".repeat(18));
        m.put("proc/765/stat",&stat)?;
        m.put("proc/765/task/765/stat",&stat)?;
        m.put("sys/class/power_supply/battery/status","Discharging\n")?;
        m.put("sys/class/power_supply/battery/temp","310\n")?;
        m.put("proc/pressure/cpu","some avg10=0.30 avg60=0.10 total=7\n")?;
        m.put("sys/devices/system/cpu/online","0-7\n")?;
        m.put(&format!("{C}/policy6/scaling_available_frequencies"),"883200 1632000 2112000 2841600 3993600 4396800 4608000\n")?;
        for id in [0,6] {m.put(&format!("{C}/policy{id}/scaling_cur_freq"),"1497600\n")?;}
        m.put("dev/soc_freqcap/thermalservice","IsStatusOverride: false\nThermal Status: 0\nHAL Ready: true\n")?;
        m.put("dev/soc_freqcap/window_displays", "Display: mDisplayId=0\nmCurrentFocus=Window{a3 u0 dev.game/dev.game.Draw}\nmFocusedApp=ActivityRecord{b2 u0 dev.game/.Draw t71}\nmTopFullscreenOpaqueWindowState=Window{a3 u0 dev.game/.Draw}\nmAwake=true mScreenOnFully=true isKeyguardShowing=false\n")?;
        m.put("dev/soc_freqcap/window_visible", "  Window #0 Window{a3 u0 dev.game/dev.game.Draw}:\n    mDisplayId=0 mSession=Session{fa 765:u0a42}\n    mOwnerUid=10042 package=dev.game\n    mAttrs={(0,0)(fillxfill) ty=BASE_APPLICATION fmt=OPAQUE}\n    mActivityRecord=ActivityRecord{b2 u0 dev.game/.Draw t71}\n    mViewVisibility=0x0 mHaveFrame=true mObscured=false\n    Frames: parent=[0,0][720,960] display=[0,0][720,960] frame=[0,0][720,960]\n    isOnScreen=true isVisible=true\n")?;
        m.put("dev/soc_freqcap/surface_list","SurfaceView[dev.game/.Draw](BLAST)#88\n")?;
        let mut d=Daemon::claim(&m.0)?;
        // Match the fixture worker's birth, executable and monotonic heartbeat.
        let pid=std::process::id();
        m.put(&format!("proc/{pid}/comm"),"socfreqd\n")?;
        m.put(&format!("proc/{pid}/stat"),&format!("{pid} (socfreqd) S {}101 0\n", "0 ".repeat(18)))?;
        m.put("proc/self/exe","fixture")?;
        fs::hard_link(m.0.root.join("proc/self/exe"),m.0.root.join(format!("proc/{pid}/exe")))?;
        m.put("dev/soc_freqcap/heartbeat",&format!("{}\n",mono_ms()/1000))?;
        let mut input=Input{screen:Some(true),confirmed:true,package:Some("dev.game".into()),source:"window".into(),..Default::default()};
        input.sample.stat_power="handback"; input.sample.capacity=70;input.sample.temperature_milli=45000;
        input.sample.vendor=Some([0;16]);
        let node=m.0.root.join(format!("{C}/policy6/scaling_max_freq"));
        let mut seen=Vec::new();
        for k in 0..=48_i64 {
            // The frame tape has synthetic timestamps. Give its pressure scan a
            // deterministic duration too, including the 24/25 ms boundary.
            let over = exit == "scan_budget" && k == 48;
            m.0.scan_elapsed = Some(std::time::Duration::from_millis(if over { 25 } else { 24 }));
            input.now=50000+400*k;
            let mut text=String::from("10000000\n");
            for n in (0..=60).rev() {
                if exit=="burst" && k==48 && (1..=4).contains(&n) {continue;}
                if exit=="relax" && k==46 && matches!(n, 7|17|27) {continue;}
                text.push_str(&format!("1 {} 3\n",(input.now-10*n)*1_000_000));
            }
            m.put("dev/soc_freqcap/surface_latency",&text)?;
            m.put("proc/765/task/765/time_in_state",&format!("cpu0\n1497600 0\ncpu6\n1497600 {}\n",k*10))?;
            let wait=if k==48 && exit=="queue" {180_000_000} else {0};
            m.put("proc/765/task/765/schedstat",&format!("{} {wait} 7\n",k*100_000_000))?;
            if k==48 {match exit {
                "relax"=>input.confirmed=false,
                "screen"=>input.screen=Some(false),
                "pending"=>fs::rename(&node,node.with_extension("hidden"))?,
                "focus"=>input.confirmed=false,
                "charge"=>input.sample.charging=true,
                "vendor"=>input.sample.vendor.as_mut().unwrap()[7]=2_112_000,
                "reuse"=>m.put("proc/765/stat",&stat.replace("42 0 0", "43 0 0"))?,
                "unreadable"=>m.put("proc/765/task/766/stat", "invalid")?,
                "reset"=>m.put("proc/765/task/765/time_in_state","cpu0\n1497600 0\ncpu6\n1497600 0\n")?,
                "thermal"=>input.sample.temperature_milli=99000,
                "external"=>m.put(&format!("{C}/policy6/scaling_max_freq"),"2112000")?,
                "excluded"=>m.put("data/adb/soc_freqcap/fas_excluded.txt","dev.game\n")?,
                _=>{}
            }}
            let valid=d.prepare(&m.0).is_some();
            let status=d.sampled(&m.0,&input,valid).map_err(|e|
                io::Error::new(e.kind(),format!("{exit} k={k} sampled: {e}")))?;
            let value=|key:&str|status.lines().find_map(|s|s.strip_prefix(key)).unwrap_or("-");
            if exit=="observe" {assert_eq!(value("fas_exclusive="),"0");}
            if k==47 || k==48 {
                let readback=||crate::api_status::report_at(&m.0,&m.0.module,||input.now);
                let api=readback()?;
                assert_eq!(api.lines().filter(|l|l.starts_with("fas_effective=")).count(),1,"{exit}: {api}");
                assert!(api.lines().any(|l|l==format!("fas_effective={}",value("fas_effective="))),"{exit}: {api}");
                assert!(!m.0.runtime.join("cores.lock").exists());
                if k==47 && exit=="scan_budget" {
                    assert_eq!(value("fas_effective="),"1");
                    assert!(m.0.runtime.join("caps.saved").is_file());
                    assert_eq!(fs::read(&node)?,b"3993600\n");
                }
                if k==47 && exit=="observe" {assert!(api.contains("fas_state=observe\n"));}
                if k==47 && exit=="burst" {
                    let claim=|now|crate::api_status::report_at(&m.0,&m.0.module,||now);
                    let at=value("fas_at=").parse::<i64>().unwrap();
                    assert!(claim(at+2000)?.contains("fas_effective=1\n"));
                    assert!(claim(at+2001)?.contains("fas_reason=timeout\n"));
                    let changed=crate::api_status::report_at(&m.0,&m.0.module,||{
                        fs::write(m.0.lock(),"777\n").unwrap();input.now
                    })?;
                    assert!(changed.contains("state=unknown\n") && !changed.contains("fas_effective=1\n"));
                    fs::write(m.0.lock(),format!("{pid}\n"))?;
                    let old=fs::read(m.0.config())?;
                    fs::write(m.0.config(),CONF)?;
                    assert!(readback()?.contains("fas_effective=0\n"));
                    fs::write(m.0.config(),old)?;
                }
                if k==47 && exit=="excluded" {
                    assert!(api.contains("fas_effective=1\n"));
                    let journal=m.0.runtime.join("caps.saved");
                    let original=fs::read(&journal)?;
                    let before=fs::read(&node)?;
                    m.put("data/adb/soc_freqcap/fas_excluded.txt","dev.game\n")?;
                    assert!(readback()?.contains("fas_effective=0\n"));
                    assert_eq!(fs::read(&node)?,before);
                    assert_eq!(fs::read(&journal)?,original);
                }
                if k==47 && exit=="external" {
                    let previous=fs::read(&node)?;
                    fs::write(&node,"2112000")?;
                    assert!(readback()?.contains("fas_effective=0\n"));
                    assert_eq!(fs::read(&node)?,b"2112000");
                    fs::write(&node,previous)?;
                }
                if k==47 && exit=="pending" {
                    let journal=m.0.runtime.join("caps.saved");
                    assert_eq!(value("fas_effective="),"1","{exit} k={k}: {} {}",
                        value("fas_state="),value("fas_reason="));
                    fs::rename(&journal,journal.with_extension("hidden")).map_err(|e|
                        io::Error::new(e.kind(),format!("{exit} k={k} hide dev/soc_freqcap/caps.saved: {e}")))?;
                    assert!(readback()?.contains("fas_effective=0\n"));
                    fs::rename(journal.with_extension("hidden"),&journal)?;
                    assert!(readback()?.contains("fas_effective=1\n"));
                    fs::rename(&node,node.with_extension("hidden"))?;
                    assert!(readback()?.contains("fas_effective=0\n"));
                    fs::rename(node.with_extension("hidden"),&node)?;
                }
            }
            if value("fas_effective=")=="1" {
                assert_eq!(value("fas_exclusive="),"1");
                assert_eq!(value("fas_actual="),value("cpu_max_khz_6="));
                let target=value("fas_target=").to_owned();
                if seen.last()!=Some(&target) {seen.push(target);}
            }
            if k==47 && exit!="observe" {
                let mut expected=vec!["4396800","3993600"];
                if exit=="relax" {expected.push("4396800");}
                assert_eq!(seen,expected,"{exit} {} {}",value("fas_state="),value("fas_reason="));
            }
            if k==48 {
                assert_eq!(value("fas_effective="),"0","{exit}");
                assert_eq!(value("fas_exclusive="),value("fas_pending="),"{exit}");
                if exit=="scan_budget" {
                    assert_eq!(value("fas_reason="),"scan_budget");
                    assert_eq!(value("fas_state="),"cooldown");
                    assert_eq!(value("fas_pending="),"0");
                    assert_eq!(value("handoff_pending="),"0");
                    assert!(!m.0.runtime.join("caps.saved").try_exists()?);
                    assert_eq!(fs::read(&node)?,b"4608000\n");
                }
                if exit=="pending" {
                    assert_eq!(value("fas_state="),"pending");
                    assert_eq!(value("fas_pending="),"1");
                    assert_eq!(value("handoff_pending="),"1");
                    fs::rename(node.with_extension("hidden"),&node)?;
                    input.now+=400;
                    input.confirmed=false;
                    let restored=d.sampled(&m.0,&input,true)?;
                    contains_all(&restored,&["fas_pending=0","fas_exclusive=0","handoff_pending=0","cpu_max_khz_6=4608000"]);
                }
                if matches!(exit,"focus"|"charge"|"screen"|"excluded"|"reuse") {
                    assert_eq!(value("fas_last_applied="),"1","{exit}");
                }
            }
        }
        if exit=="observe" {assert!(seen.is_empty());}
        m.check("3628800",if exit=="external" {"2112000"} else {"4608000"},"900000000");
        assert!(d.finish()?.is_empty());
    }
    Ok(())
}

#[test]
fn gpu_live_limit_is_independent_of_goal_and_daemon_ownership() -> io::Result<()> {
    let m=Mirror::new()?;
    let report=||crate::api_status::report_at(&m.0,&m.0.module,||100000);
    m.put(G,"300000000")?;
    contains_all(&report()?,&["gpu_max=900000000","gpu_limit_hz=300000000","gpu_ok=1"]);
    m.put(G,"600000000")?;
    contains_all(&report()?,&["gpu_limit_hz=600000000"]);
    m.put(G,"invalid")?;
    contains_all(&report()?,&["gpu_limit_hz=0"]);
    Ok(())
}

#[test]
fn mtk_overview_uses_combined_limit_and_valid_current_clock() -> io::Result<()> {
    let m=Mirror::new()?;
    m.put("proc/gpufreqv2/stack_working_opp_table","[00] freq: 1716000, volt: 9\n[05] freq: 546000, volt: 6\n")?;
    m.put("proc/gpufreqv2/limit_table","1 DEBUG 20 -1 -1 0 0\ncurrent_ceiling: 5\n")?;
    for (node,value) in [("cpuinfo_max_freq","4210000"),("scaling_max_freq","2600000"),("cpuinfo_cur_freq","4210000"),("scaling_cur_freq","1830000")] {
        m.put(&format!("{C}/policy6/{node}"),value)?;
    }
    let status=crate::api_status::report_at(&m.0,&m.0.module,||100000)?;
    contains_all(&status,&["gpu_kind=MTK","gpu_limit_hz=546000000","gpu_max=1716000000","cpu_max_khz_6=2600000","cpu_cur_khz_6=1830000"]);
    Ok(())
}

#[test]
fn gpu_fallback_reaches_status_without_changing_control_or_legacy_exports() -> io::Result<()> {
    let m=Mirror::new()?;
    fs::remove_dir_all(m.0.root.join("sys/class/kgsl"))?;
    m.put("sys/class/devfreq/kgsl-busmon/available_frequencies","1000000000 900000000")?;
    let path="sys/class/devfreq/98760000.mali";
    m.put(&format!("{path}/available_frequencies"),"320000000 546000000 1716000000")?;
    m.put(&format!("{path}/cur_freq"),"320000000")?;
    m.put(&format!("{path}/max_freq"),"546000000")?;
    let report=||crate::api_status::report_at(&m.0,&m.0.module,||100000);
    let frame=report()?;
    contains_all(&frame,&["gpu_observed_hz=1716000000","gpu_observed_steps=1716000000 546000000 320000000",
        "gpu_observed_limit_hz=546000000","gpu_cur_hz=320000000","gpu_hint=98760000.mali","gpu_ok=0","gpu_max=0","gpu_limit_hz=0"]);
    assert!(!frame.contains("gpufreq="));
    let old=crate::export::report(&m.0,false)?;
    assert!(!old.contains("gpu_observed") && !old.contains("gpu_cur_hz="));
    m.put(&format!("{path}/cur_freq"),"546000000")?;
    let again=crate::api_status::report(&m.0,&m.0.module,"98760000.mali")?;
    contains_all(&again,&["gpu_cur_hz=546000000","gpu_ok=0"]);
    let skip=crate::api_status::report(&m.0,&m.0.module,"none")?;
    assert!(!skip.contains("gpu_observed_hz="));
    assert_eq!(crate::dispatch(&m.0,&["api-status".into(),m.0.module.as_os_str().to_owned(),"../../bad".into()]),Some(2));
    Ok(())
}

#[test]
fn gpu_status_has_distinct_clock_cap_and_peak() -> io::Result<()> {
    let m=Mirror::new()?;
    m.put(G,"600000000")?;
    m.put(&G.replace("max_gpuclk","gpuclk"),"300000000")?;
    let frame=crate::api_status::report_at(&m.0,&m.0.module,||100000)?;
    contains_all(&frame,&["gpu_ok=1","gpu_cur_hz=300000000","gpu_limit_hz=600000000","gpu_max=900000000"]);
    assert!(!frame.contains("gpu_observed_"));
    Ok(())
}

#[test]
fn devfreq_khz_is_diagnostic_only_even_on_a_known_path() -> io::Result<()> {
    let m=Mirror::new()?;
    fs::remove_dir_all(m.0.root.join("sys/class/kgsl"))?;
    let path="sys/class/devfreq/13000000.mali";
    m.put(&format!("{path}/available_frequencies"),"320000 546000 1716000")?;
    m.put(&format!("{path}/cur_freq"),"320000")?;
    m.put(&format!("{path}/max_freq"),"546000")?;
    let frame=crate::api_status::report_at(&m.0,&m.0.module,||100000)?;
    contains_all(&frame,&["gpu_observed_hz=1716000000","gpu_observed_limit_hz=546000000","gpu_cur_hz=320000000","gpu_ok=0"]);
    Ok(())
}

#[test]
fn limiter_withdrawal_never_lifts_above_pretrial_cap() -> io::Result<()> {
    let m=Mirror::new()?;
    let base=CONF.replace("CPU_PCT_LITTLE=55","CPU_PCT_LITTLE=56");
    fs::write(m.0.config(),format!("{base}LIMITER=1\nR4_OPT_LIMITER=1\nR4_OPT_DYNAMIC=1\n"))?;
    m.put(&format!("{C}/policy0/cpuinfo_cur_freq"),"1996800")?;
    m.put("proc/pressure/cpu","some avg10=0.00 total=1000\n")?;
    let mut d=Daemon::claim(&m.0)?;
    let mut input=Input{now:mono_ms(),screen:Some(true),package:Some("dev.daily".into()),
        confirmed:true,source:"window".into(),..Input::default()};
    input.sample.stat_power="on";input.sample.psi_pct=0;
    for i in 1..=5 {
        m.put("proc/stat",&dynamic_stat(i))?;
        assert!(d.prepare(&m.0).is_some());d.sampled(&m.0,&input,true)?;input.now+=1000;
    }
    m.check("1900800","2112000","600000000");
    // A more permissive replacement policy is not a frequency boost request.
    fs::write(m.0.config(),base.replace("LITTLE=56","LITTLE=65"))?;
    assert!(d.prepare(&m.0).is_some());d.sampled(&m.0,&input,true)?;
    m.check("1996800","2112000","600000000");
    assert!(d.finish()?.is_empty());m.check("3628800","4608000","900000000");Ok(())
}

#[test]
fn usage_snapshot_private_bound_to_owner_and_excluded_from_status()->io::Result<()> {
    use std::os::unix::fs::{MetadataExt,PermissionsExt};
    let m=Mirror::kin()?;let p=&m.0;let pid=std::process::id();
    m.put(&format!("proc/{pid}/stat"),&format!("{pid} (socfreqd) S {}42 0", "0 ".repeat(18)))?;
    let mut d=Daemon::claim(p)?;assert!(d.prepare(p).is_some());
    let mut x=Input{screen:Some(true),confirmed:true,package:Some("dev.sample".into()),source:"window".into(),..Input::default()};
    x.sample.stat_power="on";x.sample.daily_mw=Some(1250);x.sample.current_ma=312;
    x.sample.pack_uv=Some(4000000);x.sample.pack_temp=Some(303);x.sample.capacity=72;x.sample.pack_full=Some(5400000);
    let now=crate::service::elapsed_ms();d.record_daily(now-1000,true,&x);d.record_daily(now,true,&x);
    d.publish_usage(p,now,&x);let file=p.runtime.join("usage.frame");
    assert_eq!(file.metadata()?.mode()&0o777,0o600);
    let bytes=crate::api_status::usage_report(p).unwrap();let raw=std::str::from_utf8(&bytes).unwrap();
    assert!(raw.contains("usage_sensors=4000000,303,72,5400000\n"));
    assert!(raw.contains("usage_row_0=dev.sample,daily,1000,1250,312000,1000,303000,303\n"));
    let old=file.metadata()?.ino();d.publish_usage(p,now+500,&x);assert_eq!(old,file.metadata()?.ino());
    x.now=mono_ms();let status=d.sampled(p,&x,true)?;assert!(!status.contains("usage_row_"));
    assert_eq!(crate::dispatch(p,&["usage-report".into(),"extra".into()]),Some(2));
    fs::set_permissions(&file,fs::Permissions::from_mode(0o644))?;assert!(crate::api_status::usage_report(p).is_none());
    fs::set_permissions(&file,fs::Permissions::from_mode(0o600))?;
    fs::write(&file,raw.replacen("usage_token=","usage_token=0",1))?;assert!(crate::api_status::usage_report(p).is_none());
    fs::write(&file,raw)?;fs::write(p.data.join("pause"),"1")?;assert!(crate::api_status::usage_report(p).is_none());
    fs::remove_file(p.data.join("pause"))?;d.finish()?;assert!(crate::api_status::usage_report(p).is_none());Ok(())
}

#[test]
fn discharge_history_roundtrip_with_active_owner()->io::Result<()> {
    use crate::daemon::power_log::command;
    let m=Mirror::kin()?;let p=&m.0;let pid=std::process::id();
    m.put(&format!("proc/{pid}/stat"),&format!("{pid} (socfreqd) S {}42 0", "0 ".repeat(18)))?;
    let mut d=Daemon::claim(p)?;assert!(d.prepare(p).is_some());
    let mut x=Input{screen:Some(true),confirmed:true,package:Some("dev.session".into()),source:"window".into(),..Input::default()};
    x.sample.stat_power="on";x.sample.daily_mw=Some(1250);x.sample.current_ma=312;
    x.sample.capacity=81;x.sample.pack_full=Some(5400000);
    let t=crate::service::elapsed_ms();
    for now in [t-1000,t] {d.advance_usage(p,now,&x);d.record_daily(now,true,&x);d.publish_usage(p,now,&x);}
    let raw=String::from_utf8(crate::api_status::usage_report(p).unwrap()).unwrap();
    let id=raw.lines().find_map(|l|l.strip_prefix("usage_id=")).unwrap();
    assert!(raw.contains("usage_row_0=dev.session,daily,1000,1250,312000,"));
    d.archive_usage(p);assert!(command(p,"list","-")?.is_empty());assert!(command(p,"delete",id).is_err());
    d.finish_recording(p)?;assert_eq!(command(p,"list","-")?,format!("{id},1000\n"));
    assert_eq!(command(p,"get",id)?,raw);assert_eq!(command(p,"delete",id)?,"ok\n");
    assert!(command(p,"list","-")?.is_empty());assert!(command(p,"delete",id).is_err());
    assert_eq!(fs::read_to_string(p.data.join("games.txt"))?,"dev.game\n");Ok(())
}

#[test]
fn trial_retired_before_slow_sample_and_no_raise_after_external_change() -> io::Result<()> {
    for mode in ["touch", "outside", "tighter"] {
        let m=Mirror::new()?;
        let p=&m.0;
        let base=CONF.replace("CPU_PCT_LITTLE=55","CPU_PCT_LITTLE=56");
        fs::write(p.config(),format!("{base}LIMITER=1\nR4_OPT_LIMITER=1\nR4_OPT_DYNAMIC=1\n"))?;
        m.put(&format!("{C}/policy0/cpuinfo_cur_freq"),"1996800")?;
        m.put("proc/pressure/cpu","some avg10=0.00 total=1000\n")?;
        let mut d=Daemon::claim(p)?;
        let mut x=Input{now:mono_ms(),screen:Some(true),package:Some("dev.daily".into()),
            confirmed:true,source:"window".into(),..Input::default()};
        x.sample.stat_power="on";x.sample.psi_pct=0;
        for i in 1..=5 {
            m.put("proc/stat",&dynamic_stat(i))?;
            assert!(d.prepare(p).is_some());d.sampled(p,&x,true)?;x.now+=1000;
        }
        assert!(d.active_trial());m.check("1900800","2112000","600000000");
        if mode=="outside" {m.put(&format!("{C}/policy0/scaling_max_freq"),"1536000")?;}
        if mode=="tighter" {fs::write(p.config(),base.replace("LITTLE=56","LITTLE=44"))?;}
        // No WM fixture exists: the bounded retraction needs only the live
        // boot, original request and device. A changed generation cannot raise.
        d.retire_short_trial(p)?;
        match mode {
            "touch"=>{m.check("1996800","2112000","600000000");assert!(!d.active_trial());},
            "outside"=>m.check("1536000","2112000","600000000"),
            _=>{m.check("1900800","2112000","600000000");assert!(d.prepare(p).is_some());
                d.sampled(p,&x,true)?;
                assert!(fs::read_to_string(p.root.join(C).join("policy0/scaling_max_freq"))?.trim().parse::<i64>().unwrap()<=1900800);}
        }
        assert!(d.finish()?.is_empty());
        if mode=="outside" {m.check("1536000","4608000","900000000");}
    }
    Ok(())
}

#[test]
fn dark_hint_only_after_full_release_and_no_control_requests() -> io::Result<()> {
    let m=Mirror::new()?;let p=&m.0;let mut d=Daemon::claim(p)?;
    assert!(!d.passive_dark());assert!(d.prepare(p).is_some());
    let x=Input{now:mono_ms(),screen:Some(false),..Input::default()};
    d.sampled(p,&x,true)?;
    assert!(d.passive_dark());
    let mut lit=Input{now:mono_ms(),screen:Some(true),confirmed:true,source:"window".into(),package:Some("dev.daily".into()),..Input::default()};
    lit.sample.stat_power="on";
    d.sampled(p,&lit,true)?;assert!(!d.passive_dark());
    assert!(d.finish()?.is_empty());Ok(())
}

#[test]
fn p9_released_game_dark_wait_does_not_need_a_second_service_query() -> io::Result<()> {
    let m=Mirror::new()?;let p=&m.0;let mut d=Daemon::claim(p)?;
    m.tick(&mut d,"dev.game",0)?;
    assert!(d.plain_game_handoff());assert!(!d.passive_dark());
    let dark=Input{now:mono_ms(),screen:Some(false),..Input::default()};
    assert!(d.prepare(p).is_some()); d.sampled(p,&dark,true)?;
    assert_eq!(d.current_scene(),Scene::Game);
    assert!(d.passive_dark(),"no active writer: a corroborated dark panel can supply the intermediate veto");
    m.tick(&mut d,"dev.game",0)?;assert!(!d.passive_dark());
    let gap=Input{now:mono_ms(),screen:Some(true),..Input::default()};
    d.sampled(p,&gap,true)?;assert!(!d.passive_dark());
    assert!(d.finish()?.is_empty());Ok(())
}

#[test]
fn old_yield_file_never_locks_out_a_new_vendor_ceiling()->io::Result<()> {
    let m=Mirror::new()?;let at=mono_ms();
    let mut d=Daemon::claim(&m.0)?;
    daily_at(&m,&mut d,at)?;
    m.put(&format!("{C}/policy0/scaling_max_freq"),"2112000")?;
    let y=daily_at(&m,&mut d,at+500)?;
    contains_all(&y,&["cpu_gate_0=recap","cpu_submitted_0=1"]);
    assert!(!m.0.runtime.join("cpu.yield").exists());
    assert!(d.finish()?.is_empty());m.check("2112000","4608000","900000000");
    m.put("dev/soc_freqcap/cpu.yield","1:65535\n")?;
    let mut d=Daemon::claim(&m.0)?;
    let y=daily_at(&m,&mut d,at+1100)?;
    contains_all(&y,&["cpu_gate_0=baseline","cpu_submitted_0=1"]);
    m.check("1900800","2112000","600000000");
    fs::write(m.0.config(),format!("{CONF}# changed\n"))?;
    let y=daily_at(&m,&mut d,at+1700)?;
    contains_all(&y,&["cpu_submitted_0=0"]);
    assert!(d.finish()?.is_empty());m.check("2112000","4608000","900000000");Ok(())
}

// Synthetic 63-entry table with the PMX110 report's endpoints. The two live
// numbers below are test inputs, NOT observations from the reporter's device.
#[test]
fn mtk_ppm_63_steps_and_unset_debug_are_independent_of_control()->io::Result<()> {
    let m=Mirror::new()?;
    let table:String=(0..63).map(|i|format!("[{i:02}] freq: {:7}, volt: 87500, vsram: 100000\n",1_820_000-26_000*i)).collect();
    let limits="0 SEGMENT 100 0 62 1 1\n1 DEBUG 20 -1 -1 1 1\n";
    m.put("proc/gpufreqv2/stack_working_opp_table",&table)?;
    m.put("proc/gpufreqv2/limit_table",limits)?;
    let path="proc/gpufreqv2/gpufreq_status";
    let status="[GPU   OPP]      Index:  4, Freq: 1274000, Volt: 85800, Vsram: 90000\n[STACK OPP]      Index: 58, Freq:  312000, Volt: 75000, Vsram: 90000\n[STACK REALOPP]  FmeterFreq: 0, OutFreq: 987654\n[STACK Segment]  SegmentID: 0, WorkingOPPNum: 63, SignedOPPNum: 64\n[PPM Ceiling]    LimitIndex: 49, Limiter: 8, Priority: 2\n[PPM Floor]      LimitIndex: 62, Limiter: 0, Priority: 0\n[Power State]    PowerCount: 1, Active: 1, CG: 1\n";
    let report=||crate::api_status::report_at(&m.0,&m.0.module,||100000);
    let before=report()?;contains_all(&before,&["gpu_max=1820000000","gpu_limit_hz=0"]);assert!(!before.contains("gpu_cur_hz="));
    m.put(path,status)?;
    let sample=report()?;
    contains_all(&sample,&["gpu_kind=MTK","gpu_limit_hz=546000000","gpu_cur_hz=312000000","gpu_max=1820000000"]);
    assert_eq!(sample.lines().find_map(|l|l.strip_prefix("gpufreq=")).unwrap().split_ascii_whitespace().count(),63);
    m.put(path,&status.replace("PowerCount: 1, Active: 1, CG: 1","PowerCount: 0, Active: 0, CG: 0"))?;
    let asleep=report()?;assert!(!asleep.contains("gpu_cur_hz="));contains_all(&asleep,&["gpu_limit_hz=546000000"]);assert!(!asleep.contains("gpu_power_state="));
    m.put(path,&status.replace("312000","338000"))?;assert!(!report()?.contains("gpu_cur_hz="));
    m.put(path,&status.replace("WorkingOPPNum: 63","WorkingOPPNum: 61"))?;
    let stale=report()?;assert!(!stale.contains("gpu_cur_hz="));contains_all(&stale,&["gpu_limit_hz=0"]);
    m.put(path,status)?;
    fs::remove_file(m.0.root.join("proc/gpufreqv2/limit_table"))?;
    fs::remove_dir_all(m.0.root.join("sys/class/kgsl"))?;
    contains_all(&report()?,&["gpu_observed_hz=1820000000","gpu_observed_limit_hz=546000000","gpu_cur_hz=312000000","gpu_ok=0"]);
    Ok(())
}

#[test]
fn dual_rail_sleep_uses_stack_ceiling_not_reference_clock_or_ged()->io::Result<()> {
    let m=Mirror::new()?;
    let table:String=(0..63).map(|i|format!("[{i:02}] freq: {:7}\n",1_820_000-26_000*i)).collect();
    m.put("proc/gpufreqv2/stack_working_opp_table",&table)?;
    m.put("proc/gpufreqv2/limit_table","0 SEGMENT 9 0 62 1 1\n1 DEBUG 8 -1 -1 1 1\n12 POWERHAL 2 0 62 1 1\n")?;
    m.put("sys/kernel/ged/hal/current_freqency","65 69333\n")?;
    let path="proc/gpufreqv2/gpufreq_status";
    let status="[GPU   OPP] Index: 62, Freq: 26000\n[STACK OPP] Index: 62, Freq: 26000\n[STACK Segment] SegmentID: 3, WorkingOPPNum: 63, SignedOPPNum: 67\n[PPM Ceiling] LimitIndex: 0, Limiter: 0, Priority: 9\n[Power State] PowerCount: 0, Active: 0, CG: 0, MTCMOS: 0, BUCK: 0\n[Power State] Timestamp: 31200\n";
    let report=||crate::api_status::report_at(&m.0,&m.0.module,||100000);
    m.put(path,status)?;
    let frame=report()?;
    contains_all(&frame,&["gpu_limit_hz=1820000000","gpu_power_state=sample_idle","gpu_max=1820000000"]);
    assert!(!frame.contains("gpu_cur_hz="));
    for broken in [status.replacen("Freq: 26000","Freq: 338000",1),status.replace(", BUCK: 0",""),status.replace("Freq: 26000","Freq: 208000"),
        format!("{status}[STACK REALOPP] FmeterFreq: 312000, OutFreq: 312000\n"),status.replace("Active: 0","Active: 1"),status.replace("PowerCount: 0","PowerCount: -1"),format!("{status}[Power State] PowerCount: 1\n")] {
        m.put(path,&broken)?;
        let out=report()?;assert!(!out.contains("gpu_power_state=") && !out.contains("gpu_cur_hz="));
    }
    m.put(path,&status.replace("PowerCount: 0","PowerCount: 1").replace("Freq: 26000","Freq: 208000").replace("LimitIndex: 0","LimitIndex: 53"))?;
    let awake=report()?;
    contains_all(&awake,&["gpu_cur_hz=208000000","gpu_limit_hz=442000000"]);
    assert!(!awake.contains("gpu_power_state="));
    Ok(())
}

#[test]
fn smart_boost_keeps_normal_lease_and_never_reuses_old_boolean_grants()->io::Result<()> {
    let m=Mirror::new()?;
    let path="sys/class/kgsl/kgsl-3d0/min_pwrlevel";
    m.put(path,"1")?;m.put("sys/class/kgsl/kgsl-3d0/num_pwrlevels","3")?;
    let old=CONF.replace("STRATEGY=cap","STRATEGY=smart")+"GPU_BOOST_OFF=1\nR4_OPT_GPU_BOOST_OFF=1\n";
    fs::write(m.0.config(),&old)?;
    let mut d=Daemon::claim(&m.0)?;
    let before=m.tick(&mut d,"dev.daily",0)?;
    contains_all(&before,&["gbo=off","r4_boost_scene=1","gbo_src=kgsl"]);
    assert_eq!(fs::read_to_string(m.0.root.join(path))?,"1");
    fs::write(m.0.config(),format!("{old}R4_OPT_GPU_FLOORS=1\n"))?;
    let checking=m.tick(&mut d,"dev.daily",400)?;
    contains_all(&checking,&["gbo=checking"]);
    for dt in [800,1200]{
        let active=m.tick(&mut d,"dev.daily",dt)?;
        contains_all(&active,&["gbo=active","gbo_detail=held"]);
        assert_eq!(fs::read_to_string(m.0.root.join(path))?.trim(),"2");
    }
    let game=m.tick(&mut d,"dev.game",1400)?;contains_all(&game,&["gbo=off"]);
    assert_eq!(fs::read_to_string(m.0.root.join(path))?.trim(),"1");
    assert!(d.finish()?.is_empty());Ok(())
}

#[test]
fn mtk_short_inactive_is_not_off_or_a_cached_clock()->io::Result<()> {
    let m=Mirror::new()?;
    m.put("proc/gpufreqv2/stack_working_opp_table","[00] freq: 1820000\n[48] freq: 572000\n[62] freq: 208000\n")?;
    m.put("proc/gpufreqv2/limit_table","1 DEBUG 8 -1 -1 1 1\n")?;
    let path="proc/gpufreqv2/gpufreq_status";
    let frame="[GPU   OPP] Index: 48, Freq: 26000\n[STACK OPP] Index: 48, Freq: 26000\n[STACK REALOPP] FmeterFreq: 676000, OutFreq: 26000\n[PPM Ceiling] LimitIndex: 0, Limiter: 0\n[Power State] PowerCount: 1, Active: 0, CG: 1, MTCMOS: 0, BUCK: 0\n";
    let report=||crate::api_status::report_at(&m.0,&m.0.module,||100000);
    m.put(path,frame)?;
    let state=report()?;contains_all(&state,&["gpu_power_state=sample_inactive","gpu_limit_hz=1820000000"]);
    assert!(!state.contains("gpu_cur_hz="));
    for bad in [frame.replace("OutFreq: 26000","OutFreq: 572000"),frame.replace("Freq: 26000","Freq: 572000"),frame.replace("CG: 1, ","")] {
        m.put(path,&bad)?;let s=report()?;assert!(!s.contains("gpu_power_state=") && !s.contains("gpu_cur_hz="));
    }
    m.put(path,&frame.replace("Active: 0, CG: 1, MTCMOS: 0, BUCK: 0","Active: 1, CG: 2, MTCMOS: 1, BUCK: 1").replace("[STACK OPP] Index: 48, Freq: 26000","[STACK OPP] Index: 48, Freq: 572000"))?;
    let active=report()?;assert!(!active.contains("gpu_power_state="));contains_all(&active,&["gpu_cur_hz=572000000"]);Ok(())
}

#[test]
fn system_floor_changes_never_become_minimum_writes_or_restore_data()->io::Result<()>{
    use std::os::unix::fs::MetadataExt;
    let m=Mirror::kin()?;let dir=format!("{C}/policy0");
    let floor=format!("{dir}/scaling_min_freq");
    m.put(&format!("{dir}/cpuinfo_min_freq"),"300000")?;
    m.put(&format!("{dir}/scaling_available_frequencies"),"300000 633600 787200 1900800 3628800")?;
    m.put(&floor,"300000")?;
    fs::write(m.0.config(),format!("{CONF}CPU_MIN_LOCK=1\nCPU_MIN_PCT_LITTLE=40\nMIN_WINDOW_STEPS=3\nCAP_MIN_FOLLOW=1\n"))?;
    let mut d=Daemon::claim(&m.0)?;
    for (i,v) in ["300000","633600","300000","633600","633600","300000"].into_iter().enumerate() {
        let path=m.0.root.join(&floor);
        fs::write(&path,v)?;
        let stamp=||fs::metadata(&path).map(|m|(m.ino(),m.mtime(),m.mtime_nsec()));let before=stamp()?;
        let s=m.tick(&mut d,if i==4 {"dev.full"} else {"dev.daily"},500*i as i64)?;
        contains_all(&s,&["cpu_hw_min_khz_0=300000",&format!("cpu_min_khz_0={v}")]);
        assert_eq!(fs::read_to_string(&path)?,v);assert_eq!(stamp()?,before);
        assert!(!fs::read_to_string(m.0.runtime.join("caps.saved")).unwrap_or_default().contains("scaling_min_freq"));
    }
    assert!(d.finish()?.is_empty());assert_eq!(fs::read_to_string(m.0.root.join(floor))?,"300000");Ok(())
}

#[test]
fn same_app_cpumax_follows_lower_never_claims_equal_and_recaps_each_raise()->io::Result<()> {
    for smart in [false,true] {
        let m=Mirror::new()?;let p=&m.0;
        if smart {fs::write(p.config(),CONF.replace("STRATEGY=cap","STRATEGY=smart"))?;}
        let path=format!("{C}/policy0/scaling_max_freq");
        m.put(&path,"1536000")?;
        // A high instantaneous Cur is not permission to submit a cap.
        m.put(&format!("{C}/policy0/cpuinfo_cur_freq"),"3628800")?;
        let mut d=Daemon::claim(p)?;let t=mono_ms();let mut submitted=0;
        for (k,value) in [1536000,1900800,1996800,2112000,1536000,1900800,3628800,2112000].into_iter().enumerate() {
            m.put(&path,&value.to_string())?;
            let s=daily_at(&m,&mut d,t+50*k as i64)?;
            let (gate,send)=match value.cmp(&1900800){
                std::cmp::Ordering::Less=>("system_lower",0),std::cmp::Ordering::Equal=>("system_equal",0),
                std::cmp::Ordering::Greater=>("recap",1),
            };
            contains_all(&s,&[&format!("cpu_gate_0={gate}"),&format!("cpu_submitted_0={send}"),"cpu_goal_0=1900800"]);
            submitted+=send;
            assert_eq!(fs::read_to_string(p.root.join(&path))?.trim(),value.min(1900800).to_string());
            let s=daily_at(&m,&mut d,t+50*k as i64+5)?;
            contains_all(&s,&["cpu_submitted_0=0",&format!("cap_cpu_writes={}",submitted+1)]);
            assert_eq!(d.device().has_cpu_record(0),send!=0);
        }
        assert_eq!(submitted,4);assert!(d.finish()?.is_empty());
        m.check("2112000","4608000","900000000");
    }
    Ok(())
}

#[test]
fn external_raise_during_strict_trial_cancels_the_old_retraction()->io::Result<()> {
    let m=random_mirror(true)?;
    fs::write(m.0.config(),fs::read_to_string(m.0.config())?+"CPUMAX_RANDOM_EVIDENCE=1\n")?;
    let mut d=Daemon::claim(&m.0)?;let t=mono_ms();
    for i in 0..=11 {load_at(&m,&mut d,t,i,"dev.daily",0)?;}
    m.check("1785600","1977600","600000000");
    m.put(&format!("{C}/policy6/scaling_max_freq"),"2438400")?;
    let s=load_at(&m,&mut d,t,12,"dev.daily",0)?;
    contains_all(&s,&["cpu_submitted_6=1","cpu_gate_6=recap","cpu_max_khz_6=2112000"]);
    let s=load_at(&m,&mut d,t,13,"dev.daily",1<<6)?;
    contains_all(&s,&["cpu_submitted_6=0","cpu_result_6=matched"]);
    assert!(d.finish()?.is_empty());m.check("3628800","2438400","900000000");Ok(())
}

fn dynamic_stat(i:i64)->String{
    (0..8).map(|cpu|format!("cpu{cpu} {} 0 0 {}\n",10*i,90*i)).collect()
}

#[test]
fn dynamic_never_carries_over_to_another_app_or_reclaims_an_external_floor()->io::Result<()> {
    for reason in ["busy","touch","external","focus","charge","gap","changed","timeout","floor"] {
        let m=Mirror::new()?;let p=&m.0;
        let base=CONF.replace("CPU_PCT_LITTLE=55","CPU_PCT_LITTLE=56");
        fs::write(p.config(),format!("{base}LIMITER=1\nR4_OPT_LIMITER=1\nR4_OPT_DYNAMIC=1\nCHG_UNCAP=0\n"))?;
        let max=format!("{C}/policy0/scaling_max_freq");
        m.put(&format!("{C}/policy0/cpuinfo_cur_freq"),"1996800")?;
        m.put("proc/pressure/cpu","some avg10=0.00 total=1000\n")?;
        let mut d=Daemon::claim(p)?;
        let mut x=Input{now:mono_ms(),screen:Some(true),package:Some("dev.daily".into()),confirmed:true,source:"window".into(),..Input::default()};
        x.sample.stat_power="on";x.sample.psi_pct=0;x.sample.power_mw=1200;
        for i in 0..=10 {
            m.put("proc/stat",&dynamic_stat(i+1))?;
            assert!(d.prepare(p).is_some());let out=d.sampled(p,&x,true)?;
            if i<10 {assert!(!d.active_trial());} else {contains_all(&out,&["lim=1","lmwhy=matched"]);assert!(out.contains("dc_counts=1,1,0,"));}
            x.now+=350;
        }
        assert!(d.active_trial());m.check("1900800","2112000","600000000");
        match reason {
            "touch"=>{d.retire_short_trial(p)?;},
            "external"=>{m.put(&max,"1536000")?;d.retire_short_trial(p)?;},
            "charge"=>x.sample.charging=true,
            "focus"=>x.package=Some("dev.other".into()),
            "gap"=>{x.confirmed=false;x.package=None;},
            "timeout"=>x.now+=1500,
            "changed"=>{fs::write(p.config(),base.replace("LITTLE=56","LITTLE=44"))?;assert!(d.prepare(p).is_some());},
            "floor"=>m.put(&max,"787200")?,
            _=>x.sample.psi_pct=98,
        }
        let out=d.sampled(p,&x,true)?;
        assert!(!d.active_trial(),"{reason}");assert!(out.contains("\nlim=0\n"));
        let expected=match reason{"external"|"changed"=>"1536000","floor"=>"787200",_=>"1996800"};
        m.check(expected,"2112000","600000000");
        if !matches!(reason,"gap"|"charge"|"changed"|"floor"){
            m.put(&max,"2112000")?;x.now+=350;d.sampled(p,&x,true)?;
            m.check("1996800","2112000","600000000");
        }
        assert!(d.finish()?.is_empty());
        if reason=="floor"{assert_eq!(fs::read_to_string(p.root.join(&max))?.trim(),"787200");}
    }Ok(())
}
