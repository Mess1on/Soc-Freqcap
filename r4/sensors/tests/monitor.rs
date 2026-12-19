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
            assert_eq!((s.fsm, s.smart_gpu, s.smart_cpu[0]), (3, 21, 33));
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
fn topology_and_percentage_curves() {
    let root = mirror();
    let cfg = "STRATEGY=smart\nFSM_BOUNDS=0\nCPU_PCT_BIG=46\nCPU_PCT_LITTLE=51";
    let s = Monitor::default().step(&root, cfg, 1000, false, true, false);
    assert_eq!((s.fsm, s.smart_cpu[0], s.smart_cpu[3]), (0, 18, 28));
}
