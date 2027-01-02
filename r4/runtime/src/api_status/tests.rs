// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0
use super::*;

// Synthetic numbers, not tuning defaults. Receipt index 0 is NOT policy ID 6.
const HW: &str = "alive=1\npaused=0\nhealth_pid=42\nhealth_state=fresh\ncpu_downonly=1\ncpu_6=4608000\ncpucur_6=3993600\ncpu_max_khz_6=3993600\ncpu_cur_khz_6=1497600\n";
const GAME: &str = "snapshot_seq=7\nsnapshot_ms=85000\ntick=7\npid=42\nfg=dev.game\ngame_pkg=dev.game\nstate=game\nreason=game\nscreen=on\nstrat=0\ngame_cap=1\ncap_only=1\ncpu_downonly=1\ncpu_control=downonly\nmin_control=system\nstat_power=handback\nchg=0\nr4_fas=1\ncap_pending=0\nwalt_cap_pending=0\nta_pending=0\nhandoff_pending=0\nfas_pending=0\nfas_api=2\nfas_tune_api=2\nfas_mode=1\nfas_state=trial\nfas_reason=-\nfas_at=99000\nfas_fps=60\nfas_policy=policy6\nfas_target=3993600\nfas_actual=3993600\nfas_base=4608000\nfas_exclusive=1\nfas_effective=1\ncpu_cap0=0,3993600,3993600,3993600,fas,0,4608000\n";
fn reply(hw: &str, frame: &str, now: i64) -> String {
    let h = Rows::parse(hw, true).unwrap();
    let f = Rows::parse(frame, false);
    wire::render(
        &h,
        f.as_ref(),
        Context {
            now_boot_ms: now,
            ..Default::default()
        },
        |c| {
            *c == Claim {
                game: "dev.game",
                policy: 6,
                tier: 0,
                base: 4608000,
                target: 3993600,
            }
        },
    )
    .unwrap()
}
fn active(s: &str) -> bool {
    s.lines().any(|l| l == "fas_effective=1")
}

#[test]
fn boot_clock_inclusive_not_lexicographic_or_monotonic() {
    for t in [99000, 100000, 101000] {
        assert!(active(&reply(HW, GAME, t)));
    }
    for t in [0, 98999, 101001, i64::MAX] {
        let msg = reply(HW, GAME, t);
        assert!(!active(&msg) && msg.contains("fas_reason=timeout\n") && !msg.contains(",fas,"));
    }
    for t in ["0", "+99000", "099000", "99000.0", "9999999999999999", ""] {
        assert!(!active(&reply(HW, &GAME.replace("99000", t), 100000)));
    }
}

#[test]
fn missing_conflicting_or_unverified_evidence_never_confirms() {
    let hw = Rows::parse(HW, true).unwrap();
    let frame = Rows::parse(GAME, false).unwrap();
    assert!(!active(
        &wire::render(
            &hw,
            Some(&frame),
            Context {
                now_boot_ms: 100000,
                ..Default::default()
            },
            |_| false
        )
        .unwrap()
    ));
    for k in [
        "pid",
        "snapshot_ms",
        "snapshot_seq",
        "tick",
        "fg",
        "game_pkg",
        "cap_only",
        "cpu_downonly",
        "r4_fas",
        "fas_api",
        "fas_tune_api",
        "fas_mode",
        "fas_pending",
        "ta_pending",
        "walt_cap_pending",
        "cap_pending",
        "handoff_pending",
        "fas_policy",
        "fas_exclusive",
        "game_cap",
        "fas_fps",
        "cpu_cap0",
        "fas_at",
        "fas_effective",
    ] {
        let row = GAME
            .lines()
            .find(|line| line.starts_with(&format!("{k}=")))
            .unwrap();
        for f in [GAME.replace(&format!("{row}\n"), ""), format!("{row}\n{GAME}")] {
            assert!(!active(&reply(HW, &f, 100000)), "{k}");
        }
    }
    for extra in [
        "fas_effective=1\n",
        "fas_",
        "fake=0\rfas_effective=1\n",
        "x=\0\n",
        " pid=42\n",
        "cpu_max_khz_6=2112000\n",
        "cpucur_6=2112000\n",
        "health_pid=42\n",
    ] {
        assert!(!active(&reply(HW, &format!("{GAME}{extra}"), 100000)), "{extra}");
    }
    for (from, to) in [
        ("policy6", "policy06"),
        ("ta_pending=0", "ta_pending=2"),
        ("chg=0", "chg=1"),
        ("fas_state=trial", "fas_state=baseline"),
        ("fas_fps=60", "fas_fps=0\nfas_last_fps=60"),
        ("fg=dev.game", "fg=dev.other"),
        ("fas,0,", "fas,1,"),
        ("0,3993600,", "1,3993600,"),
        ("stat_power=handback", "stat_power=unknown"),
    ] {
        assert!(!active(&reply(HW, &GAME.replace(from, to), 100000)), "{from}");
    }
    for h in [
        HW.replace("fresh", "stale"),
        HW.replace("paused=0", "paused=1"),
        HW.replace("health_pid=42", "health_pid=44"),
        HW.replace("cpucur_6=3993600", "cpucur_6=2112000"),
        HW.replace("cpu_max_khz_6=3993600\n", ""),
        format!("{HW}cpu_downonly=1\n"),
    ] {
        assert!(!active(&reply(&h, GAME, 100000)));
    }
}

#[test]
fn unrelated_pending_requires_unique_same_game_handoff_in_the_daemon_frame() {
    let frame = GAME.replace("ta_pending=0", "ta_pending=2");
    let proof = "ta_game_clear=dev.game\n";
    let msg = reply(HW, &format!("{frame}{proof}"), 100000);
    assert!(active(&msg) && msg.contains("ta_pending=2\n"));
    assert!(!active(&reply(&format!("{HW}{proof}"), &frame, 100000)));
    for bad in ["", "dev.other", "dev.game:child", "-", "dev.game\nta_game_clear=dev.game"] {
        for text in [GAME, frame.as_str()] {
            assert!(!active(&reply(HW, &format!("{text}ta_game_clear={bad}\n"), 100000)));
        }
    }
    for count in ["", "+2", "02", "-1", "8209"] {
        let bad = frame.replace("ta_pending=2", &format!("ta_pending={count}"));
        assert!(!active(&reply(HW, &format!("{bad}{proof}"), 100000)));
    }
}

#[test]
fn preserve_lists_dual_gpu_projection_and_pending_but_not_injected_capabilities() {
    let hw =
        format!("{HW}policy=a\npolicy=b\ngpu_cap=900000000\nta_bind_api=1\nfas_tune_api=2\nr4_scene=1\n");
    let status="pid=42\n\nstate=unknown\ncpu_downonly=1\ncpu_control=pending\ncap_only=1\nsf_options=1\nr4_threads=1\ngpu_cap=0,0,0,0,0\nfas_api=2\nfas_mode=1\nfas_state=pending\nfas_exclusive=1\nfas_effective=0\nfas_pending=1\n";
    let msg = reply(&hw, status, 100000);
    assert!(msg.contains("policy=a\npolicy=b\ngpu_cap=900000000\ndisabled=0\npid=42\n"));
    assert!(msg.contains("cpu_control=pending\ncap_only=1\nsf_options=1\nr4_threads=1\n"));
    assert!(msg.contains("fas_state=pending\nfas_exclusive=1\nfas_effective=0\nfas_pending=1\n"));
    assert_eq!(msg.matches("gpu_cap=").count(), 2);
    assert_eq!(msg.matches("cpu_downonly=").count(), 2);
    for k in ["ta_bind_api=", "fas_tune_api=", "r4_scene="] {
        assert!(!msg.contains(k));
    }
    for k in [
        "r4_threads",
        "ta_profile_api",
        "fas_tune_api",
        "kin_tune_axes",
        "r4_scene",
        "standby_enabled",
    ] {
        let dup = format!("pid=42\n{k}=0\n{k}=1\n");
        assert!(reply(HW, &dup, 100000).contains(keys::UNKNOWN));
    }
}

#[test]
fn exact_wire_limits_and_no_cli_path_escape() {
    let s = format!("pid=42\nx={}\n", "a".repeat(8181));
    assert_eq!(s.len(), 8191);
    assert!(Rows::parse(&s, false).is_some());
    assert!(Rows::parse(&(s + "\n"), false).is_none());
    for k in [
        "cpu_gate_15",
        "drift_cpu_0",
        "rnd_policy_1",
        "cpu_cap10",
        "smart_cpu_weighted",
        "smart_cpu_peak",
    ] {
        assert!(keys::allowed(k));
    }
    for k in [
        "cpu_gate_16",
        "drift_cpu_00",
        "rnd_policy_1x",
        "cpu_cap",
        "r4_fas_fake",
        "cap_pending",
        "fas_fake",
    ] {
        assert!(!keys::allowed(k));
    }
    let p = Paths::at(Path::new("/fixture"));
    for prefix in ["modules", "ap/modules", "ksu/modules"] {
        let dir = p.root.join("data/adb").join(prefix).join("soc_freqcap");
        assert_eq!(module_dir(&p, &dir).unwrap(), dir);
    }
    for dir in [
        "/data/adb/modules/soc_freqcap",
        "/fixture/data/adb/modules_update/soc_freqcap",
        "..",
        "/tmp",
    ] {
        assert!(module_dir(&p, Path::new(dir)).is_err());
    }
    assert_eq!(crate::dispatch(&p, &["api-status".into()]), Some(2));
}

#[test]
fn efficiency_rows_are_bounded_and_never_create_an_owner() {
    let rows="eff_watch=1,12\neff_daily=20000,15000,30000,8000,10000,1000,0,0,0,3\neff_energy=on,15000,30000,0,0,0\neff_charge_mj=12000,0\neff_events=3,4\neff_routes=1,2,3,4,5,3,2\neff_shadow=protected,0,0,0,0,0,0\neff_observer=4,2,1,1,30,12,6,2,3\neff_query_0=11,2,100\neff_axis_6=equal,3993600,3993600,10000,0,10000,0\neff_axis_16=yield,0,0,0,0,0,0\n";
    let frame=format!("pid=42\n{rows}eff_query_4=bad\neff_axis_17=bad\neff_axis_06=bad\neff_fake=bad\nstudy_0=bad\naudit_current=bad\naudit_reason=bad\npace_ready=bad\n");
    let ok=reply(HW,&frame,100000);
    assert!(ok.contains(rows) && !ok.contains("bad"),"{ok}");
    assert!(!reply(&HW.replace("alive=1","alive=0"),&frame,100000).contains("eff_"));
    assert!(!reply(HW,&frame.replace("pid=42","pid=69"),100000).contains("eff_"));
}
