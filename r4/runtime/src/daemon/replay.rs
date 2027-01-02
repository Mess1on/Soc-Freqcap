// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0
//! A fixed, offline coordinator tape. Run with --nocapture against either
//! coordinator. The tape validates variable identities before substituting
//! tokens; all other fields, including blank lines and ordering, are compared.
use super::*;
use std::{
    collections::BTreeSet,
    fs,
    os::unix::fs::{DirBuilderExt, MetadataExt},
};

const CONF: &str = "STRATEGY=cap\nCPU_PCT_BIG=60\nCPUMAX_HALF_STEP=0\nGPU_PCT=70\nFAS_ENABLED=0\n";
const CPU: &str = "sys/devices/system/cpu/cpufreq/policy0";
const GPU: &str = "sys/class/kgsl/kgsl-3d0";
struct Mirror(Paths);
impl Drop for Mirror {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0.root);
    }
}
impl Mirror {
    fn new() -> io::Result<Self> {
        use std::sync::atomic::{AtomicUsize, Ordering};
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let root = std::env::temp_dir().canonicalize()?.join(format!(
            "soc-coordinator-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::DirBuilder::new().mode(0o700).create(&root)?;
        let m = Self(Paths::at(&root));
        for (dir, files) in [
            (
                CPU,
                &[
                    ("related_cpus", "0"),
                    ("scaling_max_freq", "3000000"),
                    ("scaling_min_freq", "500000"),
                    ("cpuinfo_max_freq", "3000000"),
                    ("cpuinfo_min_freq", "500000"),
                    ("cpuinfo_cur_freq", "900000"),
                    (
                        "scaling_available_frequencies",
                        "500000 1200000 1800000 3000000",
                    ),
                ][..],
            ),
            (
                GPU,
                &[
                    ("max_gpuclk", "900000000"),
                    ("min_gpuclk", "300000000"),
                    ("gpu_available_frequencies", "300000000 600000000 900000000"),
                ],
            ),
            (
                "proc/sys/kernel/random",
                &[("boot_id", "11111111-2222-3333-4444-555555555555\n")],
            ),
        ] {
            fs::create_dir_all(root.join(dir))?;
            for (file, value) in files {
                fs::write(root.join(dir).join(file), value)?;
            }
        }
        fs::create_dir_all(&m.0.data)?;
        fs::create_dir_all(m.0.runtime.parent().unwrap())?;
        fs::write(m.0.config(), CONF)?;
        fs::write(m.0.data.join("games.txt"), "dev.game\ndev.both\n")?;
        fs::write(m.0.data.join("app_modes.conf"), "dev.both=full\n")?;
        Ok(m)
    }
    fn trace(&self, d: &Daemon, text: &str, start: i64) -> io::Result<()> {
        let p = &self.0;
        assert_eq!(fs::read_to_string(p.status())?, text);
        assert!(text.len() <= 8191);
        let mut keys = BTreeSet::new();
        let mut lines = Vec::new();
        for line in text.lines() {
            if let Some((key, value)) = line.split_once('=') {
                assert!(keys.insert(key));
                match key {
                    "pid" => {
                        assert_eq!(value, std::process::id().to_string());
                        lines.push("pid=<owner>");
                        continue;
                    }
                    "snapshot_ms" => {
                        assert!((start..=mono_ms()).contains(&value.parse().unwrap()));
                        lines.push("snapshot_ms=<now>");
                        continue;
                    }
                    "kin_loaded" => {
                        assert_eq!(Some(value), d.cfg.kin_loaded(d.stamp.unwrap()).as_deref());
                        lines.push("kin_loaded=<generation>");
                        continue;
                    }
                    _ => {}
                }
            }
            lines.push(line);
        }
        assert!(
            keys.contains("kin_loaded") && keys.contains("pid") && keys.contains("snapshot_ms")
        );
        assert!(text.ends_with('\n'));
        let journal = match fs::read_to_string(p.runtime.join("caps.saved")) {
            Err(e) if e.kind() == io::ErrorKind::NotFound => String::new(),
            other => other?,
        };
        let mut rows = Vec::new();
        for line in journal.lines() {
            let mut row: Vec<_> = line.split_ascii_whitespace().collect();
            let node = fs::metadata(p.root.join(row[0].strip_prefix('/').unwrap()))?;
            assert_eq!(row[6], node.dev().to_string());
            assert_eq!(row[7], node.ino().to_string());
            row[6] = "<dev>";
            row[7] = "<inode>";
            rows.push(row);
        }
        assert_eq!(d.e.pending().records, rows.len());
        let cpu = fs::read_to_string(p.root.join(CPU).join("scaling_max_freq"))?;
        let gpu = fs::read_to_string(p.root.join(GPU).join("max_gpuclk"))?;
        println!(
            "TAPE {:?} {:?} {:?} {cpu:?} {gpu:?} {rows:?} {lines:?}",
            d.scene,
            d.submitted,
            d.e.pending()
        );
        Ok(())
    }
}

#[test]
fn generation_changed_after_plan_revokes_the_entire_apply() -> io::Result<()> {
    let m = Mirror::new()?;
    let p = &m.0;
    let mut d = Daemon::claim(p)?;
    assert!(d.prepare(p).is_some());
    let input = Input {
        now: 1000,
        package: Some("dev.daily".into()),
        screen: Some(true),
        confirmed: true,
        ..Input::default()
    };
    let decision = d.selector.decide(
        &d.cfg,
        &input,
        true,
        Previous {
            scene: d.scene,
            last_daily: None,
            same_session: false,
            retry: false,
            journaled: false,
            failures: 0,
        },
    );
    assert_eq!(decision.action(false, false), ControlAction::Apply);
    fs::write(p.data.join(".scene.pending"), "incomplete")?;
    d.execute(p, &input, decision)?;
    assert_eq!((d.scene, d.action), (Scene::Recovery, ControlAction::Hold));
    assert!(!d.submitted.into_iter().any(|b| b));
    assert!(!p.runtime.join("caps.saved").exists());
    assert_eq!(
        fs::read_to_string(p.root.join(CPU).join("scaling_max_freq"))?,
        "3000000"
    );
    assert_eq!(
        fs::read_to_string(p.root.join(GPU).join("max_gpuclk"))?,
        "900000000"
    );
    assert!(d.finish()?.is_empty());
    Ok(())
}

#[test]
fn frozen_receipt_retains_readback_and_drops_only_whole_extension() -> io::Result<()> {
    let m = Mirror::new()?;
    let p = &m.0;
    let mut d = Daemon::claim(p)?;
    let input = Input {
        now: 1000,
        package: Some("dev.daily".into()),
        screen: Some(true),
        confirmed: true,
        ..Input::default()
    };
    assert!(d.prepare(p).is_some());
    d.sampled(p, &input, true)?;
    let max = p.root.join(CPU).join("scaling_max_freq");
    let fas = "fas_api=2\nfas_effective=0\nfas_pending=0\n";
    let receipt = d.observe_receipt(p, &input)?;
    let before = receipt.render(fas);
    fs::write(&max, "1200000")?;
    assert_eq!(receipt.render(fas), before);
    assert!(before.contains("cpucur_0=1800000\n"));
    assert!(before.contains("cpu_cur_khz_0=900000\n"));
    let fill = 8191 - before.len() - "fixture=\n".len();
    let exact = receipt.render(&format!("{fas}fixture={}\n", "x".repeat(fill)));
    assert_eq!(exact.len(), 8191);
    assert!(exact.contains("control_action=apply\n"));
    // The extra counters are optional, but the pre-existing control receipt
    // still gets its original budget. Exercise both byte-exact boundaries.
    assert!(exact.contains("eff_energy="));
    let no_metrics=receipt.render(&format!("{fas}fixture={}\n", "x".repeat(fill+1)));
    assert!(!no_metrics.contains("eff_") && no_metrics.contains("control_action=apply\n"));
    let legacy_fill=fill + before.len()-before.find("eff_energy=").unwrap();
    let max_legacy=receipt.render(&format!("{fas}fixture={}\n", "x".repeat(legacy_fill)));
    assert_eq!(max_legacy.len(),8191);
    assert!(max_legacy.contains("control_action=apply\n") && !max_legacy.contains("eff_energy="));
    let overflow = receipt.render(&format!("{fas}fixture={}\n", "x".repeat(legacy_fill + 1)));
    assert_eq!(overflow.matches("fas_effective=").count(), 1);
    assert!(overflow.contains(fas) && overflow.contains("cpucur_0=1800000\n"));
    assert!(
        !overflow.contains("control_action=")
            && !overflow.contains("cpu_plan_")
            && !overflow.contains("gpu_plan=")
    );
    assert!(overflow.len() <= 8191);
    let changed = d.observe_receipt(p, &input)?.render(fas);
    assert!(changed.contains("cpu_result_0=unconfirmed\n"));
    assert!(changed.contains("cpucur_0=1200000\n"));
    assert_eq!(fs::read_to_string(&max)?, "1200000");
    assert!(d.finish()?.is_empty());
    Ok(())
}

#[test]
fn same_peak_without_table_does_not_inherit_a_sibling_write() -> io::Result<()> {
    let m = Mirror::new()?;
    let p = &m.0;
    let sibling = p.root.join(CPU).with_file_name("policy1");
    fs::create_dir(&sibling)?;
    for (key, value) in [
        ("related_cpus", "1"),
        ("scaling_min_freq", "500000"),
        ("scaling_max_freq", "3000000"),
        ("cpuinfo_min_freq", "500000"),
        ("cpuinfo_max_freq", "3000000"),
    ] {
        fs::write(sibling.join(key), value)?;
    }
    let mut d = Daemon::claim(p)?;
    assert!(d.prepare(p).is_some());
    let input = Input {
        now: 1000,
        package: Some("dev.daily".into()),
        screen: Some(true),
        confirmed: true,
        ..Input::default()
    };
    let text = d.sampled(p, &input, true)?;
    for field in [
        "cpu_submitted_0=1",
        "cpu_submitted_1=0",
        "cpucur_0=1800000",
        "cpucur_1=3000000",
    ] {
        assert!(text.lines().any(|line| line == field), "{field}");
    }
    assert!(!text.contains("kin_tune_axes="));
    assert!(d.finish()?.is_empty());
    Ok(())
}

#[test]
fn same_input_tape() -> io::Result<()> {
    let m = Mirror::new()?;
    let p = &m.0;
    let mut d = Daemon::claim(p)?;
    for (i, (pkg, action)) in [
        ("dev.daily", "apply"),
        ("", "hold"),
        ("dev.daily", "apply"),
        ("dark", "hold"),
        ("dev.daily", "apply"),
        ("dev.daily", "hold"),
        ("dev.daily", "hold"),
        ("dev.daily", "handoff"),
        ("dev.daily", "apply"),
        ("dev.game", "handoff"),
        ("dev.game", "handoff"),
        ("dev.both", "handoff"),
    ]
    .into_iter()
    .enumerate()
    {
        if i == 5 {
            fs::write(p.config(), "STRATEGY=cap\nSTRATEGY=smart\n")?;
        }
        if i == 8 {
            fs::write(p.config(), CONF)?;
        }
        if i == 9 {
            fs::write(p.root.join(CPU).join("scaling_max_freq"), "1200000")?;
        }
        let loaded = d.prepare(p).is_some();
        let input = Input {
            now: 10_000 + i as i64 * 500,
            package: (!matches!(pkg, "" | "dark")).then(|| pkg.into()),
            confirmed: !matches!(pkg, "" | "dark"),
            screen: Some(pkg != "dark"),
            source: "window".into(),
            sample: sf_sensors::Sample {
                charging: i == 9,
                ..Default::default()
            },
            ..Input::default()
        };
        let start = mono_ms();
        let text = d.sampled(p, &input, loaded)?;
        assert_eq!(d.action.label(), action, "step {i}");
        m.trace(&d, &text, start)?;
    }
    assert_eq!(d.scene, Scene::Full);
    assert!(d.finish()?.is_empty());
    assert!(!p.status().exists() && !p.runtime.join("caps.saved").exists());
    assert_eq!(
        fs::read_to_string(p.root.join(CPU).join("scaling_max_freq"))?.trim(),
        "1200000"
    );
    Ok(())
}

#[test]
fn repeated_msm_only_saves_redundant_wakes_and_changed_facts_abort() ->io::Result<()> {
    let m=Mirror::new()?;let p=&m.0;
    let msm=p.root.join("sys/kernel/msm_performance/parameters/cpu_max_freq");
    let max=p.root.join(CPU).join("scaling_max_freq");
    let brightness=p.root.join("sys/class/backlight/panel0-backlight/brightness");
    let tasks=p.root.join("dev/cpuset/top-app/cgroup.procs");
    let supply=p.root.join("sys/class/power_supply/battery/status");
    for (path,content) in [(&msm,"0:2100000"),(&brightness,"90"),(&max,"2100000"),(&supply,"Discharging"),(&tasks,"33")] {
        fs::create_dir_all(path.parent().unwrap())?;fs::write(path,content)?;
    }
    fs::create_dir_all(p.root.join("proc/33"))?;
    fs::write(p.root.join("proc/33/cmdline"),"dev.daily\0")?;
    fs::write(p.root.join(GPU).join("max_gpuclk"),"600000000")?;
    let mut d=Daemon::claim(p)?;
    let mut focus=sf_foreground::Observer::default();
    fs::write(p.runtime.join("dumpsys_power"),"mWakefulness=Awake\n")?;
    assert!(focus.sample(&p.root,1000,false).confirmed);
    assert!(d.prepare(p).is_some());
    let mut input=Input{screen:Some(true),confirmed:true,package:Some("dev.daily".into()),source:"top".into(),..Input::default()};
    input.sample.stat_power="on";
    let mut text=String::new();
    for k in 0..5 {
        input.now=1000+k*400;
        text=d.sampled(p,&input,true)?;
        assert!(text.contains("eff_axis_0=vote,1800000,2100000,"),"{text}");
        assert!(text.contains("eff_axis_16=equal,600000000,600000000,"));
    }
    let now=mono_ms();
    assert!(d.redundant_vote(p,1,now,&focus));
    assert!(!d.redundant_vote(p,3,now,&focus));
    for (path,temp_value,original) in [(&msm,"0:1800000","0:2100000"),(&msm,"0:3000000","0:2100000"),(&msm,"bad","0:2100000"),
        (&max,"2400000","2100000"),(&supply,"Charging","Discharging"),(&brightness,"0","90"),(&tasks,"32","33")] {
        fs::write(path,temp_value)?;
        assert!(!d.redundant_vote(p,1,now,&focus));
        fs::write(path,original)?;
    }
    assert_eq!(text,fs::read_to_string(p.status())?);
    assert_eq!(fs::read_to_string(&max)?,"2100000");
    // One real application, an IME and a native worker. A duplicate may
    // wait but the signature must NEVER become a confirmed focus itself.
    let stat=|i,stamp|format!("{i} (task) S {}{stamp} 0", "0 ".repeat(18));
    for (id,name) in [(33,"dev.daily"),(34,"com.android.systemui"),(35,"system_server")] {
        let dir=p.root.join(format!("proc/{id}"));fs::create_dir_all(&dir)?;
        fs::write(dir.join("cmdline"),name)?;fs::write(dir.join("stat"),stat(id,99))?;
    }
    fs::write(&tasks,"33 34 35")?;
    fs::write(p.runtime.join("dumpsys_window"),"mCurrentFocus=Window{1 u0 dev.daily/.A}")?;
    input.source="window".into();input.overlay_valid=true;
    for _ in 0..4 {input.now+=400;d.sampled(p,&input,true)?;}
    let now=mono_ms();assert_eq!(focus.sample(&p.root,now,false).source,"window");
    assert!(!focus.stable_lit(&p.root));
    assert!(!d.replay_duplicate(p,1,now,&focus,false));
    assert!(d.replay_duplicate(p,1,now,&focus,true));
    fs::write(p.root.join("proc/35/stat"),stat(35,100))?;
    assert!(!d.replay_duplicate(p,1,now,&focus,true));
    fs::write(p.root.join("proc/35/cmdline"),"dev.other")?;
    assert!(focus.sample(&p.root,now,false).confirmed);
    assert!(!d.replay_duplicate(p,1,now,&focus,true));
    fs::write(&tasks,"33")?;assert!(focus.sample(&p.root,now,false).confirmed);
    fs::write(p.config(),format!("{CONF}LIMITER=1\n"))?;
    assert!(!d.redundant_vote(p,1,now,&focus));
    assert!(d.finish()?.is_empty()); Ok(())
}

#[test]
fn shadow_observer_never_submits_and_focus_edges_clear_the_candidate() -> io::Result<()> {
    let mut m=Mirror::new()?;m.0.replay_age_ms=Some(0);let p=&m.0;
    fs::write(p.root.join(CPU).join("scaling_available_frequencies"),"500000 1200000 1700000 1800000 3000000")?;
    fs::write(p.root.join(CPU).join("cpuinfo_cur_freq"),"1800000")?;
    let mut d=Daemon::claim(p)?;
    let mut input=Input{now:10000,screen:Some(true),confirmed:true,package:Some("dev.daily".into()),source:"top".into(),overlay_valid:true,..Input::default()};
    input.sample.stat_power="on";input.sample.psi_total_us=Some(900);input.sample.psi_pct=0;
    input.sample.temperature_milli=35000;
    let mut frame=String::new();
    for i in 1..=11 {
        fs::create_dir_all(p.root.join("proc"))?;
        fs::write(p.root.join("proc/stat"),format!("cpu0 {} 0 0 {} 0 0 0 0\n",i*5,i*45))?;
        assert!(d.prepare(p).is_some());input.sample.measured_ms=Some(crate::service::elapsed_ms());
        frame=d.sampled(p,&input,true)?;
        assert_eq!(fs::read_to_string(p.root.join(CPU).join("scaling_max_freq"))?.trim(),"1800000");
        assert!(d.temporary.iter().all(Option::is_none));
        if i>1 {assert!(!d.submitted[0]);}
        input.now+=500;
    }
    assert!(frame.contains("eff_observer=1,0,0,0,"));
    assert!(frame.contains("eff_shadow=candidate,0,1800000,1700000,1,0,0"),"{frame}");
    input.sample.psi_total_us=Some(60000);
    fs::write(p.root.join("proc/stat"),"cpu0 60 0 0 540 0 0 0 0\n")?;
    let busy=d.sampled(p,&input,true)?;
    assert!(busy.contains("eff_shadow=rebound,0,0,0,1,0,1"));
    assert_eq!(d.e.pending().settling,0);
    input.package=Some("dev.other".into());input.now+=500;
    let changed=d.sampled(p,&input,true)?;
    assert!(changed.contains("eff_shadow=guard,0,0,0,0,0,0"));
    assert!(changed.contains("eff_observer=1,0,1,0,"));
    input.confirmed=false;input.now+=500;
    assert!(d.sampled(p,&input,true)?.contains("eff_shadow=protected,0,0,0,0,0,0"));
    assert!(d.finish()?.is_empty());
    assert_eq!(fs::read_to_string(p.root.join(CPU).join("scaling_max_freq"))?.trim(),"3000000");Ok(())
}

#[test]
fn external_peak_recaps_without_switching_apps() ->io::Result<()> {
    let m=Mirror::new()?;let p=&m.0;
    let msm=p.root.join("sys/kernel/msm_performance/parameters/cpu_max_freq");
    let max=p.root.join(CPU).join("scaling_max_freq");
    fs::create_dir_all(msm.parent().unwrap())?;
    fs::write(&msm,"0:2100000")?;fs::write(&max,"2100000")?;
    let mut d=Daemon::claim(p)?;assert!(d.prepare(p).is_some());
    let mut input=Input{screen:Some(true),confirmed:true,package:Some("dev.daily".into()),source:"window".into(),..Input::default()};
    input.sample.stat_power="on";
    input.now=1000; let a=d.sampled(p,&input,true)?;
    assert!(a.contains("cpu_gate_0=msm_vote\n"));
    input.now+=60;let same=d.sampled(p,&input,true)?;
    assert!(same.contains("cpu_submitted_0=0\n"));
    fs::write(&max,"2400000")?;input.now+=40;
    d.sampled(p,&input,true)?; assert!(!d.submitted[0]);
    fs::write(&msm,"0:3000000")?;fs::write(&max,"3000000")?;
    input.now+=70;let b=d.sampled(p,&input,true)?;
    assert!(b.contains("cpu_gate_0=recap\n") && d.submitted[0]);
    assert_eq!(fs::read_to_string(&max)?.trim(),"1800000");
    input.package=Some("dev.other".into());input.now+=400;
    assert!(d.sampled(p,&input,true)?.contains("cpu_submitted_0=0\n"));
    assert_eq!(fs::read_to_string(&max)?.trim(),"1800000");
    assert!(d.finish()?.is_empty());assert_eq!(fs::read_to_string(max)?.trim(),"3000000");Ok(())
}

#[test]
fn ordinary_plateau_recaps_after_a_vendor_raise_and_releases_latest_baseline() -> io::Result<()> {
    let mut m=Mirror::new()?;m.0.replay_age_ms=Some(0);let p=&m.0; let max=p.root.join(CPU).join("scaling_max_freq");
    fs::write(p.root.join(CPU).join("scaling_available_frequencies"),"500000 1200000 1800000 2100000 2400000 3000000")?;
    let msm=p.root.join("sys/kernel/msm_performance/parameters/cpu_max_freq");
    fs::create_dir_all(msm.parent().unwrap())?;fs::write(&msm,"0:2100000")?;fs::write(&max,"2100000")?;
    fs::write(p.root.join(GPU).join("max_gpuclk"),"600000000")?;
    let mut d=Daemon::claim(p)?;assert!(d.prepare(p).is_some());
    let mut x=Input{screen:Some(true),confirmed:true,package:Some("dev.daily".into()),source:"window".into(),overlay_valid:true,..Input::default()};
    x.sample.stat_power="on";
    let fqm=p.root.join("proc/oplus_freqreq_monitor");fs::create_dir_all(&fqm)?;
    fs::write(fqm.join("fqm_enable"),"enabled=1\n")?;
    fs::write(fqm.join("fqm_dump_enable"),"1\n")?;
    fs::write(fqm.join("fqm_dump"),"stale")?;
    let mut frames=0;
    for k in 0..=5 {
        x.now=1000+350*k;
        let receipt=d.sampled(p,&x,true)?;
        assert!(receipt.contains("cpu_goal_0=1800000\n"));
        assert_eq!(d.submitted[0],k==0);assert!(d.e.has_cpu_record(0));
        assert_eq!(fs::read_to_string(&max)?.trim(),"1800000");
        assert_eq!(d.events.armed[0],1800000);
        frames+=1;
    }
    assert_eq!(frames,6);
    // A new maximum between the normal 250 ms retries must still pass the
    // full scene + node checks. Event subscription is *not* the writer.
    fs::write(&msm,"0:3000000")?;fs::write(&max,"3000000")?;x.now+=170;
    let external=d.sampled(p,&x,true)?;assert!(d.submitted[0]);
    assert!(external.contains("cpu_gate_0=recap") && d.e.has_cpu_record(0));
    assert_eq!(fs::read_to_string(&max)?.trim(),"1800000");
    x.package=Some("dev.game".into());x.now+=100;
    let released=d.sampled(p,&x,true)?;assert!(released.contains("eff_watch=0,"));
    assert_eq!(d.events.armed,[0;16]);assert_eq!(fs::read_to_string(&max)?.trim(),"3000000");
    assert!(d.finish()?.is_empty());Ok(())
}

#[test]
fn daily_counts_camera_and_handoff_but_not_listed_game() -> io::Result<()> {
    let m=Mirror::new()?;let p=&m.0;let mut d=Daemon::claim(p)?;assert!(d.prepare(p).is_some());
    let mut x=Input{screen:Some(true),confirmed:true,package:Some("dev.daily".into()),source:"window".into(),..Input::default()};
    x.sample.daily_mw=Some(1000);x.sample.stat_power="on";d.record_daily(1000,true,&x);
    x.camera=true;x.package=Some("dev.camera".into());x.sample.daily_mw=Some(3000);x.sample.stat_power="handback";
    d.record_daily(2000,true,&x);d.record_daily(2500,true,&x);
    x.camera=false;x.package=Some("dev.both".into());d.record_daily(3000,true,&x);d.record_daily(4000,true,&x);
    x.confirmed=false;d.record_daily(4500,true,&x);d.record_daily(5500,true,&x);
    let mut s=String::new();d.eff.render(&mut s);
    assert!(s.contains("eff_daily=3000,1500,3500,0,1000,1500,0,0,0,0\n"),"{s}");
    assert!(!d.e.has_records());assert!(d.finish()?.is_empty());Ok(())
}

#[test]
fn extension_is_one_shot_and_floor_or_power_changes_veto_it()->io::Result<()> {
    let mut m=Mirror::new()?;m.0.replay_age_ms=Some(0);let p=&m.0;
    let low=p.root.join(CPU).join("scaling_min_freq");
    let max=p.root.join(CPU).join("scaling_max_freq");
    let power=p.root.join("sys/class/power_supply/battery/status");
    let panel=p.root.join("sys/class/backlight/panel0-backlight/brightness");
    let member=p.root.join("dev/cpuset/top-app/cgroup.procs");
    for (path,content) in [(&power,"Discharging"),(&panel,"64"),(&member,"33 34"),(&max,"1800000")] {
        fs::create_dir_all(path.parent().unwrap())?;fs::write(path,content)?;
    }
    for (id,name) in [(33,"dev.daily"),(34,"system_server")] {
        let dir=p.root.join(format!("proc/{id}"));fs::create_dir_all(&dir)?;
        fs::write(dir.join("cmdline"),name)?;
        fs::write(dir.join("stat"),format!("{id} (a) S {}100 0","0 ".repeat(18)))?;
    }
    fs::write(p.root.join(GPU).join("max_gpuclk"),"600000000")?;
    fs::write(p.config(),format!("{CONF}PROBE_CADENCE=1\nCPUMAX_RANDOM_DROP_PCT=10\n"))?;
    let mut d=Daemon::claim(p)?;let mut focus=sf_foreground::Observer::default();
    fs::write(p.runtime.join("dumpsys_power"),"mWakefulness=Awake\n")?;
    fs::write(p.runtime.join("dumpsys_window"),"mCurrentFocus=Window{1 u0 dev.daily/.App}\n")?;
    let mut input=Input{screen:Some(true),package:Some("dev.daily".into()),confirmed:true,source:"window".into(),overlay_valid:true,..Input::default()};
    input.sample.stat_power="on";input.sample.temperature_milli=42500;input.sample.psi_pct=1;
    input.sample.avg10x100=130;input.sample.power_mw=850;input.sample.psi_steps=0;
    let mut warm=|d:&mut Daemon,observer:&mut sf_foreground::Observer|->io::Result<()> {
        assert!(d.prepare(p).is_some());let now=mono_ms();
        assert_eq!(observer.sample(&p.root,now,false).source,"window");
        input.sample.measured_ms=Some(crate::service::elapsed_ms());input.now=now;
        d.sampled(p,&input,true)?;
        // The real sampler has already validated the current frame. Only the
        // spacing between prior receipts is modeled (avoid timing-dependent CI).
        assert!(d.eff.eligible && d.pace_allowed(&input,0));
        let mut b=[(0,0);16];b[0]=(500000,1800000);
        d.cancel_pace();for i in 0..4{d.eff.pace.record(now-1050+350*i,b,600000000,true);}
        assert!(d.can_checkpoint());Ok(())
    };
    warm(&mut d,&mut focus)?;
    let old=fs::read(p.status())?;
    assert!(d.defer_window(p,&focus,mono_ms()+350));assert!(!d.can_checkpoint());
    assert_eq!(old,fs::read(p.status())?);
    for (path,change,base) in [(&low,"633600","500000"),(&max,"1200000","1800000"),(&member,"34","33 34"),(&power,"Charging","Discharging"),(&panel,"0","64")] {
        warm(&mut d,&mut focus)?;fs::write(path,change)?;
        assert!(!d.defer_window(p,&focus,mono_ms()+350));assert!(!d.can_checkpoint());
        assert_eq!(fs::read_to_string(path)?,change);fs::write(path,base)?;
    }
    warm(&mut d,&mut focus)?;fs::write(p.config(),format!("{CONF}PROBE_CADENCE=0\n"))?;
    assert!(!d.defer_window(p,&focus,mono_ms()+350));assert!(d.prepare(p).is_some());
    assert!(!d.pace_allowed(&input,0));assert!(d.finish()?.is_empty());Ok(())
}

#[test]
fn dark_scope_does_not_transfer_to_interactive_or_untrusted_frames()->io::Result<()> {
    let m=Mirror::new()?;let p=&m.0;let mut d=Daemon::claim(p)?;
    assert!(d.prepare(p).is_some());
    let mut x=Input{now:mono_ms(),screen:Some(false),..Input::default()};
    x.sample.stat_power="off";d.sampled(p,&x,true)?;
    assert!(d.dark_retry_scope(p));
    d.game_pending=true;assert!(!d.dark_retry_scope(p));d.game_pending=false;
    d.failures=1;assert!(!d.dark_retry_scope(p));d.failures=0;
    for scene in [Scene::Full,Scene::Game,Scene::Charging,Scene::Recovery,Scene::Camera,Scene::Normal,Scene::ScreenCap] {
        d.scene=scene;assert!(!d.dark_retry_scope(p));
    }
    d.scene=Scene::Off;
    fs::write(p.data.join(".scene.pending"),"waiting")?;assert!(!d.dark_retry_scope(p));
    fs::remove_file(p.data.join(".scene.pending"))?;
    x.screen=None;d.sampled(p,&x,true)?;assert!(!d.dark_retry_scope(p));
    assert!(d.finish()?.is_empty());Ok(())
}

#[test]
fn private_audit_has_no_authority_or_export_and_invalidates()->io::Result<()>{
    use std::os::unix::fs::PermissionsExt;
    let mut m=Mirror::new()?;m.0.replay_age_ms=Some(0);let p=&m.0;
    let mut d=Daemon::claim(p)?;assert!(d.prepare(p).is_some());
    let mut x=Input{now:10000,screen:Some(true),confirmed:true,package:Some("dev.daily".into()),source:"window".into(),overlay_valid:true,..Input::default()};
    x.frame.category=Some(3);x.sample.stat_power="on";x.sample.power_mw=900;x.sample.psi_pct=0;
    x.sample.psi_total_us=Some(100);x.sample.temperature_milli=38000;
    let report=p.runtime.join("eco.frame");let max=p.root.join(CPU).join("scaling_max_freq");
    fs::write(p.root.join(CPU).join("cpuinfo_cur_freq"),"1800000")?;
    let step=|d:&mut Daemon,x:&mut Input|->io::Result<()>{
        assert!(d.prepare(p).is_some());x.now+=500;x.sample.measured_ms=Some(crate::service::elapsed_ms());
        let s=d.sampled(p,x,true)?;assert!(!s.contains("audit_")&&!s.contains("pace_ready="));
        assert_eq!(fs::read_to_string(&max)?.trim(),"1800000","at {} {}",x.now,d.action.label());assert!(!d.active_trial());Ok(())
    };
    step(&mut d,&mut x)?;assert!(d.eff.audit.is_none());
    let held=fs::read(p.runtime.join("caps.saved"))?;
    for conf in ["ECO_AUDIT=0\n","ECO_AUDIT=1\nECO_AUDIT=1\n","ECO_AUDIT=on\n","ECO_AUDIT =1\n"]{
        fs::write(p.config(),format!("{CONF}{conf}"))?;step(&mut d,&mut x)?;assert!(d.eff.audit.is_none());
    }
    assert!(!report.exists());
    fs::write(p.config(),format!("{CONF}CHG_UNCAP=0\nECO_AUDIT=1\n"))?;step(&mut d,&mut x)?;
    let emit=|d:&mut Daemon,time|->io::Result<String>{d.eff.audit.as_mut().unwrap().publish(p,time);fs::read_to_string(&report)};
    let protected=emit(&mut d,1000)?;assert!(protected.contains("audit_reason=protected"));
    assert_eq!(fs::metadata(&report)?.permissions().mode()&0o777,0o600);
    fs::write(p.data.join("app_categories.conf"),"tool=dev.daily\n")?;
    for i in 0..=10 {
        fs::write(p.root.join("proc/stat"),format!("cpu0 {} 0 0 {}\n",5*i,45*i))?;
        let stats=p.root.join(CPU).join("stats");fs::create_dir_all(&stats)?;
        fs::write(stats.join("time_in_state"),format!("500000 0\n1200000 0\n1800000 {}\n3000000 0\n",50*i))?;
        step(&mut d,&mut x)?;
    }
    let fresh=emit(&mut d,20000)?;
    assert!(fresh.contains("audit_reason=no_model")&&!fresh.contains("dev.daily"),"{fresh}");
    assert!(fresh.len()<4096);
    x.sample.charging=true;step(&mut d,&mut x)?;
    assert_eq!(emit(&mut d,20999)?,fresh);
    assert!(emit(&mut d,36000)?.contains("audit_reason=protected"));
    assert_eq!(held,fs::read(p.runtime.join("caps.saved"))?);
    fs::write(p.config(),CONF)?;assert!(d.prepare(p).is_some());assert!(!report.exists());assert!(d.eff.audit.is_none());
    assert!(d.finish()?.is_empty());Ok(())
}

#[test]
fn impossible_step_saves_work_but_never_grants_event_coalescing()->io::Result<()>{
    let mut m=Mirror::new()?;m.0.replay_age_ms=Some(0);let p=&m.0;
    fs::write(p.config(),format!("{CONF}PROBE_CADENCE=1\nECO_AUDIT=1\nR4_OPT_LIMITER=1\nR4_OPT_DYNAMIC=1\nLIMITER=1\n"))?;
    let mut x=Input{now:10000,screen:Some(true),confirmed:true,package:Some("dev.daily".into()),source:"window".into(),overlay_valid:true,..Input::default()};
    x.sample.stat_power="on";x.sample.power_mw=900;x.sample.psi_pct=0;x.sample.temperature_milli=39000;
    let mut d=Daemon::claim(p)?;assert!(d.prepare(p).is_some());
    for _ in 0..6 {x.now+=400;x.sample.measured_ms=Some(crate::service::elapsed_ms());d.sampled(p,&x,true)?;}
    assert!(d.eff.only_wait && !d.eff.eligible && !d.eff.window_frame && !d.active_trial());
    let f=p.root.join(CPU).join("scaling_available_frequencies");
    fs::write(f,"500000 1200000 1700000 1800000 3000000")?;
    x.now+=400;d.sampled(p,&x,true)?;assert!(!d.eff.only_wait && !d.can_checkpoint());
    assert!(d.finish()?.is_empty());Ok(())
}

#[test]
fn private_audit_ignores_aliases_and_never_authorizes_control(){
    use crate::config::{Fields, Config};
    for flag in ["1","01","true","1\nECO_AUDIT=1","1 #foo","1 "] {
        let cfg=Config::parse(Fields::parse(&format!("STRATEGY=cap\nECO_AUDIT={flag}\nLIMITER=1\n")));
        assert!(!cfg.enabled("LIMITER"));
        assert_eq!(cfg.fields.get("ECO_AUDIT")==Some("1"),flag=="1");
    }
}
#[test]
fn passive_window_still_recaps_vendor_max_and_respects_external_floor()->io::Result<()> {
    let mut m=Mirror::new()?;m.0.replay_age_ms=Some(0);let p=&m.0;
    fs::write(p.config(),format!("{CONF}PROBE_CADENCE=1\nR4_OPT_LIMITER=1\nR4_OPT_DYNAMIC=1\nLIMITER=1\n"))?;
    let mut d=Daemon::claim(p)?;
    let mut x=Input{screen:Some(true),confirmed:true,package:Some("dev.ordinary".into()),source:"window".into(),overlay_valid:true,..Input::default()};
    x.sample.stat_power="on";x.sample.power_mw=900;x.sample.psi_pct=0;x.sample.temperature_milli=39000;
    let node=p.root.join(CPU).join("scaling_max_freq");
    for (j,incoming) in [3000000,1800000,1200000,1800000,3000000,1800000].iter().enumerate(){
        fs::write(&node,incoming.to_string())?; x.now=1000+j as i64*400;
        assert!(d.prepare(p).is_some());x.sample.measured_ms=Some(crate::service::elapsed_ms());d.sampled(p,&x,true)?;
        assert_eq!(fs::read_to_string(&node)?.trim(),(*incoming).min(1800000).to_string());
        assert!(!d.active_trial() && !d.eff.eligible && d.eff.audit.is_none());
    }
    assert!(d.finish()?.is_empty());Ok(())
}
