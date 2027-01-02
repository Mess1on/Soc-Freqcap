// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0
//! App wire keys. Do not expand this to an open-ended prefix grant.

pub(super) const UNKNOWN: &str = "state=unknown\n\
    screen=on\n\
    soff=30\n\
    soff_keep=0\n\
    game_pkg=-\n\
    reason=-\n\
    fg=-\n\
    app_mode=\n\
    app_big=0\n\
    app_little=0\n\
    app_gpu=\n\
    pid=\n\
    dlt=-1\n\
    batt=-1\n\
    bcut=0\n\
    stall=-1\n\
    psib=-1\n\
    avg10=-1\n\
    temp=-1\n\
    skin=-1\n\
    adpf=-1\n\
    chg=-1\n\
    psi=-1\n\
    th=-1\n\
    psifrz=0\n\
    cminw=0\n\
    cminf=0\n\
    cminpaused=0\n\
    smart=-1\n\
    fsm=-1\n\
    prime=-1\n";

pub(super) fn numbered(key: &str, prefix: &str) -> bool {
    key.strip_prefix(prefix).is_some_and(|s| !s.is_empty() && s.bytes().all(|c| c.is_ascii_digit()))
}

pub(super) fn allowed(key: &str) -> bool {
    matches!(key,
        "abkt" | "acnf" | "adpf" | "alpha" | "app_big" | "app_gpu" | "app_little" | "app_mode"
        | "avg10" | "batt" | "battery_bias" | "bcut" | "cap_cpu_writes" | "cap_event_checks"
        | "cap_event_count" | "cap_event_errno" | "cap_event_lost" | "cap_event_wakes" | "cap_events"
        | "cap_gpu_writes" | "cap_only" | "capbe" | "cat" | "catcpu" | "catgpu" | "chg" | "cminf"
        | "cming" | "cminpaused" | "cminw" | "control_action" | "cpu_control" | "cpu_downonly"
        | "cur" | "dlt" | "drift_gpu" | "energy_mj" | "energy_seconds" | "fas_actual" | "fas_api"
        | "fas_at" | "fas_avg" | "fas_base" | "fas_effective" | "fas_exclusive" | "fas_fps"
        | "fas_frames" | "fas_last_applied" | "fas_last_avg" | "fas_last_fps" | "fas_last_frames"
        | "fas_last_low" | "fas_last_pkg" | "fas_last_reason" | "fas_low" | "fas_mode" | "fas_pending"
        | "fas_policy" | "fas_reason" | "fas_state" | "fas_target" | "fas_tune_api" | "fg"
        | "fgprobe" | "fgsrc" | "fgtype" | "fsm" | "fsm_bounds" | "fsm_learn" | "fsmrs" | "fsmw"
        | "game_cap" | "game_pkg" | "gbo" | "gbo_detail" | "gbo_src" | "gminw" | "gpu_cap"
        | "gpu_convergence" | "gpu_device" | "gpu_plan" | "gpu_result" | "gpu_submitted"
        | "gsrc" | "handoff_external_overridden" | "handoff_matched" | "handoff_pending"
        | "handoff_released" | "handoff_stale_boot" | "handoff_submitted" | "handoff_unresolved"
        | "health_age_s" | "health_pid" | "health_state" | "history_dropped" | "hr" | "hrh"
        | "hrs" | "hrv" | "kin_fresh" | "kin_loaded" | "kin_overlay" | "kin_profile" | "kin_protocol"
        | "kin_tune_axes" | "kt_active" | "kt_cpuset_presets" | "kt_cpuset_active" | "kt_cpuset_state" | "kt_writes"
        | "learn_gen" | "learn_note" | "learn_observations" | "learn_origin" | "learn_progress"
        | "learn_rate" | "learn_sessions" | "learning_weight" | "lim" | "liml0" | "liml1"
        | "liml2" | "limt0" | "limt1" | "limt2" | "lmsrc" | "lmwant" | "lmwhy" | "lrn" | "min_control"
        | "ntier" | "pid" | "prime" | "psi" | "psib" | "psifrz" | "psiv" | "pw" | "r4_boost" | "r4_boost_scene"
        | "r4_cpuset" | "r4_fas" | "r4_kernel" | "r4_dynamic" | "r4_limiter" | "r4_min" | "r4_min_state"
        | "r4_offline" | "r4_offline_state" | "r4_scene" | "r4_threads" | "reason" | "relief"
        | "rnd_ev" | "rnd_why" | "scene_category" | "scene_core" | "scene_stage" | "screen"
        | "sf_options" | "skin" | "smart" | "smart_cpu" | "smart_cpu_peak" | "smart_cpu_weighted"
        | "smart_gpu" | "smart_temp" | "smart_tuning_protocol" | "snapshot_ms" | "snapshot_seq"
        | "soff" | "soff_game" | "soff_keep" | "src" | "stall" | "standby_active" | "standby_enabled"
        | "stat_cpu_ms" | "stat_gpu_yields" | "stat_idle_ms" | "stat_idle_uah" | "stat_meter"
        | "stat_off_ms" | "stat_off_uah" | "stat_on_ms" | "stat_power" | "stat_releases"
        | "stat_sleep_caps" | "stat_trials" | "state" | "still" | "strat" | "sup" | "supbusy"
        | "supfall" | "suprel" | "supstuck0" | "supstuck1" | "supstuck2" | "supstuck3" | "supup"
        | "ta_active" | "ta_bind_api" | "ta_candidates" | "ta_custom" | "ta_enabled" | "ta_io"
        | "ta_game_clear"
        | "ta_maint" | "ta_pending" | "ta_profile_api" | "ta_render" | "ta_rules_api" | "ta_rules_count"
        | "ta_scene" | "ta_state" | "ta_tune_api" | "ta_why" | "ta_work" | "telemetry_ms"
        | "temp" | "th" | "tick" | "walt_cap_active" | "walt_cap_pending"
    ) || ["cpu_plan_", "cpu_device_", "cpu_submitted_", "cpu_convergence_", "cpu_goal_", "cpu_result_", "cpu_cap"]
        .iter().any(|p| numbered(key, p))
        || matches!(key, "eff_pair"|"eff_restore"|"eff_pace"|"eff_eco"|"eff_watch"|"eff_daily"|"eff_routes"|"eff_observer"|"eff_shadow"|"eff_energy"|"eff_charge_mj"|"eff_cost"|"eff_events"|"eff_axis_16"|"eff_query_0"|"eff_query_1"|"eff_query_2"|"eff_query_3")
        || ["eff_axis_", "cpu_gate_", "drift_cpu_", "rnd_policy_"].iter().any(|p| {
            key.strip_prefix(p).is_some_and(|n| matches!(n.as_bytes(), [b'0'..=b'9'] | [b'1', b'0'..=b'5']))
        })
}
