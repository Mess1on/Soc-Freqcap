// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0
use super::{execute, schema, Error, LIMIT};
use std::collections::BTreeSet;

fn call(args: &[&str], text: &str) -> String {
    execute(args, text.as_bytes()).unwrap()
}

#[test]
fn ordered_wire_keys_and_export_exceptions() {
    let keys = call(&["conf_keys"], "");
    assert_eq!(keys.lines().collect::<BTreeSet<_>>().len(), 248);
    assert_eq!(keys.lines().count(), 248);
    assert!(keys.starts_with("STRATEGY\nAPP_SWITCH_TIER\nINTERVAL\n"));
    assert!(keys.ends_with("SCENE_GAME_GPU\nSCENE_GAME_CORE\n"));
    assert!(!keys.contains("CPU_GOVERNOR"));
    let raw = "#GPU_PCT=23\nGPU_PCT=\"45\"  # note\nCPU_GOVERNOR=''\nSCREEN_STATE_PATH=\n";
    let ui = call(&["conf_get"], raw);
    assert_eq!(ui.lines().count(), 249);
    assert_eq!(ui, call(&["conf_sync"], raw));
    for entry in ["GPU_PCT=45", "CPU_GOVERNOR=", "CHG_UNCAP=1", "CPUMAX_RANDOM_EVIDENCE=0", "FAS_OBSERVE=1"] {
        assert!(ui.lines().any(|s| s == entry), "{entry}");
    }
    let backup = call(&["conf_export"], raw);
    assert!(backup.contains("CPU_GOVERNOR=\n") && backup.contains("SCREEN_STATE_PATH=\n"));
    for key in ["SCENE_", "CPUMAX_RANDOM_EVIDENCE=", "CHG_UNCAP=", "R4_OPT_"] { assert!(!backup.contains(key)); }
}

#[test]
fn unsafe_switches_cannot_look_authorized() {
    let raw = "STRATEGY=cap\nFAS_ENABLED=1\nFAS_OBSERVE=0\nFAS_OBSERVE=0\nR4_OPT_FAS_OBSERVE=1\n\
               THREAD_ALLOC=1\nR4_OPT_THREAD_ALLOC=1\nR4_OPT_THREAD_ALLOC=1\nCPUMAX_RANDOM_EVIDENCE=0\0junk\n\
               SCENE_VIDEO_GPU=36\nR4_OPT_SCENE_VIDEO_GPU=1\nSCENE_VIDEO_GPU=99\n";
    let ui = call(&["conf_get"], raw);
    for row in ["FAS_ENABLED=0", "FAS_OBSERVE=1", "THREAD_ALLOC=0", "SCENE_VIDEO_GPU=0", "CPUMAX_RANDOM_EVIDENCE="] {
        assert!(ui.lines().any(|s| s==row), "{row}");
    }
    assert!(!call(&["conf_export"], raw).contains("CPUMAX_RANDOM_EVIDENCE="));
    assert_eq!(execute(&["conf_set", "GPU_PCT", "40"], raw.as_bytes()), Err(Error(5,"WRITE".into())));
}

#[test]
fn explicit_consent_never_survives_import_of_the_same_option() {
    let raw = "STRATEGY=cap\n GPU_BOOST_OFF=1\nR4_OPT_GPU_BOOST_OFF=1\nSCENE_VIDEO_GPU=\n";
    for cmd in ["conf_set_many", "conf_import_many"] {
        let out = call(&[cmd, "GPU_BOOST_OFF=1", "SCENE_VIDEO_GPU=36"], raw);
        let body = out.strip_prefix("OK 2\n").unwrap();
        let ui = call(&["conf_get"], body);
        for key in ["GPU_BOOST_OFF", "SCENE_VIDEO_GPU"] {
            assert_eq!(body.matches(&format!("R4_OPT_{key}=")).count(), 1);
            assert!(body.contains(&format!("R4_OPT_{key}={}\n", u8::from(cmd=="conf_set_many"))));
            assert!(!call(&["conf_export"], body).contains("R4_OPT_"));
        }
        assert!(ui.contains(if cmd=="conf_set_many" { "SCENE_VIDEO_GPU=36\n" } else { "SCENE_VIDEO_GPU=0\n" }));
    }
}

#[test]
fn validate_before_emitting_and_keep_unrelated_caps() {
    let raw = "# GPU_PCT=42\nAI_CAP_GPU_PCT=50:43\nGPU_PCT=50\n  GPU_PCT=51\nAI_CAP_CPU_PCT_BIG=75:46\nPERF_STRENGTH=60";
    let out = call(&["conf_set", "GPU_PCT", "36"], raw);
    assert_eq!(out, "OK 1\n# GPU_PCT=42\nAI_CAP_CPU_PCT_BIG=75:46\nGPU_PCT=36\nPERF_STRENGTH=0\n");
    for (item, code) in [("TH_HIGH=9",7), ("R4_OPT_LIMITER=1",1), ("AI_CAP_GPU_PCT=90:60",1), ("SCENE_AUDIO_CORE=4",1),
        ("FAS_MARGIN_MHZ=-51",7), ("FAS_CORRECT=3",7), ("THREAD_IO=01",7), ("SCREEN_STATE_PATH=/sys/a\nLIMITER=1",7)] {
        assert_eq!(execute(&["conf_set_many","GPU_PCT=40",item], raw.as_bytes()).unwrap_err().0,code,"{item}");
    }
    assert!(execute(&["conf_get"], vec![b'#';LIMIT+1].as_slice()).is_err());
    assert!(execute(&["conf_set_many", "STRATEGY=cap", "STRATEGY=smart"], &b""[..]).is_err());
    assert!(execute(&["conf_set_many", "BIG_MIN=1", "BIG_OFFLINE=1"], &b""[..]).is_err());
    assert_eq!(call(&["conf_import_many", "FAS_MODE=1", "KT_UM1=3"], raw), "OK 0\n");
}

#[test]
fn thresholds_are_order_independent_and_bounds_are_strict() {
    for (a,b) in [("TH_HIGH=55","TH_LOW=52"), ("BATT_LOW=15","BATT_CRIT=3"), ("TH_MAX=2","TH_STEP=1"), ("PSI_GAIN=2","PSI_STEP=2")] {
        for pair in [[a,b],[b,a]] {
            assert!(call(&["conf_set_many",pair[0],pair[1]], "TH_LOW=60\nBATT_CRIT=30\n").starts_with("OK 2\n"));
        }
    }
    for (k,v) in [("CPU_PCT_BIG","0"),("FAS_TARGET_PM","-0"),("SCENE_DEEP_GPU","01"),("THREAD_WORK","3"),
        ("CAMERA_HOLD_PKGS","a..b"),("GPU_BOOST_OFF","01"),("KT_UP0","20001"),("CPU_GOVERNOR","scx")] {
        assert!(schema::validate(k,v).is_err(), "{k}={v}");
    }
    assert_eq!(execute(&["conf_set", "TH_LOW", "60"], &b"TH_HIGH=60\n"[..]),Err(Error(1,"TH_ORDER".into())));
}

#[test]
fn sleep_caps_are_local_and_not_an_independent_switch() {
    let raw="STRATEGY=smart\nDEEP_SLEEP_FREQ=1\n";
    for cmd in ["conf_get","conf_sync","conf_export","conf_keys"] {
        assert!(!call(&[cmd],raw).contains("DEEP_SLEEP_FREQ"));
    }
    assert_eq!(call(&["conf_import_many", "DEEP_SLEEP_FREQ=1"], raw), "OK 0\n");
    assert!(execute(&["conf_set","DEEP_SLEEP_FREQ","1"],raw.as_bytes()).is_err());
    assert_eq!(call(&["sleep-edit","enable","1"],"enable=0\nwhite=a.b\n"),"white=a.b\nenable=1\n");
    assert!(execute(&["sleep-edit","caps","gpu:101"], &b"enable=1\n"[..]).is_err());
}

#[test]
fn one_tap_control_preserves_observe_and_import_never_grants_it() {
    let raw="STRATEGY=cap\nFAS_ENABLED=0\nFAS_OBSERVE=0\nTHREAD_ALLOC_GAME=1\n";
    let enable=|s:&str|call(&["conf_set_many","FAS_ENABLED=1"],s);
    let body=enable(raw);
    assert!(body.contains("FAS_OBSERVE=0\nR4_OPT_FAS_OBSERVE=1\n"));
    assert!(body.contains("THREAD_ALLOC_GAME=1\n"));
    for extra in ["FAS_ENABLED=0", "FAS_ENABLED=1", "R4_OPT_FAS_OBSERVE=0", "STRATEGY=cap"] {
        assert!(!enable(&format!("{raw}{extra}\n")).contains("R4_OPT_FAS_OBSERVE=1"));
    }
    assert!(!enable(&raw.replace("=0\nFAS_OBSERVE", "=bad\nFAS_OBSERVE")).contains("R4_OPT_FAS_OBSERVE=1"));
    assert!(call(&["conf_sync"],raw).contains("\nFAS_OBSERVE=0\n"));
    let chosen=call(&["conf_set","FAS_OBSERVE","1"],raw);
    assert!(enable(&chosen).contains("\nFAS_OBSERVE=1\n"));
    let imported=call(&["conf_import_many","FAS_ENABLED=1"],&body);
    assert!(imported.contains("\nFAS_OBSERVE=1\nR4_OPT_FAS_OBSERVE=0\n"));
    assert!(!enable("STRATEGY=cap\nFAS_ENABLED=0\nFAS_OBSERVE=0\nFAS_OBSERVE=1\n").contains("R4_OPT_FAS_OBSERVE=1"));
}

#[test]
fn imported_strategy_cannot_awaken_an_old_grant() {
    for fields in ["FAS_ENABLED=1\nFAS_OBSERVE=0\nR4_OPT_FAS_OBSERVE=1\n",
                   "THREAD_ALLOC=1\nR4_OPT_THREAD_ALLOC=1\n", "THREAD_ALLOC_GAME=1\nR4_OPT_THREAD_ALLOC_GAME=1\n"] {
        let old=format!("STRATEGY=smart\n{fields}");
        assert_eq!(execute(&["conf_import_many","STRATEGY=cap","GPU_PCT=42"],old.as_bytes()),Err(Error(1,"BAD_KV".into())));
        assert!(execute(&["conf_set","STRATEGY","cap"],old.as_bytes()).is_ok());
        assert!(execute(&["conf_import_many","STRATEGY=cap","FAS_ENABLED=0","THREAD_ALLOC=0","THREAD_ALLOC_GAME=0"],old.as_bytes()).is_ok());
    }
}

#[test]
fn frequency_headroom_is_not_a_frame_rate() {
    let old="STRATEGY=cap\nFAS_MARGIN_60_X10=30\nFAS_LOW_FPS=72\nFAS_CORRECT=1\n";
    let ui=call(&["conf_sync"],old);
    assert!(ui.contains("FAS_MARGIN_MHZ=0\n"));
    for key in ["FAS_MARGIN_60_X10","FAS_LOW_FPS"] {
        assert!(!ui.contains(key) && !call(&["conf_export"],old).contains(key));
        assert!(execute(&["conf_set",key,"10"],old.as_bytes()).is_err());
    }
    assert_eq!(call(&["conf_import_many","FAS_MARGIN_60_X10=10","FAS_LOW_FPS=90"],old),"OK 0\n");
    for (k,lo,hi) in [("FAS_MARGIN_MHZ",-50,100),("FAS_CORRECT",0,2),("FAS_TARGET_PM",-50,10)] {
        for n in lo-1..=hi+1 { assert_eq!(schema::validate(k,&n.to_string()).is_ok(),(lo..=hi).contains(&n)); }
        let item=format!("{k}=0");
        assert!(execute(&["conf_set_many",&item,&item],old.as_bytes()).is_err());
    }
}

#[test]
fn independent_cpuset_is_local_and_preserves_the_selected_preset() {
    let old="STRATEGY=cap\nKERNEL_TUNE=2\nR4_OPT_KERNEL_TUNE=1\nKT_CPUSET=1\nR4_OPT_KT_CPUSET=1\n";
    assert!(call(&["conf_get"],old).contains("KT_CPUSET=0\n"));
    let saved=call(&["conf_set_many","KT_CPUSET=1"],old);
    let next=saved.strip_prefix("OK 1\n").unwrap();
    assert!(next.contains("KERNEL_TUNE=2\n") && next.contains("R4_OPT_KT_PRESETS=1\n"));
    assert!(call(&["conf_get"],next).contains("KT_CPUSET=1\n"));
    assert!(!call(&["conf_export"],next).contains("R4_OPT_"));
    assert!(!call(&["conf_import_many","KT_CPUSET=1"],next).contains("R4_OPT_KT_PRESETS="));
    let custom=old.replace("TUNE=2","TUNE=3");
    let switched=call(&["conf_set_many","KERNEL_TUNE=1"],&custom);
    assert!(switched.contains("R4_OPT_KT_PRESETS=1\n"));
    assert!(execute(&["conf_set_many","R4_OPT_KT_PRESETS=1"],old.as_bytes()).is_err());
}

#[test]
fn boost_floors_need_new_local_consent_and_never_survive_import(){
    let raw="STRATEGY=smart\nGPU_BOOST_OFF=1\nR4_OPT_GPU_BOOST_OFF=1\n";
    let enabled=|s:&str|crate::config::Config::parse(crate::config::Fields::parse(s)).enabled("GPU_BOOST_OFF");
    assert!(!enabled(raw));assert!(call(&["conf_get"],raw).contains("GPU_BOOST_OFF=0\n"));
    let s=call(&["conf_set_many","GPU_BOOST_OFF=1"],raw);
    let cfg=s.strip_prefix("OK 1\n").unwrap();assert!(enabled(cfg));
    assert!(call(&["conf_get"],cfg).contains("GPU_BOOST_OFF=1\n"));
    assert!(!call(&["conf_export"],cfg).contains("R4_OPT_"));
    for cmd in ["conf_set_many","conf_import_many"] {
        let s=call(&[cmd,if cmd=="conf_set_many"{"GPU_BOOST_OFF=0"}else{"GPU_BOOST_OFF=1"}],cfg);
        assert!(!enabled(&s));assert!(!s.contains("R4_OPT_GPU_FLOORS=1"));
    }
}

#[test]
fn retired_floor_knobs_are_not_write_permissions(){
    let raw="STRATEGY=cap\nCPU_MIN_LOCK=1\nCPU_MIN_PCT_LITTLE=35\nMIN_WINDOW_STEPS=3\n";
    let view=call(&["conf_get"],raw);
    for name in ["CPU_MIN_LOCK","CPU_MIN_PCT_LITTLE","MIN_WINDOW_STEPS","CPU_FLOOR_M"] {
        assert!(view.lines().any(|v|v==format!("{name}=0")));
        assert!(execute(&["conf_set",name,"1"],raw.as_bytes()).is_err());
        assert!(!call(&["conf_export"],raw).contains(name));
    }
    let out=call(&["conf_import_many","CPU_MIN_LOCK=1","CPU_MIN_PCT_LITTLE=60","GPU_PCT=45"],"STRATEGY=cap\n");
    assert!(out.starts_with("OK 1\n") && !out.contains("CPU_MIN") && out.contains("GPU_PCT=45"));
}

#[test]
fn dynamic_caps_need_fresh_local_grant_never_from_old_config_or_import(){
    let old="STRATEGY=cap\nLIMITER=1\nLIMITER_APPS=1\nR4_OPT_LIMITER=1\n";
    let check=|s:&str|crate::config::Config::parse(crate::config::Fields::parse(s)).enabled("LIMITER");
    assert!(!check(old));assert!(call(&["conf_get"],old).contains("\nLIMITER=0\n"));
    let output=call(&["conf_set_many","LIMITER=1","LIMITER_APPS=1"],old);
    let body=output.strip_prefix("OK 2\n").unwrap();
    assert!(check(body));assert!(call(&["conf_get"],body).contains("\nLIMITER=1\n"));
    assert!(!call(&["conf_export"],body).contains("R4_OPT_DYNAMIC"));
    for s in ["LIMITER=1","LIMITER_APPS=1","STRATEGY=cap"] {assert!(!check(&call(&["conf_import_many",s],body)));}
    for s in ["LIMITER=1","LIMITER_APPS=1","R4_OPT_DYNAMIC=1","R4_OPT_LIMITER=1"]{assert!(!check(&format!("{body}{s}\n")));}
    assert!(!check(&call(&["conf_set","LIMITER","0"],body)));
    assert!(execute(&["conf_set","R4_OPT_DYNAMIC","1"],old.as_bytes()).is_err());
}
