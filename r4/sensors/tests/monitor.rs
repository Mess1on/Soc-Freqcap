// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0
//! Checked-in, read-only mirrors; the tests never create hardware nodes.
use sf_sensors::{Monitor, Sample};
use std::path::{Path, PathBuf};

fn mirror() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/root").canonicalize().unwrap()
}

#[test]
fn fixed_sampling_and_handoff() {
    let root = mirror();
    let cfg = "TH_CAP=1\nTH_HIGH=40\nCHG_UNCAP=1\nBATT_STEP=1\nBATT_CURRENT_PATH=/other\n";
    let mut m = Monitor::default();
    let first = m.step(&root, cfg, 1000, false, true, false);
    assert_eq!((first.temperature_milli, first.skin_c, first.thermal_steps), (63000, 37, 0));
    assert_eq!((first.capacity, first.battery_cut, first.delta), (9, 15, -15));
    assert_eq!((first.eff_pct(60, true), first.eff_pct(8, false)), (60, 1));
    assert_eq!((first.current_ma, first.power_mw, first.charging), (500, 2000, false));
    assert_eq!((first.stall, first.avg10x100, first.psi_pct), (-1, 5158, 52));
    let second = m.step(&root, cfg, 6000, false, true, false);
    assert_eq!((second.stall, second.energy_mj, second.covered_ms), (0, 10000, 5000));
    let handback = m.step(&root, cfg, 11000, false, false, true);
    assert_eq!((handback.delta, handback.battery_cut, handback.psi_steps), (0, 0, 0));
    let returned = m.step(&root, cfg, 16000, false, true, true);
    assert_eq!((returned.stall, returned.energy_mj), (-1, 10000));
    assert_eq!(m.step(&root.join("missing"), cfg, 17000, false, true, false), Sample::default());
}

#[test]
fn smart_keeps_hard_percentages_and_rearms_on_wake() {
    let root = mirror();
    let cfg = "STRATEGY=smart\nCPU_PCT_BIG=33\nGPU_PCT=21\nFSM_CPU_HEAVY_BIG=98\nFSM_GPU_HEAVY=100";
    let mut m = Monitor::default();
    for at in [1000, 3000, 5000] {
        let s = m.step(&root, cfg, at, false, true, false);
        assert_eq!((s.smart_temp, s.gpu_busy, s.psi_steps), (50, 90, 0));
        assert!(s.smart_gpu <= 21 && s.smart_cpu[0] <= 33);
        if at == 5000 {
            // No CPU counters in this mirror. High PSI plus GPU-only work on
            // a classified non-game is MOD, not evidence of whole-chip HEAVY.
            assert_eq!((s.fsm, s.smart_gpu, s.smart_cpu[0]), (2, 21, 33));
            assert_eq!(s.smart_max_khz[4], 3_302_400 * 33 / 100);
        }
    }
    let sleep = m.step(&root, cfg, 6000, true, true, false);
    assert_eq!((sleep.fsm, sleep.smart_gpu, sleep.delta), (0, 20, 0));
    let wake = m.step(&root, cfg, 8000, false, true, false);
    assert_eq!((wake.fsm, wake.cpu_busy), (2, -1));
    let game = m.step(&root, cfg, 10000, false, false, true);
    assert_eq!((game.smart_cpu, game.smart_gpu, game.relief_mask), ([0; 4], 0, 0));
}

#[test]
fn inferred_game_still_projects_caps() {
    let root = mirror();
    let cfg = "STRATEGY=smart\nAPP_PROFILE=0\nCPU_PCT_BIG=46\nGPU_PCT=70";
    let mut m = Monitor::default();
    let mut s = Sample::default();
    for at in (1000..=15000).step_by(2000) {
        s = m.step(&root, cfg, at, false, true, false);
    }
    assert_eq!((s.gpu_busy, s.fsm, s.wait), (90, 5, 0));
    assert_eq!((s.smart_cpu[0], s.smart_gpu), (46, 70));
    assert!(s.smart_max_khz[4] > 0);
    assert_eq!(s.battery_temp_deci_c, -1);
}

#[test]
fn topology_and_percentage_curves() {
    let root = mirror();
    let cfg = "STRATEGY=smart\nFSM_BOUNDS=0\nCPU_PCT_BIG=46\nCPU_PCT_LITTLE=51";
    let s = Monitor::default().step(&root, cfg, 1000, false, true, false);
    assert_eq!((s.fsm, s.smart_cpu[0], s.smart_cpu[3]), (1, 27, 38));
    let sleep = Monitor::default().step(&root, cfg, 1000, true, true, false);
    assert_eq!((sleep.fsm, sleep.smart_cpu[0], sleep.smart_cpu[3]), (0, 18, 28));
}

#[test]
fn kin_model_tracks_measurements_preferences_and_generation() {
    let root = mirror();
    let mut monitor = Monitor::default();
    let cfg = "STRATEGY=smart\nFSM_LEARN=1\nFSM_BOUNDS=1\nFSM_BATTERY_BIAS=0\nFSM_LEARN_PROGRESS=-1\nFSM_LEARN_RATE=80";
    let first = monitor.step(&root, cfg, 1000, false, true, false);
    let t = first.tuning.unwrap();
    assert_eq!((t.weight, t.progress, t.rate, t.confidence), (250, -1, 80, 0));
    assert!(t.low_battery);
    assert_eq!(monitor.step(&root, cfg, 1350, false, true, false).measured_ms, Some(1000));
    let next = cfg.replace("BIAS=0", "BIAS=450").replace("PROGRESS=-1", "PROGRESS=723").replace("RATE=80", "RATE=0");
    let sample = monitor.step(&root, &next, 1700, false, true, false);
    assert_eq!(sample.measured_ms, Some(1700));
    let saved = sample.tuning.unwrap();
    assert_eq!((saved.bias, saved.progress, saved.weight, saved.generation), (450, 723, 723, t.generation));
    assert_eq!(saved.note, "paused");
    assert_eq!((t.origin, saved.origin, saved.sessions), ("new", "new", 0));
    assert_eq!((sample.avg10x100, sample.psi_pct), (5158, 52));
    let state = format!("{next}\nFSM_CPU_HEAVY_BIG=38");
    let changed = monitor.step(&root, &state, 2050, false, true, false);
    assert_eq!(changed.tuning.unwrap().generation, t.generation + 1);
    assert_eq!(changed.tuning.unwrap().origin, "env_change");
    assert_eq!(monitor.step(&root, &state, 2400, false, false, true).measured_ms, None);
    for bad in ["FSM_LEARN_RATE=90", "FSM_CPU_HEAVY_BIG=bad", "FSM_LEARN =1", "GPU_PCT=101"] {
        assert!(monitor.step(&root, &format!("{state}\n{bad}"), 3000, false, true, false).tuning.is_none());
    }
}

#[test]
fn kin_inheritance_is_the_envelope_not_the_current_override() {
    let domains = [(384_000, 2_035_200), (768_000, 3_302_400)];
    let rows = sf_sensors::kin_curves(domains, 0).unwrap();
    assert_eq!(rows[0], [58, 56, 20]);
    assert_eq!(rows.map(|v| v[2]), [20, 30, 50, 50, 50]);
    let save = sf_sensors::kin_curves(domains, 1000).unwrap();
    assert!(save.iter().zip(rows).all(|(a, b)| a[0] < b[0] && a[1] < b[1]));
    assert!(sf_sensors::kin_curves([domains[1], domains[0]], 500).is_none());
    assert!(sf_sensors::kin_curves(domains, 1001).is_none());
}

#[test]
fn meter_stays_independent_and_marks_boundaries() {
    let root = mirror();
    let mut m = Monitor::default();
    assert_eq!(m.meter_summary(), sf_sensors::MeterSummary::default());
    let auto = "BATT_CURRENT_UNIT=auto\n";
    let _ = m.step(&root, auto, 1000, false, true, false);
    assert_eq!(m.meter_summary().state, "uncalibrated");
    let _ = m.step(&root, auto, 6000, false, true, false);
    let sum = m.meter_summary();
    assert_eq!((sum.state, sum.on_ms, sum.on_mj, sum.gaps), ("uncalibrated", 0, 0, 0));
    let ua = "BATT_CURRENT_UNIT=ua\n";
    let _ = m.step(&root, ua, 11000, false, true, false);
    let sum = m.meter_summary();
    assert_eq!((sum.state, sum.gaps), ("gap", 1));
    let _ = m.step(&root, ua, 16000, false, true, false);
    let sum = m.meter_summary();
    assert_eq!((sum.state, sum.on_ms, sum.on_mj, sum.gaps), ("on", 5000, 10000, 1));
    let _ = m.step(&root, ua, 21000, true, true, false);
    let sum = m.meter_summary();
    assert_eq!((sum.state, sum.on_ms, sum.off_ms, sum.gaps), ("off", 5000, 0, 2));
    let _ = m.step(&root, ua, 26000, true, true, false);
    let sum = m.meter_summary();
    assert_eq!((sum.state, sum.off_ms, sum.off_mj, sum.gaps), ("off", 5000, 10000, 2));
    let _ = m.step(&root, ua, 31000, false, false, false);
    let sum = m.meter_summary();
    assert_eq!((sum.state, sum.on_ms, sum.off_ms, sum.gaps), ("unknown", 5000, 5000, 3));
    let _ = m.step(&root, ua, 36000, false, false, false);
    let sum = m.meter_summary();
    assert_eq!((sum.state, sum.on_ms, sum.off_ms, sum.gaps), ("unknown", 5000, 5000, 3));
    let _ = m.step(&root, "BAD=\0", 41000, false, true, false);
    let sum = m.meter_summary();
    assert_eq!((sum.state, sum.on_ms, sum.off_ms, sum.gaps), ("gap", 5000, 5000, 4));
    let _ = m.step(&root, ua, 46000, false, true, false);
    let sum = m.meter_summary();
    assert_eq!((sum.state, sum.on_ms, sum.off_ms, sum.gaps), ("warmup", 5000, 5000, 4));
    let _ = m.step(&root, ua, 51000, false, true, false);
    let sum = m.meter_summary();
    assert_eq!((sum.state, sum.on_ms, sum.on_mj, sum.gaps), ("on", 10000, 20000, 4));
}

#[test]
fn strict_meter_uses_the_slow_cadence_and_invalidates_without_affecting_policy() {
    let root=mirror();
    let cfg="BATT_CURRENT_UNIT=ua\n";
    let mut m=Monitor::default();
    for t in [1000,1100,1600,2500,5999] {m.step(&root,cfg,t,false,true,false);}
    let start=m.meter_summary();
    assert_eq!((start.on_ms,start.on_mj),(0,0));
    for t in [6000,11000] {m.step(&root,cfg,t,false,true,false);}
    let s=m.meter_summary();
    assert_eq!((s.on_ms,s.on_mj),(10000,20000));
    m.discard_meter_interval(start);
    let gap=m.meter_summary();
    assert_eq!((gap.on_ms,gap.on_mj,gap.state),(0,0,"gap"));
    let after=m.step(&root,cfg,16000,false,true,false);
    assert_eq!(after.power_mw,2000);
    assert_eq!(m.meter_summary().on_mj,0);
}
