// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0
//! The public keys are ordered: exported backups and the Android client rely on it.
use crate::scenes::{AXES, NAMES};

const BASE: &str = "
STRATEGY APP_SWITCH_TIER INTERVAL GAME_GRACE_SEC KERNEL_TUNE LIMITER LIMITER_APPS LIMITER_GAMES
LIMITER_SAMPLE LIMITER_MARGIN LIMITER_SMOOTH LIMITER_PREFER GOV_UP_BIG GOV_DOWN_BIG GOV_UP_MID
GOV_DOWN_MID GOV_UP_LITTLE GOV_DOWN_LITTLE GOV_WALT_FOLLOW FG_ACC CPU_PCT_BIG CPU_PCT_MID2
CPU_PCT_MID CPU_PCT_LITTLE CPU_MIN_PCT_BIG CPU_MIN_PCT_MID2 CPU_MIN_PCT_MID CPU_MIN_PCT_LITTLE
GPU_PCT GPU_MIN_LOCK GPU_BOOST_OFF BG_LIGHT BIG_MIN BIG_OFFLINE CPU_MIN_LOCK CPU_FLOOR_M
MIN_WINDOW_STEPS CAP_BACKEND SCREEN_UNCAP SCREEN_POLICY SOFF_INTERVAL SCREEN_STATE_PATH
IDLE_CURRENT_MA IDLE_HOLD_CYCLE IDLE_INTERVAL WAKE_DELTA_MA BATT_CURRENT_PATH BATT_CURRENT_UNIT
BOOT_FULL_S PSI_ADAPT PSI_GAIN PSI_STEP PSI_HOLD PSI_BACK TH_CAP TH_HIGH TH_LOW TH_STEP TH_MAX
TH_BACK CHG_UNCAP CHG_PCT ADAPT_UP_MAX ADAPT_DOWN_MAX BATT_STEP BATT_LOW BATT_LOW_CUT BATT_CRIT
BATT_CRIT_CUT FSM_CPU_DEEP_BIG FSM_CPU_DEEP_OTHER FSM_MIN_DEEP_BIG FSM_MIN_DEEP_OTHER FSM_GPU_DEEP
FSM_CPU_LIGHT_BIG FSM_CPU_LIGHT_OTHER FSM_MIN_LIGHT_BIG FSM_MIN_LIGHT_OTHER FSM_GPU_LIGHT
FSM_CPU_MOD_BIG FSM_CPU_MOD_OTHER FSM_MIN_MOD_BIG FSM_MIN_MOD_OTHER FSM_GPU_MOD
FSM_CPU_HEAVY_BIG FSM_CPU_HEAVY_OTHER FSM_MIN_HEAVY_BIG FSM_MIN_HEAVY_OTHER FSM_GPU_HEAVY
FSM_CPU_SUSTAIN_BIG FSM_CPU_SUSTAIN_OTHER FSM_MIN_SUSTAIN_BIG FSM_MIN_SUSTAIN_OTHER FSM_GPU_SUSTAIN
FSM_CPU_GAME_BIG FSM_CPU_GAME_OTHER FSM_MIN_GAME_BIG FSM_MIN_GAME_OTHER FSM_GPU_GAME
FSM_CPU_HI_IN FSM_CPU_HI_OUT FSM_CPU_MOD_IN FSM_CPU_MOD_OUT FSM_GPU_GAME_IN FSM_GPU_GAME_OUT
FSM_GPU_HI_IN FSM_GPU_HI_OUT FSM_UP_S FSM_DOWN_S FSM_PAIR_S FSM_WARMUP_S FSM_DWELL_HEAVY_S
FSM_DWELL_GAME_S FSM_DWELL_SUSTAIN_S FSM_THERMAL_HOLD_S FSM_TEMP_IN FSM_TEMP_OUT FSM_PSI_MOD
FSM_PSI_HI FSM_SKIN_HI FSM_SKIN_LO FSM_ADPF_HI FSM_HR_SOFT FSM_HR_HARD FSM_GAME_HINT LOG_VERBOSE
FSM_BOUNDS FSM_ALPHA FSM_CUR_HEAVY FSM_CUR_MOD FSM_LEARN FSM_LEARN_RATE PROBE_CADENCE QUIET_NIGHT
QUIET_NIGHT_S IDLE_UCLAMP APP_PROFILE GAME_DND WIFI_PS CAMERA_HOLD CAMERA_HOLD_PCT CAMERA_HOLD_PKGS
FSM_JOINT GAME_CPUSET_FIX AUTO_BATT BG_TRIM BG_TRIM_INTERVAL BOOT_TRIM CHARGE_SAVER COOL_PERF
DRAIN_HIGH FSM_TICK_S QUIET_NIGHT_END QUIET_NIGHT_START SYS_TUNE THREAD_ALLOC THREAD_ALLOC_GAME
FAS_ENABLED PERF_STRENGTH KT_CPUSET KT_HISPEED KT_UP0 KT_UP1 KT_UP2 KT_UP3 KT_DN0 KT_DN1 KT_DN2
KT_DN3 FSM_BATTERY_BIAS FSM_LEARN_PROGRESS CPUMAX_RANDOM_EVIDENCE";

// min, max, default. Never parse a malformed signed value as a valid prefix.
const TUNING: &[(&str, i32, i32, &str)] = &[
    ("FAS_TARGET_PM", -50, 10, "0"), ("FAS_CORRECT", 0, 2, "1"),
    ("FAS_MARGIN_MHZ", -50, 100, "0"), ("FAS_OBSERVE", 0, 1, "0"),
    ("THREAD_SCAN_SEC", 2, 30, "8"), ("THREAD_DELAY_SEC", 0, 10, "0"),
    ("THREAD_MAINT", 0, 2, "0"), ("THREAD_IO", 0, 2, "0"),
    ("THREAD_RENDER", 0, 2, "0"), ("THREAD_WORK", 0, 2, "0"),
];

pub(super) fn keys(include_governor: bool) -> Vec<String> {
    let mut keys: Vec<_> = BASE.split_ascii_whitespace().map(str::to_owned).collect();
    keys.extend(TUNING.iter().map(|t| t.0.to_owned()));
    if include_governor { keys.push("CPU_GOVERNOR".into()); }
    for scene in NAMES {
        for axis in AXES { keys.push(format!("SCENE_{scene}_{axis}")); }
    }
    keys
}

pub(super) fn cap(k: &str) -> bool { k == "GPU_PCT" || crate::config::KEYS.contains(&k) }

// Keep the old schema slots so backup ordering and CLI key validation remain stable.
// In R1 these are compatibility data, never authority for CPU floor requests.
pub(super) fn legacy_min(k:&str)->bool {
    matches!(k,"CPU_MIN_LOCK"|"MIN_WINDOW_STEPS"|"CPU_FLOOR_M"|"CPU_MIN_PCT_BIG"|
        "CPU_MIN_PCT_MID2"|"CPU_MIN_PCT_MID"|"CPU_MIN_PCT_LITTLE")
}
pub(super) fn opt_in(k: &str) -> bool {
    k.starts_with("SCENE_") || matches!(k, "GPU_BOOST_OFF" | "BIG_OFFLINE" | "BIG_MIN" | "KERNEL_TUNE" |
        "KT_CPUSET" | "LIMITER" | "THREAD_ALLOC" | "THREAD_ALLOC_GAME" | "FAS_OBSERVE")
}

pub(super) fn tuning(k: &str, value: &str) -> Option<(&'static str, bool)> {
    let &(_, min, max, default) = TUNING.iter().find(|t| t.0 == k)?;
    let valid = value.len() <= 3 && value.parse::<i32>().is_ok_and(|n| {
        (min..=max).contains(&n) && value == n.to_string()
    });
    Some((default, valid))
}

pub(super) fn scene_value(k: &str, v: &str) -> bool {
    let max = if k.ends_with("_CORE") { 3 } else { 100 };
    v.len() <= 3 && v.parse::<u8>().is_ok_and(|n| n <= max && v == n.to_string())
}

fn package(s: &str) -> bool {
    crate::config::valid_package(s) && !s.starts_with('.') && !s.ends_with('.') && !s.contains("..")
}

/// Only called after an exact public key match. The common range is 1..=100.
pub(super) fn validate(k: &str, v: &str) -> Result<(), &'static str> {
    if v.contains(['\r','\n','\0']) { return Err("BAD_KV"); }
    if k.starts_with("SCENE_") { return scene_value(k, v).then_some(()).ok_or("RANGE"); }
    if let Some((_, valid)) = tuning(k, v) { return valid.then_some(()).ok_or("RANGE"); }
    let (ok, reason) = match k {
        "CPU_GOVERNOR" => (matches!(v, ""|"walt"|"schedutil"|"powersave"|"conservative"|"performance"|"ondemand"|"userspace"), "BAD_GOVERNOR"),
        "STRATEGY" => (matches!(v, "cap"|"smart"), "BAD_STRATEGY"),
        "SCREEN_POLICY" => (matches!(v, "uncap"|"keep"|"cap"|"cap_off"), "BAD_POLICY"),
        "CAP_BACKEND" => (matches!(v, "auto"|"sysfs"|"ppm"|"msm"), "BAD_MODE"),
        "SCREEN_STATE_PATH"|"BATT_CURRENT_PATH" => (v.is_empty() || (v.starts_with("/sys/") && !v.contains(['#','\\']) && v.trim_end()==v && !v.split('/').any(|x| x=="..")), "BAD_PATH"),
        "CAMERA_HOLD_PKGS" => (v.is_empty() || v.split(',').all(package), "BAD_PKG"),
        "BATT_CURRENT_UNIT" => (matches!(v, "auto"|"ua"|"ma"), "BAD_UNIT"),
        "WIFI_PS" => (matches!(v, "auto"|"on"|"off"), "BAD_WIFIPS"),
        "FSM_LEARN_PROGRESS" if v=="-1" => return Ok(()),
        _ if k.starts_with("KT_") && k!="KT_CPUSET" && v=="-1" => return Ok(()),
        _ => {
            if v.len()>8 || !v.bytes().all(|b| b.is_ascii_digit()) {return Err("NOT_NUM");}
            let n = v.parse::<u32>().map_err(|_| "NOT_NUM")?;
            let range = match k {
                "GPU_MIN_LOCK"|"GPU_BOOST_OFF"|"BG_LIGHT"|"BIG_MIN"|"BIG_OFFLINE"|"CPU_MIN_LOCK"|
                "THREAD_ALLOC_GAME"|"THREAD_ALLOC"|"FAS_ENABLED"|"CPUMAX_RANDOM_EVIDENCE"|"LIMITER"|
                "LIMITER_APPS"|"LIMITER_GAMES"|"SCREEN_UNCAP"|"GOV_WALT_FOLLOW"|"FG_ACC"|"PSI_ADAPT"|
                "TH_CAP"|"CHG_UNCAP"|"FSM_GAME_HINT"|"FSM_BOUNDS"|"FSM_LEARN"|"PROBE_CADENCE"|
                "QUIET_NIGHT"|"APP_PROFILE"|"GAME_DND"|"CAMERA_HOLD"|"FSM_JOINT"|"GAME_CPUSET_FIX"|
                "LOG_VERBOSE"|"BATT_STEP"|"AUTO_BATT"|"BG_TRIM"|"BOOT_TRIM"|"CHARGE_SAVER"|"COOL_PERF"|
                "SYS_TUNE"|"KT_CPUSET" => return matches!(v, "0"|"1").then_some(()).ok_or("RANGE"),
                "INTERVAL" => 2..=60,
                "GAME_GRACE_SEC"|"FSM_UP_S"|"FSM_DOWN_S"|"FSM_PAIR_S" => 2..=300,
                "APP_SWITCH_TIER"|"KERNEL_TUNE" => 0..=3,
                "CPU_FLOOR_M" => 0..=10_000_000,
                "LIMITER_SAMPLE"|"LIMITER_PREFER" => 1..=3,
                "LIMITER_MARGIN" => 100..=600,
                "LIMITER_SMOOTH" => 1..=16,
                "MIN_WINDOW_STEPS" => 0..=8,
                "SOFF_INTERVAL" => 5..=300,
                "IDLE_CURRENT_MA"|"WAKE_DELTA_MA" => 20..=2000,
                "IDLE_HOLD_CYCLE"|"PSI_STEP"|"TH_STEP" => 1..=10,
                "IDLE_INTERVAL" => 10..=300,
                "BOOT_FULL_S" => 0..=600,
                "GOV_UP_BIG"|"GOV_UP_MID"|"GOV_UP_LITTLE" => 100..=50000,
                "GOV_DOWN_BIG"|"GOV_DOWN_MID"|"GOV_DOWN_LITTLE" => 0..=50000,
                "PSI_GAIN"|"BATT_LOW_CUT"|"BATT_CRIT_CUT" => 0..=30,
                "PSI_HOLD"|"PSI_BACK"|"TH_BACK" => 5..=600,
                "TH_HIGH" => 35..=110,
                "TH_LOW" => 30..=105,
                "TH_MAX" => 0..=60,
                "CHG_PCT" => 20..=100,
                "FSM_TEMP_IN" => 45..=80,
                "FSM_TEMP_OUT" => 40..=70,
                "FSM_CPU_HI_IN"|"FSM_CPU_HI_OUT"|"FSM_CPU_MOD_IN"|"FSM_CPU_MOD_OUT"|"FSM_GPU_GAME_IN"|
                "FSM_GPU_GAME_OUT"|"FSM_GPU_HI_IN"|"FSM_GPU_HI_OUT" => 1..=100,
                "KT_HISPEED"|"ADAPT_UP_MAX"|"ADAPT_DOWN_MAX"|"IDLE_UCLAMP"|"FSM_PSI_MOD"|"FSM_PSI_HI"|"FSM_ADPF_HI" => 0..=100,
                "FSM_WARMUP_S"|"FSM_DWELL_HEAVY_S"|"FSM_DWELL_GAME_S"|"FSM_DWELL_SUSTAIN_S"|"FSM_THERMAL_HOLD_S" => 0..=1800,
                "FSM_SKIN_HI"|"FSM_SKIN_LO" => 0..=120,
                "FSM_ALPHA"|"FSM_BATTERY_BIAS"|"FSM_LEARN_PROGRESS"|"FSM_LEARN_RATE" => 0..=1000,
                "FSM_CUR_HEAVY"|"FSM_CUR_MOD" => 0..=3000,
                "CAMERA_HOLD_PCT" => 40..=100,
                "QUIET_NIGHT_S" => 60..=1800,
                "BATT_LOW" => 5..=95,
                "BATT_CRIT" => 1..=95,
                "QUIET_NIGHT_START"|"QUIET_NIGHT_END" => 0..=23,
                "BG_TRIM_INTERVAL" => 30..=600,
                "DRAIN_HIGH" => 5..=40,
                "FSM_TICK_S" => 1..=60,
                "PERF_STRENGTH" if n==0 => return Ok(()),
                "PERF_STRENGTH" => 30..=100,
                _ if k.starts_with("KT_") => 0..=20000,
                _ if k.starts_with("CPU_MIN_PCT_") || k.starts_with("FSM_CPU_") || k.starts_with("FSM_MIN_") || k.starts_with("FSM_GPU_") => 0..=100,
                _ => 1..=100,
            };
            (range.contains(&n), "RANGE")
        }
    };
    ok.then_some(()).ok_or(reason)
}
