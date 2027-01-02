// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0
use sf_device::{Engine, GpuAxis, Status};
use std::fs;
use std::io;
use std::os::unix::fs::{symlink, DirBuilderExt, MetadataExt, PermissionsExt};
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

const MAX0: &str = "sys/devices/system/cpu/cpufreq/policy0/scaling_max_freq";
const MAX6: &str = "sys/devices/system/cpu/cpufreq/policy6/scaling_max_freq";
const MIN6: &str = "sys/devices/system/cpu/cpufreq/policy6/scaling_min_freq";
const JOURNAL: &str = "dev/soc_freqcap/caps.saved";
const KGSL: &str = "sys/class/kgsl/kgsl-3d0";
const MSM: &str = "sys/module/msm_performance/parameters/cpu_max_freq";

struct Fixture(PathBuf);

impl Fixture {
    fn new() -> io::Result<Self> {
        static SEQ: AtomicUsize = AtomicUsize::new(0);
        let n = SEQ.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!("sf-device-{}-{n}", std::process::id()));
        fs::DirBuilder::new().mode(0o700).create(&path)?;
        let fixture = Self(path.canonicalize()?);
        fixture.put("proc/sys/kernel/random/boot_id", "11111111-2222-3333-4444-555555555555\n")?;
        Ok(fixture)
    }

    fn put(&self, path: &str, text: &str) -> io::Result<()> {
        let dest = self.0.join(path);
        fs::DirBuilder::new().mode(0o700).recursive(true).create(dest.parent().unwrap())?;
        fs::write(dest, text)
    }

    fn read(&self, path: &str) -> io::Result<String> {
        fs::read_to_string(self.0.join(path))
    }

    fn engine(&self) -> io::Result<Engine> {
        Engine::new(&self.0)
    }

    fn cpu() -> io::Result<Self> {
        let f = Self::new()?;
        for (id, members, low, high, min, max, table) in [
            (0, "0-5", 384000, 3628800, 787200, 3628800, "384000 787200 1900800 1996800 2112000 2227200 3628800"),
            (6, "6 7", 768000, 4608000, 883200, 4396800, "768000 883200 2112000 2438400 3398400 4396800"),
        ] {
            let dir = format!("sys/devices/system/cpu/cpufreq/policy{id}");
            f.put(&format!("{dir}/related_cpus"), members)?;
            f.put(&format!("{dir}/scaling_available_frequencies"), table)?;
            for (name, value) in [("cpuinfo_min_freq", low), ("cpuinfo_max_freq", high),
                ("scaling_min_freq", min), ("scaling_max_freq", max)] {
                f.put(&format!("{dir}/{name}"), &format!("{value}\n"))?;
            }
        }
        for cpu in [6, 7] {
            f.put(&format!("sys/devices/system/cpu/cpu{cpu}/topology/cluster_id"), "1\n")?;
        }
        f.put("sys/devices/system/cpu/cpufreq/boost", "0\n")?;
        f.put("sys/devices/system/cpu/cpufreq/policy6/boost", "0\n")?;
        f.put("sys/devices/system/cpu/cpufreq/policy6/scaling_boost_frequencies", "4512000 4608000\n")?;
        f.put("proc/oplus_freqreq_monitor/fqm_enable", "enabled=0\n")?;
        f.put(MSM, "6:2147483647 7:2147483647\n")?;
        Ok(f)
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[test]
fn six_plus_two_regular_peak_not_boost_handback() -> io::Result<()> {
    let f = Fixture::cpu()?;
    let mut e = f.engine()?;
    let policies = e.topology()?;
    assert_eq!(policies.len(), 2);
    assert_eq!((policies[0].id, policies[0].tier, policies[0].members), (0, 3, 63));
    let big = &policies[1];
    assert_eq!((big.id, big.tier, big.members, big.hw_max), (6, 0, 192, 4608000));
    f.put(&MAX6.replace("max_freq", "cur_freq"), "1017600")?;
    assert_eq!(e.cpu(6)?.cur_khz, Some(1017600));
    f.put(&MAX6.replace("scaling_max", "cpuinfo_cur"), "1497600")?;
    assert_eq!(e.cpu(6)?.cur_khz, Some(1497600));
    let little = e.apply_cpu(0, policies[0].hw_max * 55 / 100)?;
    assert_eq!((little.status, little.actual), (Status::Applied, Some(1900800)));
    assert_eq!(e.apply_cpu(0, 1996800)?.status, Status::Lower);
    let target = big.hw_max * 46 / 100;
    assert_eq!(e.apply_cpu(6, target)?.status, Status::Pending);
    std::thread::sleep(Duration::from_millis(215));
    let cap = e.apply_cpu(6, target)?;
    assert_eq!((cap.status, cap.actual), (Status::Applied, Some(2112000)));
    assert_eq!(e.apply_cpu(6, 2438400)?.status, Status::Lower);
    assert_eq!(f.read(MIN6)?, "883200\n");
    assert!(f.read(JOURNAL)?.contains("4396800 2112000 2112000 1 0 "));
    assert!(e.handoff()?.is_empty());
    assert_eq!(f.read(MAX6)?, "4396800\n");
    assert_eq!(f.read(MAX0)?, "3628800\n");
    assert!(!f.0.join(JOURNAL).exists());
    Ok(())
}

#[test]
fn temporary_exit_keeps_baseline_and_original_owner() -> io::Result<()> {
    let f = Fixture::cpu()?;
    let mut e = f.engine()?;
    assert_eq!(e.apply_cpu(6, 2438400)?.status, Status::Pending);
    std::thread::sleep(Duration::from_millis(215));
    assert_eq!(e.apply_cpu(6, 2438400)?.status, Status::Applied);
    assert_eq!(e.apply_cpu(6, 2112000)?.status, Status::Applied);
    e.set_screen_off(true);
    f.put(MAX6, "1632000\n")?;
    assert!(!e.withdraw_cpu(6, 2112000, 2438400)?);
    assert_eq!(f.read(MAX6)?, "1632000\n");
    f.put(MAX6, "2112000\n")?;
    assert!(e.withdraw_cpu(6, 2112000, 2438400)?);
    assert_eq!(f.read(MAX6)?, "2438400\n");
    assert!(e.withdraw_cpu(6, 2112000, 2438400)?);
    assert!(e.owns_cpu_request(6));
    assert!(f.read(JOURNAL)?.contains("4396800 2438400 2438400 1 0 "));
    drop(e);
    assert!(f.engine()?.recover()?.is_empty());
    assert_eq!(f.read(MAX6)?, "4396800\n");
    Ok(())
}

#[test]
fn lower_matched_floor_and_msm_never_claimed() -> io::Result<()> {
    let f = Fixture::cpu()?;
    let mut e = f.engine()?;
    for (v, how) in [("1977600", Status::Lower), ("2112000", Status::Matched)] {
        f.put(MAX6, v)?;
        assert_eq!(e.apply_cpu(6, 2112000)?.status, how);
        assert!(e.handoff()?.is_empty());
        assert_eq!(f.read(MAX6)?, v);
    }
    f.put(MAX6, "4396800")?;
    f.put(MIN6, "2112000")?;
    assert_eq!(e.apply_cpu(6, 2112000)?.status, Status::Floor);
    f.put(MIN6, "883200")?;
    f.put(MSM, "6:2147483647 7:4396801")?;
    assert_eq!(e.apply_cpu(6, 2112000)?.status, Status::Pending);
    std::thread::sleep(Duration::from_millis(215));
    assert_eq!(e.apply_cpu(6, 2112000)?.status, Status::Pending);
    assert_eq!(f.read(MAX6)?, "4396800");
    assert!(e.pending().is_empty());
    Ok(())
}

#[test]
fn external_lower_override_retires_without_raising() -> io::Result<()> {
    let f = Fixture::cpu()?;
    let mut e = f.engine()?;
    assert!(e.apply_cpu(0, 2227200)?.submitted);
    assert!(e.apply_cpu(0, 1900800)?.submitted);
    f.put(MAX0, "1700000")?;
    // Same node, lower than our requested cap: external thermal/vendor owns it.
    assert!(e.handoff()?.is_empty());
    assert_eq!(e.handoff_report().external_overridden, 1);
    assert_eq!((e.handoff_report().submitted, e.handoff_report().matched), (0, 0));
    assert!(!e.owns_cpu_request(0));
    assert_eq!(f.read(MAX0)?, "1700000");
    assert!(!f.0.join(JOURNAL).exists());
    drop(e);
    let mut e = f.engine()?;
    assert!(e.recover()?.is_empty());
    assert_eq!(f.read(MAX0)?, "1700000");
    Ok(())
}

#[test]
fn gone_or_unreadable_is_not_replacement() -> io::Result<()> {
    let f = Fixture::cpu()?;
    let mut e = f.engine()?;
    assert!(e.apply_cpu(0, 1900800)?.submitted);
    f.put(MAX0, "not a readback")?;
    assert_eq!(e.handoff()?.records, 1);
    let old = f.0.join("offline");
    fs::rename(f.0.join(MAX0), &old)?;
    assert_eq!(e.handoff()?.records, 1);
    f.put(MAX0, "1900800")?;
    assert!(e.handoff()?.is_empty());
    assert_eq!(f.read(MAX0)?, "1900800");
    Ok(())
}

#[test]
fn prepare_is_not_submission_or_a_license_to_raise() -> io::Result<()> {
    let f = Fixture::cpu()?;
    let m = fs::metadata(f.0.join(MAX0))?;
    let ids = format!("{} {}", m.dev(), m.ino());
    f.put(MAX0, "1900800")?;
    f.put(JOURNAL, &format!("/{MAX0} 3628800 3628800 1900800 1 999 {ids} P\n"))?;
    assert!(f.engine()?.recover()?.is_empty());
    assert_eq!(f.read(MAX0)?, "1900800");
    f.put(JOURNAL, &format!("/{MAX0} 3628800 1900800 1000000 1 999 {ids} P\n"))?;
    assert!(f.engine()?.recover()?.is_empty());
    assert_eq!(f.read(MAX0)?, "3628800\n");
    // A successfully submitted CPU write never expires by clock alone.
    f.put(JOURNAL, &format!("/{MAX0} 3628800 3628800 1900800 1 1 {ids}\n"))?;
    let mut e = f.engine()?;
    assert_eq!(e.recover()?.settling, 1);
    f.put(MAX0, "1900800")?;
    assert!(e.handoff()?.is_empty());
    assert_eq!(f.read(MAX0)?, "3628800\n");
    Ok(())
}

#[test]
fn legacy_without_identity_and_corruption_fail_closed() -> io::Result<()> {
    let f = Fixture::cpu()?;
    f.put(MAX0, "1900800")?;
    let legacy = format!("/{MAX0} 3628800 1900800 1900800 1\n");
    f.put(JOURNAL, &format!("{legacy}/{MIN6} 768000 883200 883200 0 0\n"))?;
    assert_eq!(f.engine()?.recover()?.records, 1);
    assert_eq!(f.read(MIN6)?, "883200\n");
    assert_eq!(f.read(MAX0)?, "1900800");
    for bad in [format!("{legacy}{legacy}"), format!("{legacy}truncated"),
        "/sys/../victim 3 2 2 0 0 1 1\n".to_string()] {
        f.put(JOURNAL, &bad)?;
        assert!(f.engine().is_err());
        assert_eq!(f.read(JOURNAL)?, bad);
    }
    Ok(())
}

#[test]
fn reject_competing_owner_unwritable_stage_and_symlinks() -> io::Result<()> {
    let f = Fixture::cpu()?;
    let mut e = f.engine()?;
    e.recover()?;
    assert!(f.engine()?.apply_cpu(0, 1900800).is_err());
    fs::create_dir(f.0.join("dev/soc_freqcap/caps.saved.tmp"))?;
    assert!(e.apply_cpu(0, 1900800).is_err());
    assert_eq!(f.read(MAX0)?, "3628800\n");
    fs::remove_file(f.0.join(MAX0))?;
    symlink(f.0.join(MIN6), f.0.join(MAX0))?;
    assert!(!e.apply_cpu(0, 1900800)?.submitted);
    assert_eq!(f.read(MIN6)?, "883200\n");
    Ok(())
}

#[test]
fn mali_hz_unlimited_and_live_floor() -> io::Result<()> {
    let f = Fixture::new()?;
    let base = "sys/class/devfreq/13000000.mali";
    f.put(&format!("{base}/available_frequencies"), "400000000, 1000000000 700000000\n")?;
    let max = format!("{base}/max_freq");
    let min = format!("{base}/min_freq");
    f.put(&max, "0")?;
    f.put(&min, "700000000")?;
    let mut e = f.engine()?;
    assert_eq!(e.gpu()?.unwrap().max_hz, Some(1_000_000_000));
    assert_eq!(e.apply_gpu(710_000_000)?.status, Status::Floor);
    f.put(&min, "400000000")?;
    let got = e.apply_gpu(710_000_000)?;
    assert_eq!((got.actual, got.status), (Some(700_000_000), Status::Applied));
    assert_eq!(e.apply_gpu(1_000_000_000)?.status, Status::Lower);
    drop(e);
    assert!(f.engine()?.recover()?.is_empty());
    assert_eq!(f.read(&max)?, "0\n");
    assert_eq!(f.read(&min)?, "400000000");
    Ok(())
}

#[test]
fn kgsl_mhz_and_reversed_power_levels_never_bypass_a_lower_axis() -> io::Result<()> {
    let f = Fixture::new()?;
    let max = format!("{KGSL}/max_clock_mhz");
    let pwr = format!("{KGSL}/max_pwrlevel");
    f.put(&format!("{KGSL}/freq_table_mhz"), "300 900 600")?;
    f.put(&max, "900")?;
    f.put(&pwr, "2")?;
    let mut e = f.engine()?;
    assert_eq!(e.gpu()?.unwrap().axis, GpuAxis::Mhz);
    assert_eq!(e.apply_gpu(610_000_000)?.status, Status::Lower);
    assert_eq!(f.read(&max)?, "900");
    f.put(&pwr, "0")?;
    assert_eq!(e.apply_gpu(610_000_000)?.status, Status::Applied);
    assert_eq!(f.read(&max)?, "600\n");
    f.put(&max, "300")?;
    assert!(e.handoff()?.is_empty());
    assert_eq!(f.read(&max)?, "300");
    fs::remove_file(f.0.join(max))?;
    assert_eq!(e.gpu()?.unwrap().axis, GpuAxis::PwrLevel);
    assert_eq!(e.apply_gpu(610_000_000)?.actual, Some(600_000_000));
    assert_eq!(f.read(&pwr)?, "1\n");
    assert!(e.handoff()?.is_empty());
    assert_eq!(f.read(&pwr)?, "0\n");
    Ok(())
}

#[test]
fn read_only_kgsl_axes_prefer_writable_gpu_max_clock_and_restore() -> io::Result<()> {
    let f = Fixture::new()?;
    let table = format!("{KGSL}/gpu_available_frequencies");
    let max = format!("{KGSL}/max_gpuclk");
    let pwr = format!("{KGSL}/max_pwrlevel");
    let clock = "sys/kernel/gpu/gpu_max_clock";
    let floor = "sys/kernel/gpu/gpu_min_clock";
    f.put(&table, "160000000 461000000 900000000 1200000000\n")?;
    f.put(&max, "300000000")?;
    f.put(&pwr, "0")?;
    f.put(clock, "1200")?;
    f.put(floor, "160")?;
    fs::set_permissions(f.0.join(&max), fs::Permissions::from_mode(0o444))?;
    fs::set_permissions(f.0.join(&pwr), fs::Permissions::from_mode(0o444))?;
    let mut e = f.engine()?;
    let g = e.gpu()?.unwrap();
    assert_eq!((g.path, g.axis, g.max_hz), ("/sys/kernel/gpu/gpu_max_clock", GpuAxis::Mhz, Some(1_200_000_000)));
    assert_eq!(e.apply_gpu(461_000_000)?.status, Status::Lower);
    assert_eq!(f.read(clock)?.trim(), "1200");
    fs::set_permissions(f.0.join(&max), fs::Permissions::from_mode(0o644))?;
    f.put(&max, "1200000000")?;
    fs::set_permissions(f.0.join(&max), fs::Permissions::from_mode(0o444))?;
    let got = e.apply_gpu(461_000_000)?;
    assert_eq!((got.status, got.actual, got.submitted), (Status::Applied, Some(461_000_000), true));
    assert_eq!(f.read(clock)?.trim(), "461");
    assert_eq!(f.read(&max)?.trim(), "1200000000");
    assert!(e.handoff()?.is_empty());
    assert_eq!(f.read(clock)?.trim(), "1200");
    assert!(!f.0.join("dev/soc_freqcap/caps.saved").exists());
    Ok(())
}

#[test]
fn mtk_ged_preserves_sparse_indices_and_v2_is_read_only() -> io::Result<()> {
    let f = Fixture::new()?;
    let ged = "sys/kernel/ged/hal/custom_upbound_gpu_freq";
    f.put(ged, "0")?;
    f.put("proc/gpufreq/gpufreq_opp_dump", "[07] freq = 600000, volt = 12\n[00] freq = 900000, volt = 24\n")?;
    let mut e = f.engine()?;
    assert_eq!(e.gpu()?.unwrap().axis, GpuAxis::Ged);
    assert_eq!(e.apply_gpu(610_000_000)?.status, Status::Applied);
    assert_eq!(f.read(ged)?, "7\n");
    assert!(e.handoff()?.is_empty());
    assert_eq!(f.read(ged)?, "0\n");
    let limit = "proc/gpufreqv2/limit_table";
    let row = "1 DEBUG 10 0 1 1 1\n";
    f.put(limit, row)?;
    f.put("proc/gpufreqv2/stack_working_opp_table", "[00] freq: 1716000, volt: 10\n[01] freq: 754000, volt: 5\n")?;
    let g = e.gpu()?.unwrap();
    assert_eq!((g.axis, g.max_hz, g.min_hz), (GpuAxis::MtkV2, Some(1_716_000_000), Some(754_000_000)));
    assert_eq!(e.apply_gpu(800_000_000)?.status, Status::Unsupported);
    assert_eq!(f.read(limit)?, row);
    Ok(())
}

#[test]
fn policy_scans_reopen_parents_and_reject_links() -> io::Result<()> {
    let f = Fixture::cpu()?;
    let e = f.engine()?;
    let parent = f.0.join("sys/devices/system/cpu/cpufreq");
    let p = parent.join("policy6");
    let before = e.topology()?;
    assert_eq!(before.len(), 2);
    assert_eq!(e.cpu_min(6), Some(883200));
    assert_eq!(e.cpu_min(16), None);
    assert!(e.cpu(16).is_err());
    f.put(&MIN6.replace("min", "cur"), "1632000")?;
    assert_eq!(e.cpu(6)?.cur_khz, Some(1632000));
    f.put(&MIN6.replace("scaling_min", "cpuinfo_cur"), "2112000")?;
    assert_eq!(e.cpu(6)?.cur_khz, Some(2112000));
    f.put(MIN6, "bad")?;
    assert_eq!(e.cpu_min(6), None);
    assert_eq!(e.cpu(6)?.min_khz, None);
    f.put(MIN6, "768000")?;
    let offline = f.0.join("offline");
    fs::rename(&p, &offline)?;
    assert_eq!(e.topology()?.len(), 1);
    symlink(&offline, &p)?;
    assert_eq!(e.topology()?.len(), 1);
    assert_eq!(e.cpu_min(6), None);
    assert!(e.cpu(6)?.max_khz.is_none());
    fs::remove_file(&p)?;
    fs::rename(&offline, &p)?;
    assert_eq!(e.topology()?, before);
    assert_eq!(e.cpu_min(6), Some(768000));
    fs::rename(&parent, &offline)?;
    symlink(&offline, &parent)?;
    assert!(e.topology()?.is_empty());
    Ok(())
}

#[test]
fn permission_only_checks_still_gate_every_axis() -> io::Result<()> {
    let f = Fixture::cpu()?;
    let mut e = f.engine()?;
    e.recover()?;
    assert!(!e.has_records());
    assert!(e.apply_cpu(0, 2227200)?.submitted);
    assert!(e.has_records());
    for path in ["dev/soc_freqcap/soc-walt.saved", "dev/soc_freqcap/msm.owned.saved",
                 "data/adb/soc_freqcap/run/gpu_mtk.saved"] {
        f.put(path, "pending")?;
        assert_eq!(e.apply_cpu(0, 1900800)?.status, Status::Pending);
        assert_eq!(f.read(MAX0)?.trim(), "2227200");
        assert!(!e.pending().is_empty());
        fs::remove_file(f.0.join(path))?;
    }
    f.put(MAX0, "1700000")?;
    assert!(e.pending().only_masked());
    assert_eq!(e.apply_cpu(0, 1900800)?.status, Status::Lower);
    assert_eq!(f.read(MAX0)?, "1700000");
    f.put(MAX0, "2227200")?;
    assert!(e.handoff()?.is_empty());
    assert!(!e.has_records());
    assert_eq!(f.read(MAX0)?.trim(), "3628800");
    Ok(())
}

#[test]
fn half_step_downward_converges_without_raising_or_touching_min() -> io::Result<()> {
    let f=Fixture::cpu()?;
    let mut e=f.engine()?;
    let p=e.topology()?.into_iter().find(|p|p.id==6).unwrap();
    assert_eq!(p.snap(2_112_000),Some(2_112_000));
    assert_eq!(e.patrol_cpu(6,2_112_000,true,None)?.status,Status::Pending);
    std::thread::sleep(Duration::from_millis(215));
    // First patrol after external max is hardware peak: current minus half-gap.
    let a=e.patrol_cpu(6,2_112_000,true,None)?;
    assert_eq!(a.target,2_438_400);
    assert_eq!(f.read(MAX6)?.trim(),"2438400");
    assert_eq!(f.read(MIN6)?.trim(),"883200");
    // Next patrol halves the remaining gap, never raises and never writes Min.
    std::thread::sleep(Duration::from_millis(215));
    let b=e.patrol_cpu(6,2_112_000,true,None)?;
    assert_eq!(b.target,2_112_000);
    assert_eq!(f.read(MAX6)?.trim(),"2112000");
    assert_eq!(f.read(MIN6)?.trim(),"883200");
    assert!(e.handoff()?.is_empty());
    Ok(())
}

#[test]
fn half_step_sequence_matches_current_minus_target_div_two() {
    let f=Fixture::cpu().unwrap();
    let mut e=f.engine().unwrap();
    let target=1_900_800;
    // The mathematical midpoints are 2_764_800 and 2_064_000; the fixture
    // lacks both OPPs, so each step snaps down to the nearest legal frequency.
    let values=[3_628_800,2_227_200,1_996_800,1_900_800];
    e.recover().unwrap();
    for pair in values.windows(2) {
        let out=e.patrol_cpu(0,target,true,None).unwrap();
        assert!(out.submitted && out.target<pair[0] && out.target>=target);
        assert_eq!((out.target,out.actual),(pair[1],Some(pair[1])));
        assert_eq!(f.read(MAX0).unwrap().trim(),pair[1].to_string());
    }
    assert!(!e.patrol_cpu(0,target,true,None).unwrap().submitted);
    assert!(e.handoff().unwrap().is_empty());
    assert_eq!(f.read(MAX0).unwrap().trim(),"3628800");
}

#[test]
fn direct_cap_claims_legal_off_peak_max_and_restores_it() -> io::Result<()> {
    let f = Fixture::cpu()?;
    f.put(MAX0, "1996800\n")?;
    f.put(MAX6, "3398400\n")?;
    let mut e = f.engine()?;
    for _ in 0..2 {
        assert!(!e.patrol_cpu(0, 1900800, false, None)?.submitted);
        assert!(!e.patrol_cpu(6, 2112000, false, None)?.submitted);
    }
    std::thread::sleep(Duration::from_millis(215));
    for (id, target, before) in [(0, 1900800, "1996800"), (6, 2112000, "3398400")] {
        let r = e.patrol_cpu(id, target, false, None)?;
        assert!(r.submitted, "id={id} status={:?} target={} actual={:?}", r.status, r.target, r.actual);
        assert_eq!((r.status, r.target, r.actual), (Status::Applied, target, Some(target)));
        assert_eq!(f.read(if id == 0 { MAX0 } else { MAX6 })?.trim(), target.to_string());
        assert!(f.read(JOURNAL)?.contains(before));
    }
    assert!(e.handoff()?.is_empty());
    assert_eq!(f.read(MAX0)?.trim(), "1996800");
    assert_eq!(f.read(MAX6)?.trim(), "3398400");
    Ok(())
}


#[test]
fn boot_generation_binds_baseline_and_stale_boot_never_writes() -> io::Result<()> {
    let f = Fixture::cpu()?;
    let boot = "proc/sys/kernel/random/boot_id";
    let mut e = f.engine()?;
    assert_eq!(e.apply_cpu(0, 1900800)?.status, Status::Applied);
    assert!(f.read(JOURNAL)?.contains("11111111222233334444555555555555"), "journal={:?}", f.read(JOURNAL));
    drop(e);
    // Same boot: a new process may restore the recorded baseline.
    let mut e = f.engine()?;
    assert!(e.recover()?.is_empty());
    assert_eq!(e.handoff_report().matched, 1);
    assert_eq!(f.read(MAX0)?.trim(), "3628800");
    drop(e);
    {
        let mut e = f.engine()?;
        assert_eq!(e.apply_cpu(0, 1900800)?.status, Status::Applied);
    }
    // Reboot: a stale journal row is retired for audit only, never written.
    f.put(boot, "aaaaaaaa-bbbb-cccc-dddd-eeeeeeeeeeee\n")?;
    let mut e = f.engine()?;
    assert!(e.recover()?.is_empty());
    assert_eq!(e.handoff_report().stale_boot, 1);
    assert_eq!((e.handoff_report().matched, e.handoff_report().released), (0, 0));
    assert_eq!(f.read(MAX0)?.trim(), "1900800");
    assert!(!f.0.join(JOURNAL).exists());
    Ok(())
}

#[test]
fn boot_unknown_keeps_row_and_malformed_boot_fails_closed() -> io::Result<()> {
    let f = Fixture::cpu()?;
    let boot = "proc/sys/kernel/random/boot_id";
    assert_eq!(f.engine()?.apply_cpu(0, 1900800)?.status, Status::Applied);
    fs::remove_file(f.0.join(boot))?;
    let mut e = f.engine()?;
    assert_eq!(e.recover()?.records, 1);
    assert_eq!(e.handoff_report().unresolved, 1);
    assert_eq!(e.handoff_report().matched, 0);
    assert_eq!(f.read(MAX0)?.trim(), "1900800");
    assert!(f.read(JOURNAL)?.contains("11111111222233334444555555555555"), "journal={:?}", f.read(JOURNAL));
    drop(e);
    f.put(boot, "11111111-2222-3333-4444-555555555555\n")?;
    let mut e = f.engine()?;
    assert!(e.recover()?.is_empty());
    assert_eq!(e.handoff_report().matched, 1);
    assert_eq!(f.read(MAX0)?.trim(), "3628800");
    for bad in ["not-a-boot-id\n", "00000000-0000-0000-0000-000000000000\n"] {
        f.put(boot, bad)?;
        assert!(f.engine().is_err());
    }
    Ok(())
}

#[test]
fn external_value_between_request_and_baseline_retires_as_overridden() -> io::Result<()> {
    let f = Fixture::cpu()?;
    let mut e = f.engine()?;
    assert_eq!(e.apply_cpu(0, 1900800)?.status, Status::Applied);
    f.put(MAX0, "2227200")?;
    assert!(e.handoff()?.is_empty());
    let r = e.handoff_report();
    assert_eq!((r.external_overridden, r.matched, r.submitted), (1, 0, 0));
    assert_eq!(f.read(MAX0)?.trim(), "2227200");
    assert!(!e.owns_cpu_request(0));
    Ok(())
}

#[test]
fn replaced_node_is_released_without_touching_the_new_node() -> io::Result<()> {
    let f = Fixture::cpu()?;
    let mut e = f.engine()?;
    assert_eq!(e.apply_cpu(0, 1900800)?.status, Status::Applied);
    let replacement = "sys/devices/system/cpu/cpufreq/policy0/scaling_max_freq.new";
    f.put(replacement, "1900800\n")?;
    fs::rename(f.0.join(replacement), f.0.join(MAX0))?;
    assert!(e.handoff()?.is_empty());
    let r = e.handoff_report();
    assert_eq!((r.released, r.matched, r.external_overridden), (1, 0, 0));
    assert_eq!(f.read(MAX0)?.trim(), "1900800");
    assert!(!f.0.join(JOURNAL).exists());
    Ok(())
}

#[test]
fn mtk_v2_display_cap_reads_the_combined_ceiling_when_the_layer_is_unset() -> io::Result<()> {
    // MT6993 shape: the request layer we own carries no ceiling at all, while
    // the driver's combined ceiling is in force. The peak is still reported by
    // the probe; only the display value needs the second statement.
    let f = Fixture::new()?;
    let limit = "proc/gpufreqv2/limit_table";
    let table = "proc/gpufreqv2/stack_working_opp_table";
    f.put(table, "[00] freq: 1716000, volt: 9\n[01] freq: 1380000, volt: 8\n[02] freq: 754000, volt: 7\n")?;
    let rows = "0 SYSTEM 10 -1 -1 0 0\n1 DEBUG 20 -1 -1 0 0\n";
    let text = format!("{rows}current_ceiling: 1\n");
    f.put(limit, &text)?;
    let mut e = f.engine()?;
    let g = e.gpu()?.unwrap();
    assert_eq!((g.path, g.axis, g.hw_max), ("/proc/gpufreqv2/limit_table", GpuAxis::MtkV2, 1_716_000_000));
    assert_eq!(g.max_hz, None);
    assert_eq!(e.gpu_display()?.unwrap().1, Some(1_380_000_000));
    // Display only: probing, the read-only backend and the node text stay put.
    assert_eq!(e.apply_gpu(800_000_000)?.status, Status::Unsupported);
    assert_eq!(f.read(limit)?, text);
    Ok(())
}

#[test]
fn mtk_v2_display_cap_is_none_without_usable_ceiling_evidence() -> io::Result<()> {
    let f = Fixture::new()?;
    let limit = "proc/gpufreqv2/limit_table";
    // Sparse working OPP indices: the index printed by the driver is the OPP
    // id, so an id that is absent from the table is not a frequency.
    f.put("proc/gpufreqv2/stack_working_opp_table",
        "[00] freq: 1716000, volt: 9\n[02] freq: 754000, volt: 7\n")?;
    let e = f.engine()?;
    f.put(limit, "current_ceiling: 2\n")?;
    assert_eq!(e.gpu_display()?.unwrap().1, Some(754_000_000));
    assert!(e.gpu().is_err()); // display cannot grant write access
    let row = "1 DEBUG 20 -1 -1 0 0\n";
    for (extra, want) in [
        ("", None),                                   // layer unset, no summary
        ("current_ceiling: 0\n", Some(1_716_000_000)),
        ("current_ceiling: 2\n", Some(754_000_000)),
        ("current_ceiling: 1\n", None),               // id 1 is not in the table
        ("current_ceiling: -1\n", None),              // unset, not an index
        ("current_ceiling:\n", None),
        ("current_ceiling: \n", None),
        ("current_ceiling: x\n", None),
        ("current_ceiling: 0\ncurrent_ceiling: 2\n", None), // two different caps
        ("current_ceiling: 0\ncurrent_ceiling: 0\n", Some(1_716_000_000)),
        ("current_ceiling_enable: 1\n", None),        // a sibling key, not a cap
        ("current_floor: 2\n", None),
        ("Current_Ceiling = 2\n", Some(754_000_000)),
        ("current ceiling: 0\n", Some(1_716_000_000)),
    ] {
        f.put(limit, &format!("{row}{extra}"))?;
        let g = e.gpu()?.unwrap();
        assert_eq!(g.max_hz, None, "extra={extra:?}");
        assert_eq!(e.gpu_display()?.unwrap().1, want, "extra={extra:?}");
    }
    Ok(())
}

#[test]
fn combined_ceiling_wins_over_the_layer_row_and_leaves_it_untouched() -> io::Result<()> {
    let f = Fixture::new()?;
    let limit = "proc/gpufreqv2/limit_table";
    f.put("proc/gpufreqv2/stack_working_opp_table",
        "[00] freq: 1716000, volt: 9\n[01] freq: 1380000, volt: 8\n[02] freq: 754000, volt: 7\n")?;
    let row = "1 DEBUG 20 2 -1 1 0\n";
    let e = f.engine()?;
    f.put(limit, row)?;
    let g = e.gpu()?.unwrap();
    // Without a summary the layer value stays the only evidence, as before.
    assert_eq!((g.max_hz, e.gpu_display()?.unwrap().1), (Some(754_000_000), Some(754_000_000)));
    // With one, the driver's combined ceiling is the current limit; the layer
    // row and `max_hz` are not rewritten from it.
    let text = format!("{row}current_ceiling: 1\n");
    f.put(limit, &text)?;
    let g = e.gpu()?.unwrap();
    assert_eq!(g.max_hz, Some(754_000_000));
    assert_eq!(e.gpu_display()?.unwrap().1, Some(1_380_000_000));
    assert_eq!(f.read(limit)?, text);
    Ok(())
}

#[test]
fn display_cap_for_other_backends_is_the_limit_node_not_a_clock() -> io::Result<()> {
    // Mali Hz: the cap is the max_freq node, never cur_freq or the peak.
    let f = Fixture::new()?;
    let base = "sys/class/devfreq/13000000.mali";
    f.put(&format!("{base}/available_frequencies"), "400000000, 1000000000 700000000\n")?;
    f.put(&format!("{base}/max_freq"), "700000000\n")?;
    f.put(&format!("{base}/min_freq"), "400000000\n")?;
    f.put(&format!("{base}/cur_freq"), "400000000\n")?;
    let e = f.engine()?;
    let g = e.gpu()?.unwrap();
    assert_eq!((g.max_hz, e.gpu_display()?.unwrap().1), (Some(700_000_000), Some(700_000_000)));
    drop(e);

    // KGSL MHz with a reversed power-level axis: the selected axis is the cap.
    let f = Fixture::new()?;
    f.put(&format!("{KGSL}/freq_table_mhz"), "300 900 600")?;
    f.put(&format!("{KGSL}/max_clock_mhz"), "900\n")?;
    f.put(&format!("{KGSL}/max_pwrlevel"), "2\n")?;
    f.put(&format!("{KGSL}/gpuclk"), "300000000\n")?;
    let e = f.engine()?;
    let g = e.gpu()?.unwrap();
    assert_eq!((g.axis, g.max_hz, e.gpu_display()?.unwrap().1),
        (GpuAxis::Mhz, Some(900_000_000), Some(900_000_000)));
    drop(e);

    // Old MTK GED: the cap is the OPP index stored in the upbound node.
    let f = Fixture::new()?;
    let ged = "sys/kernel/ged/hal/custom_upbound_gpu_freq";
    f.put(ged, "7\n")?;
    f.put("proc/gpufreq/gpufreq_opp_dump", "[07] freq = 600000, volt = 12\n[00] freq = 900000, volt = 24\n")?;
    let e = f.engine()?;
    let g = e.gpu()?.unwrap();
    assert_eq!((g.axis, g.max_hz, e.gpu_display()?.unwrap().1),
        (GpuAxis::Ged, Some(600_000_000), Some(600_000_000)));
    Ok(())
}

#[test]
fn submitted_restore_stays_pending_until_readback_matches_baseline() -> io::Result<()> {
    let f = Fixture::cpu()?;
    f.put(MAX0, "2112000\n")?;
    let m = fs::metadata(f.0.join(MAX0))?;
    let line = format!("/{MAX0} 3628800 2112000 1900800 1 9000000000000 {} {} 11111111222233334444555555555555\n",
        m.dev(), m.ino());
    f.put(JOURNAL, &line)?;
    let mut e = f.engine()?;
    assert_eq!(e.recover()?.records, 1, "journal={:?} report={:?}", f.read(JOURNAL), e.handoff_report());
    let r = e.handoff_report();
    assert_eq!((r.submitted, r.matched, r.unresolved), (1, 0, 0));
    assert_eq!(e.pending().settling, 1);
    assert_eq!(f.read(MAX0)?.trim(), "2112000");
    f.put(MAX0, "1900800\n")?;
    assert!(e.handoff()?.is_empty());
    let r = e.handoff_report();
    assert_eq!((r.submitted, r.matched), (0, 1));
    assert_eq!(f.read(MAX0)?.trim(), "3628800");
    Ok(())
}

#[test]
fn stale_cpuinfo_peak_falls_back_to_a_live_policy_sample_not_the_limit() -> io::Result<()> {
    let f = Fixture::cpu()?;
    let e = f.engine()?;
    f.put(MAX6, "2600000")?;
    f.put(&MAX6.replace("scaling_max", "cpuinfo_cur"), "4210000")?;
    assert_eq!(e.cpu(6)?.cur_khz, Some(4210000));
    let scaling = MAX6.replace("max_freq", "cur_freq");
    f.put(&scaling, "1830000")?;
    assert_eq!(e.cpu_display(6)?.cur_khz, Some(1830000));
    f.put(&scaling, "4210000")?;
    assert_eq!(e.cpu_display(6)?.cur_khz, None);
    assert_eq!(e.cpu_display(6)?.max_khz, Some(2600000));
    f.put(&scaling, "2600000")?;
    assert_eq!(e.cpu_display(6)?.cur_khz, Some(2600000));
    Ok(())
}

#[test]
fn display_fallback_ignores_bus_devices_and_never_grants_writes() -> io::Result<()> {
    let f = Fixture::new()?;
    for name in ["kgsl-busmon", "gpu-bwmon", "mali-memlat", "gpu-ddr", "ufshci", "gpufreq_core"] {
        f.put(&format!("sys/class/devfreq/{name}/available_frequencies"),"1100000000 900000000")?;
    }
    let mut e = f.engine()?;
    assert!(e.gpu_observe("").is_none());
    let base = "sys/class/devfreq/19a00000.mali";
    f.put(&format!("{base}/available_frequencies"),"300000 600000,900000 300000")?;
    f.put(&format!("{base}/cur_freq"),"300000")?;
    f.put(&format!("{base}/max_freq"),"600000")?;
    let observed=e.gpu_observe("").unwrap();
    assert_eq!(observed.steps,[900000000,600000000,300000000]);
    assert_eq!(observed.current_hz,Some(300000000));
    assert_eq!(observed.limit_hz,Some(600000000));
    assert!(e.gpu()?.is_none());
    assert_eq!(e.apply_gpu(300000000)?.status,Status::Unsupported);
    assert_eq!(f.read(&format!("{base}/max_freq"))?,"600000");
    assert!(!f.0.join(JOURNAL).exists());
    f.put(&format!("{base}/cur_freq"),"600000")?;
    assert_eq!(e.gpu_observe(&observed.hint).unwrap().current_hz,Some(600000000));
    assert!(e.gpu_observe("none").is_none());
    fs::rename(f.0.join(base),f.0.join("sys/class/devfreq/98000000.gpu"))?;
    assert_eq!(e.gpu_observe(&observed.hint).unwrap().hint,"98000000.gpu");
    f.put(&format!("{base}/available_frequencies"),"300000000 600000000")?;
    assert!(e.gpu_observe("").is_none());
    Ok(())
}

#[test]
fn alternate_mtk_dump_preserves_domain_identity() -> io::Result<()> {
    for path in ["gpu_working_opp_table","gpufreq_opp_dump"] {
        let f=Fixture::new()?;
        f.put(&format!("proc/gpufreqv2/{path}"),"[00] freq = 1716000, volt = 9\n[05] freq = 546000, volt = 6\n")?;
        f.put("proc/gpufreqv2/limit_table","current_ceiling: 5\n")?;
        let e=f.engine()?;
        let v=e.gpu_observe("").unwrap();
        assert_eq!(v.steps,[1716000000,546000000]);
        assert_eq!((v.current_hz,v.limit_hz),(None,None));
        let d="sys/class/devfreq/12345678.immortalis";
        f.put(&format!("{d}/available_frequencies"),"1716000000 640000000")?;
        f.put(&format!("{d}/cur_freq"),"546000000")?;
        f.put(&format!("{d}/max_freq"),"1716000000")?;
        assert!(e.gpu_peer("",&v.steps).is_none());
        f.put(&format!("{d}/available_frequencies"),"1716000000 546000000")?;
        let v=e.gpu_observe("").unwrap();
        assert_eq!((v.current_hz,v.limit_hz),(Some(546000000),Some(1716000000)));
        assert!(e.gpu()?.is_none());
    }
    Ok(())
}

#[test]
fn kgsl_current_fallback_never_substitutes_peak_or_limit() -> io::Result<()> {
    let f=Fixture::new()?;
    f.put(&format!("{KGSL}/gpu_available_frequencies"),"1100000000 389000000 222000000")?;
    f.put(&format!("{KGSL}/max_gpuclk"),"389000000")?;
    let e=f.engine()?;
    let g=e.gpu()?.unwrap();
    assert_eq!(e.gpu_cur_hz(&g),None);
    f.put(&format!("{KGSL}/gpu_cur_freq"),"222000000")?;
    assert_eq!(e.gpu_cur_hz(&g),Some(222000000));
    f.put(&format!("{KGSL}/gpuclk"),"389000000")?;
    assert_eq!(e.gpu_cur_hz(&g),Some(389000000));
    f.put(&format!("{KGSL}/gpuclk"),"0")?;
    f.put(&format!("{KGSL}/gpu_cur_freq"),"9999999999")?;
    assert_eq!(e.gpu_cur_hz(&g),None);
    Ok(())
}

#[test]
fn diagnostic_hints_cannot_follow_a_mirror_link_or_escape_devfreq() -> io::Result<()> {
    let f=Fixture::new()?;
    f.put("secret/available_frequencies","700000000 800000000")?;
    fs::create_dir_all(f.0.join("sys/class/devfreq"))?;
    symlink(f.0.join("secret"),f.0.join("sys/class/devfreq/mali"))?;
    let e=f.engine()?;
    for hint in ["", "mali", "../../../secret", "/proc", "../gpu"] {
        assert!(e.gpu_observe(hint).is_none());
    }
    Ok(())
}

#[test]
fn passive_receipts_never_adopt_equal_limits_or_replacement_inodes() -> io::Result<()> {
    let f = Fixture::cpu()?;
    let mut e = f.engine()?;
    let mut held = u32::MAX;
    e.measured_policies(&mut held)?;
    assert_eq!(held, 0);
    assert!(e.apply_cpu(0, 2227200)?.submitted);
    e.measured_policies(&mut held)?;
    assert_eq!(held, 1);
    fs::rename(f.0.join(MAX0),f.0.join("retired"))?;
    f.put(MAX0,"2227200")?;
    e.measured_policies(&mut held)?;
    assert_eq!(held, 0);
    assert_eq!(f.read(MAX0)?,"2227200");
    Ok(())
}

#[test]
fn msm_reason_and_veto_are_non_authorizing() -> io::Result<()> {
    let f=Fixture::cpu()?;
    let mut e=f.engine()?;
    for (raw,reason) in [("6:4396800 7:4396800","msm_vote"),("6:4400000 7:0 broken","msm_format"),
        ("6:4396800","msm_partial"),("6:4396800 6:4396800","msm_format"),("","msm_format")] {
        f.put(MSM,raw)?;
        let outcome=e.apply_cpu(6,2112000)?;
        assert_eq!(outcome.status,Status::Pending);
        assert_eq!(e.cpu_gate(6),reason);
        assert_eq!(e.same_vote_veto(6,4396800,192),reason=="msm_vote");
        assert!(!e.same_vote_veto(6,4396800,64));
        assert!(!outcome.submitted && !e.owns_cpu_request(6));
        assert_eq!(f.read(MAX6)?.trim(),"4396800");
    }
    Ok(())
}

#[test]
fn monitored_policy_requires_fresh_matching_evidence_and_no_msm_veto() -> io::Result<()> {
    let f=Fixture::cpu()?;let mut e=f.engine()?;
    let dump="proc/oplus_freqreq_monitor/fqm_dump";
    f.put("proc/oplus_freqreq_monitor/fqm_enable","enabled=1\n")?;
    f.put("proc/oplus_freqreq_monitor/fqm_dump_enable","1\n")?;
    let head="cnt, 2\nreq, index, timestamp, cluster, pid, larget_min, smallest_max, min, max, max_cluster, comm, utc, stack\n";
    let row=|ts,lim|format!("7, 3, {ts}, 1, 44, 0, 42, 0, {lim}, 1, fixture, time, freq_qos_update_request<-store_scaling_max_freq<-other\n");
    let mut t=libc::timespec{tv_sec:0,tv_nsec:0};
    // SAFETY: a single valid writable timespec, same clock as the engine.
    assert_eq!(unsafe{libc::clock_gettime(libc::CLOCK_MONOTONIC,&mut t)},0);
    let now=t.tv_sec*1000+t.tv_nsec/1000000;
    let valid=row(now,4396800);
    let cases=[("fqm_missing",String::new()),("fqm_mismatch",row(now,2227200)),
      ("fqm_conflict",format!("{valid}{}",row(now,2438400))),("fqm_format",row(now+500000,4396800)),
      ("stabilizing",valid.clone())];
    for (reason,text) in cases {
        f.put(dump,&format!("{head}{text}"))?;
        assert_eq!(e.apply_cpu(6,2438400)?.status,Status::Pending);
        assert_eq!(e.cpu_gate(6),reason);assert_eq!(f.read(MAX6)?,"4396800\n");
        assert!(!e.owns_cpu_request(6));
    }
    f.put(MSM,"6:4396800 7:4396800")?;
    assert_eq!(e.apply_cpu(6,2438400)?.status,Status::Pending);
    assert_eq!(e.cpu_gate(6),"msm_vote");assert!(!e.owns_cpu_request(6));
    Ok(())
}

#[test]
fn expired_monitor_backoff_is_negative_only_and_cannot_extend_itself() -> io::Result<()> {
    let f=Fixture::cpu()?; let mut e=f.engine()?;
    let dump="proc/oplus_freqreq_monitor/fqm_dump";
    f.put("proc/oplus_freqreq_monitor/fqm_enable","enabled=1\n")?;
    f.put("proc/oplus_freqreq_monitor/fqm_dump_enable","1\n")?;
    let head="cnt, 1\nreq, index, timestamp, cluster, pid, larget_min, smallest_max, min, max, max_cluster, comm, utc, stack\n";
    let row=|t|format!("{head}7, 3, {t}, 1, 44, 0, 42, 0, 4396800, 1, fixture, time, freq_qos_update_request<-store_scaling_max_freq<-other\n");
    let mut t=libc::timespec{tv_sec:0,tv_nsec:0};
    // SAFETY: valid writable Linux timespec.
    assert_eq!(unsafe {libc::clock_gettime(libc::CLOCK_MONOTONIC,&mut t)},0);
    let now=t.tv_sec*1000+t.tv_nsec/1000000;
    // Hosts booted <60s cannot manufacture a real expired timestamp. The
    // pure timing test covers the expiry boundary independently of uptime.
    let old=row(1);let fresh=row(now);
    f.put(dump,&old)?;
    let check=|e:&mut Engine,target,why:&str|->io::Result<()>{
        let r=e.apply_cpu(6,target)?;
        assert!(!r.submitted && !e.owns_cpu_request(6));
        assert_eq!(e.cpu_gate(6),why);assert_eq!(f.read(MAX6)?.trim(),"4396800");Ok(())
    };
    if now>60001 {
        for _ in 0..3{check(&mut e,2438400,"fqm_expired")?;}
        f.put(dump,&fresh)?;
        check(&mut e,2438400,"fqm_deferred")?;
        assert_eq!(e.fqm_deferred(),1);
        check(&mut e,2112000,"stabilizing")?;
        f.put(dump,&old)?;
        for _ in 0..3{check(&mut e,2438400,"fqm_expired")?;}
        f.put(MSM,"6:4396800 7:4396800")?;
        check(&mut e,2438400,"msm_vote")?;
        f.put(MSM,"6:2147483647 7:2147483647")?;
        for _ in 0..3{check(&mut e,2438400,"fqm_expired")?;}
        e.handoff()?;
    }
    f.put(dump,&fresh)?;check(&mut e,2438400,"stabilizing")?;
    f.put(dump,"invalid\n")?;check(&mut e,2438400,"fqm_format")?;
    assert!(!e.has_records()); Ok(())
}

#[test]
fn changing_target_needs_two_new_consistent_samples() -> io::Result<()> {
    let f=Fixture::cpu()?;let mut e=f.engine()?;
    assert_eq!(e.apply_cpu(6,2112000)?.status,Status::Pending);
    std::thread::sleep(Duration::from_millis(215));
    let changed=e.apply_cpu(6,2438400)?;
    assert!(!changed.submitted && changed.status==Status::Pending);
    assert_eq!(f.read(MAX6)?.trim(),"4396800");
    std::thread::sleep(Duration::from_millis(215));
    assert_eq!(e.apply_cpu(6,2438400)?.status,Status::Applied);
    assert!(e.handoff()?.is_empty());assert_eq!(f.read(MAX6)?.trim(),"4396800");Ok(())
}

#[test]
fn broken_topology_breaks_a_pending_sample() -> io::Result<()> {
    let f=Fixture::cpu()?;let mut e=f.engine()?;
    assert_eq!(e.apply_cpu(6,2112000)?.status,Status::Pending);
    let key=MAX6.replace("scaling_max_freq","cpuinfo_max_freq");let list=MAX6.replace("scaling_max_freq","scaling_available_frequencies");let saved=f.read(&list)?;f.put(&list,"bad")?;
    f.put(&key,"oops")?;assert!(e.apply_cpu(6,2112000).is_err());f.put(&key,"4608000")?;f.put(&list,&saved)?;
    std::thread::sleep(Duration::from_millis(215));
    assert_eq!(e.apply_cpu(6,2112000)?.status,Status::Pending);
    assert!(!e.owns_cpu_request(6));Ok(())
}

#[test]
fn negative_preflight_requires_the_same_unowned_node_and_loses_on_change() -> io::Result<()> {
    let f=Fixture::cpu()?;
    let mut e=f.engine()?;
    f.put("proc/oplus_freqreq_monitor/fqm_enable","enabled=1\n")?;
    f.put("proc/oplus_freqreq_monitor/fqm_dump_enable","1\n")?;
    f.put("proc/oplus_freqreq_monitor/fqm_dump", "cnt, 1\nreq, index, timestamp, cluster, pid, larget_min, smallest_max, min, max, max_cluster, comm, utc, stack\n7, 3, 1, 1, 44, 0, 42, 0, 4396800, 1, fixture, time, freq_qos_update_request<-store_scaling_max_freq<-other\n")?;
    let p=e.topology()?.into_iter().find(|v| v.id==6).unwrap();
    assert!(e.deferred_patrol(&p,2438400).is_none());
    for _ in 0..3 {assert!(!e.apply_cpu(6,2438400)?.submitted);}
    if e.cpu_gate(6)=="fqm_expired" {
        let r=e.deferred_patrol(&p,2438400).unwrap();
        assert_eq!(r.status,Status::Pending);
        assert!(!r.submitted && !e.has_cpu_record(6));
        assert!(e.deferred_patrol(&p,2112000).is_none());
        f.put(MSM,"6:4396800 7:4396800")?;
        assert!(e.deferred_patrol(&p,2438400).is_none());
        f.put(MSM,"6:2147483647 7:2147483647")?;
        f.put(MAX6,"4608000")?;
        assert!(e.deferred_patrol(&p,2438400).is_none());
        assert_eq!(e.apply_cpu(6,2438400)?.status,Status::Applied);
        assert!(e.deferred_patrol(&p,2438400).is_none());
        assert!(e.handoff()?.is_empty());
        assert_eq!(f.read(MAX6)?.trim(),"4608000");
    }
    Ok(())
}

#[test]
fn one_step_needs_settled_ownership_and_a_second_permission_at_commit()->io::Result<()>{
    let f=Fixture::cpu()?;let mut e=f.engine()?;
    assert!(!e.try_owned_step(0,1996800,1900800,&||true)?.submitted);
    assert_eq!(e.apply_cpu(0,1996800)?.actual,Some(1996800));
    let called=std::cell::Cell::new(0);
    let o=e.try_owned_step(0,1996800,1900800,&||{called.set(called.get()+1);called.get()==1})?;
    assert!(!o.submitted);assert_eq!(called.get(),2);assert_eq!(f.read(MAX0)?.trim(),"1996800");
    assert!(!e.try_owned_step(0,1996800,787200,&||true)?.submitted);
    assert!(e.try_owned_step(0,1996800,1900800,&||true)?.submitted);
    f.put(MAX0,"787200")?;assert!(!e.withdraw_cpu(0,1900800,1996800)?);
    assert_eq!(f.read(MAX0)?.trim(),"787200");assert!(e.handoff()?.is_empty());assert_eq!(f.read(MAX0)?.trim(),"787200");Ok(())
}

#[test]
fn deferred_patrol_rejects_a_policy_changed_after_topology() -> io::Result<()> {
    let f=Fixture::cpu()?;let mut e=f.engine()?;
    let dump="proc/oplus_freqreq_monitor/fqm_dump";
    let list=MAX6.replace("scaling_max_freq","scaling_available_frequencies");
    f.put("proc/oplus_freqreq_monitor/fqm_enable","enabled=1\n")?;
    f.put("proc/oplus_freqreq_monitor/fqm_dump_enable","1\n")?;
    f.put(dump, "cnt, 1\nreq, index, timestamp, cluster, pid, larget_min, smallest_max, min, max, max_cluster, comm, utc, stack\n7, 3, 1, 1, 44, 0, 42, 0, 4396800, 1, fixture, time, freq_qos_update_request<-store_scaling_max_freq<-other\n")?;
    let p=e.topology()?.into_iter().find(|v| v.id==6).unwrap();
    for _ in 0..3 {assert!(!e.apply_cpu(6,2438400)?.submitted);}
    if e.cpu_gate(6)=="fqm_expired" {
        let r=e.deferred_patrol(&p,2438400).unwrap();
        assert_eq!(r.status,Status::Pending);
        // The frame-start policy still lists 2438400; the live table no longer
        // does. The negative preflight must not reuse the stale snapshot.
        f.put(&list,"768000 883200 2112000 3398400 4396800")?;
        assert!(e.deferred_patrol(&p,2438400).is_none());
        assert!(!e.has_cpu_record(6) && !e.owns_cpu_request(6));
        assert_eq!(f.read(MAX6)?.trim(),"4396800");
    }
    Ok(())
}

#[test]
fn same_limit_different_proof_never_reuses_first_sample() -> io::Result<()> {
    for change in ["request", "timestamp", "cluster", "table"] {
        let f=Fixture::cpu()?;let mut e=f.engine()?;
        let mut t=libc::timespec{tv_sec:0,tv_nsec:0};
        // SAFETY: writable LP64 timespec, same clock as the FQM driver.
        assert_eq!(unsafe{libc::clock_gettime(libc::CLOCK_MONOTONIC,&mut t)},0);
        let at=t.tv_sec*1000+t.tv_nsec/1000000;
        let dump="proc/oplus_freqreq_monitor/fqm_dump";
        let row=|req,ts,cid|format!("cnt, 1\nreq, index, timestamp, cluster, pid, larget_min, smallest_max, min, max, max_cluster, comm, utc, stack\n{req}, 3, {ts}, {cid}, 44, 0, 42, 0, 4396800, 1, fixture, time, freq_qos_update_request<-store_scaling_max_freq<-other\n");
        f.put("proc/oplus_freqreq_monitor/fqm_enable","enabled=1\n")?;
        f.put("proc/oplus_freqreq_monitor/fqm_dump_enable","1\n")?;
        f.put(dump,&row(7,at,1))?;
        assert!(!e.apply_cpu(6,2438400)?.submitted);
        assert_eq!(e.cpu_gate(6),"stabilizing");
        std::thread::sleep(Duration::from_millis(215));
        match change {
            "request"=>f.put(dump,&row(8,at,1))?,
            "timestamp"=>f.put(dump,&row(7,at+1,1))?,
            "cluster"=>{for cpu in [6,7]{f.put(&format!("sys/devices/system/cpu/cpu{cpu}/topology/cluster_id"),"2")?;}f.put(dump,&row(7,at,2))?;},
            _=>f.put(&MAX6.replace("scaling_max_freq","scaling_available_frequencies"),"768000 883200 2112000 2438400 4396800")?,
        }
        assert!(!e.apply_cpu(6,2438400)?.submitted,"reused earlier {change}");
        assert_eq!(e.cpu_gate(6),"stabilizing");
        assert!(!e.has_cpu_record(6));assert_eq!(f.read(MAX6)?.trim(),"4396800");
        std::thread::sleep(Duration::from_millis(215));
        assert_eq!(e.apply_cpu(6,2438400)?.status,Status::Applied);
        assert!(e.handoff()?.is_empty());assert_eq!(f.read(MAX6)?.trim(),"4396800");
    }
    Ok(())
}

#[test]
fn changed_table_must_revoke_both_negative_paths() -> io::Result<()> {
    let f=Fixture::cpu()?; let mut e=f.engine()?;
    let dump="proc/oplus_freqreq_monitor/fqm_dump";
    let list=MAX6.replace("scaling_max_freq","scaling_available_frequencies");
    f.put("proc/oplus_freqreq_monitor/fqm_enable","enabled=1\n")?;
    f.put("proc/oplus_freqreq_monitor/fqm_dump_enable","1\n")?;
    let row=|stamp|format!("cnt, 1\nreq, index, timestamp, cluster, pid, larget_min, smallest_max, min, max, max_cluster, comm, utc, stack\n7, 3, {stamp}, 1, 44, 0, 42, 0, 4396800, 1, fixture, time, freq_qos_update_request<-store_scaling_max_freq<-other\n");
    let mut t=libc::timespec{tv_sec:0,tv_nsec:0};
    // SAFETY: t is a writable timespec. Historical timestamps use MONOTONIC.
    assert_eq!(unsafe {libc::clock_gettime(libc::CLOCK_MONOTONIC,&mut t)},0);
    let at=t.tv_sec*1000+t.tv_nsec/1_000_000;
    // Only a host with a minute of uptime can have an expired real record.
    if at>60_001 {
        f.put(dump,&row(1))?;
        for _ in 0..3 {assert!(!e.apply_cpu(6,2438400)?.submitted);}
        assert_eq!(e.cpu_gate(6),"fqm_expired");
    }
    // Goal still legal but another OPP disappears. A new record arrives.
    f.put(&list,"768000 883200 2112000 2438400 4396800")?;
    f.put(dump,&row(at))?;
    let new=e.topology()?.into_iter().find(|p|p.id==6).unwrap();
    assert!(e.deferred_patrol(&new,2438400).is_none());
    assert!(!e.apply_cpu(6,2438400)?.submitted);
    assert_eq!(e.cpu_gate(6),"stabilizing");
    assert!(!e.has_cpu_record(6));assert_eq!(f.read(MAX6)?.trim(),"4396800");
    Ok(())
}

#[test]
fn foreground_baseline_is_the_live_max_not_peak_or_history()->io::Result<()> {
    let f=Fixture::cpu()?; let mut e=f.engine()?;
    e.foreground_context(1);
    f.put(MSM,"6:4396800 7:4396800")?;
    f.put("proc/oplus_freqreq_monitor/fqm_enable","enabled=1")?;
    let p=e.topology()?.remove(1);
    let o=e.foreground_patrol(&p,2438400,false,None,&||true)?;
    assert_eq!(o.status,Status::Applied);assert!(e.holding_cpu(6,2438400));
    assert!(e.handoff()?.is_empty());
    assert_eq!(f.read(MAX6)?.trim(),"4396800");
    assert_eq!(f.read(MIN6)?.trim(),"883200");
    Ok(())
}

#[test]
fn foreground_rechecks_identity_and_consent_after_intent()->io::Result<()> {
    let f=Fixture::cpu()?; let mut e=f.engine()?;
    e.foreground_context(1);
    let mut p=e.topology()?.remove(1);
    let permit=||!f.0.join(JOURNAL).exists();
    assert_eq!(e.foreground_patrol(&p,2438400,false,None,&permit)?.status,Status::Rejected);
    assert!(!e.has_cpu_record(6));
    p.members=64;
    assert_eq!(e.foreground_patrol(&p,2438400,false,None,&||true)?.status,Status::Rejected);
    assert_eq!(f.read(MAX6)?.trim(),"4396800");Ok(())
}

#[test]
fn bottom_guard_needs_two_more_equal_full_samples_even_across_contexts()->io::Result<()> {
    let f=Fixture::cpu()?;let mut e=f.engine()?;
    f.put(MAX0,"384000")?;e.foreground_context(101);
    assert!(!e.apply_cpu(0,1900800)?.submitted);
    e.foreground_context(102);f.put(MAX0,"3628800")?;
    assert!(!e.apply_cpu(0,1900800)?.submitted);
    assert!(!e.apply_cpu(0,1900800)?.submitted);
    assert!(e.apply_cpu(0,1900800)?.submitted);
    assert!(e.handoff()?.is_empty());assert_eq!(f.read(MAX0)?.trim(),"3628800");Ok(())
}

#[test]
fn changed_max_recaps_but_replacement_needs_a_fresh_sample()->io::Result<()> {
    for replaced in [false,true] {
        let f=Fixture::cpu()?;let mut e=f.engine()?;e.foreground_context(1);
        assert!(e.apply_cpu(6,2112000)?.submitted);
        if replaced {fs::rename(f.0.join(MAX6),f.0.join("prior"))?;}
        f.put(MAX6,"3398400")?;
        if replaced {
            assert!(!e.apply_cpu(6,2112000)?.submitted);
            assert!(!e.has_cpu_record(6));assert_eq!(f.read(MAX6)?,"3398400");
        }
        assert!(e.apply_cpu(6,2112000)?.submitted);
        assert_eq!(f.read(MAX6)?.trim(),"2112000");
        assert!(!e.apply_cpu(6,2112000)?.submitted);
        assert!(e.handoff()?.is_empty());assert_eq!(f.read(MAX6)?.trim(),"3398400");
    }
    Ok(())
}

#[test]
fn repeated_same_context_obeys_fresh_vendor_max_and_does_not_restore_abandoned_caps()->io::Result<()>{
    let f=Fixture::cpu()?;let mut e=f.engine()?;e.foreground_context(1);
    let p=e.topology()?.remove(0);let min=MAX0.replace("max_freq","min_freq");
    for value in [1536000,1900800,2227200,1996800,1900800,1536000,1900800,2112000,1536000] {
        f.put(MAX0,&value.to_string())?;
        let o=e.foreground_patrol(&p,1900800,false,None,&||true)?;
        assert_eq!(o.submitted,value>1900800);
        assert_eq!(o.actual,Some(value.min(1900800)));
        assert_eq!(f.read(MAX0)?.trim(),value.min(1900800).to_string());
        if value<1900800 {assert_eq!(e.cpu_gate(0),"system_lower");assert!(!e.has_cpu_record(0));}
        if value>1900800 {assert!(e.frame_receipt(0,value,1900800));}
        for _ in 0..3 {assert!(!e.foreground_patrol(&p,1900800,false,None,&||true)?.submitted);}
    }
    assert_eq!(f.read(&min)?.trim(),"787200");
    assert!(e.handoff()?.is_empty());assert_eq!(f.read(MAX0)?,"1536000");
    Ok(())
}

#[test]
fn live_floor_recovery_below_previous_peak_can_recap_a_legal_opp()->io::Result<()> {
    let f=Fixture::cpu()?;let mut e=f.engine()?;e.foreground_context(1);
    let min=MAX0.replace("max_freq","min_freq");
    f.put(&min,"384000")?;f.put(MAX0,"384000")?;
    assert!(!e.apply_cpu(0,1900800)?.submitted);
    for v in [2227200,2227200,2112000,2112000]{
        f.put(MAX0,&v.to_string())?;assert!(!e.apply_cpu(0,1900800)?.submitted);
    }
    assert!(e.apply_cpu(0,1900800)?.submitted);
    assert!(e.handoff()?.is_empty());assert_eq!(f.read(MAX0)?.trim(),"2112000");
    assert_eq!(f.read(&min)?,"384000");Ok(())
}

#[test]
fn lower_racing_a_new_vendor_baseline_cancels_the_prepared_recap()->io::Result<()> {
    let f=Fixture::cpu()?;let mut e=f.engine()?;e.foreground_context(1);
    let p=e.topology()?.remove(0);
    assert!(e.foreground_patrol(&p,1900800,false,None,&||true)?.submitted);
    f.put(MAX0,"2227200")?;
    let calls=std::cell::Cell::new(0);
    let permit=||{calls.set(calls.get()+1);if calls.get()==2 {f.put(MAX0,"1536000").unwrap();}true};
    let out=e.foreground_patrol(&p,1900800,false,None,&permit)?;
    assert_eq!(calls.get(),2);assert!(!out.submitted);assert!(!e.has_cpu_record(0));
    assert!(e.handoff()?.is_empty());assert_eq!(f.read(MAX0)?,"1536000");Ok(())
}

#[test]
fn target_change_does_not_mistake_clock_or_boost_for_regular_max()->io::Result<()> {
    let f=Fixture::cpu()?;let mut e=f.engine()?;e.foreground_context(9);
    let p=e.topology()?.remove(1);
    f.put(MAX6,"2112000")?;
    f.put(&MAX6.replace("scaling_max","cpuinfo_cur"),"4608000")?;
    let o=e.foreground_patrol(&p,2112000,false,None,&||true)?;
    assert_eq!(o.status,Status::Matched);assert!(!o.submitted);assert_eq!(e.cpu_gate(6),"system_equal");
    assert!(!e.has_cpu_record(6));
    f.put(MAX6,"3398400")?;f.put(MIN6,"2112000")?;
    assert_eq!(e.foreground_patrol(&p,2112000,false,None,&||true)?.status,Status::Floor);
    f.put(MIN6,"883200")?;assert!(e.foreground_patrol(&p,2112000,false,None,&||true)?.submitted);
    assert!(e.handoff()?.is_empty());assert_eq!(f.read(MAX6)?.trim(),"3398400");Ok(())
}

#[test]
fn mtk_read_only_stack_power_and_conflicts()->io::Result<()> {
    let f=Fixture::new()?;
    let table="proc/gpufreqv2/stack_working_opp_table";
    let status="proc/gpufreqv2/gpufreq_status";
    let limit="proc/gpufreqv2/limit_table";
    let row="1 DEBUG 20 -1 -1 0 0\n";
    let text="[GPU   OPP] Index: 7, Freq: 999000, Volt: 3\n[STACK OPP] Index: 7, Freq: 546000, Volt: 3\n[PPM Ceiling] LimitIndex: 2, Limiter: 7, Priority: 5\n";
    f.put(table,"[00] freq: 1820000, volt: 5\n[02] freq: 1380000, volt: 4\n[07] freq: 546000, volt: 3\n")?;
    f.put(limit,row)?;f.put(status,text)?;
    let mut e=f.engine()?;
    let ui=e.gpu_ui("none")?.unwrap();
    assert_eq!((ui.limit_hz,ui.current_hz),(Some(1380000000),Some(546000000)));
    assert_eq!(ui.gpu.max_hz,None);assert_eq!(e.gpu()?.unwrap().max_hz,None);
    assert_eq!(e.apply_gpu(442000000)?.status,Status::Unsupported);
    assert_eq!(f.read(limit)?,row);assert!(!f.0.join(JOURNAL).exists());
    for bad in [text.replace("LimitIndex: 2","LimitIndex: 1"),text.replace("LimitIndex: 2","LimitIndex: -1"),
        text.replace("STACK OPP","GPU OPP"),format!("{text}[PPM Ceiling] LimitIndex: 0, Limiter: 0\n")] {
        f.put(status,&bad)?;assert_eq!(e.gpu_display()?.unwrap().1,None);
    }
    f.put(status,text)?;f.put(limit,&format!("{row}current_ceiling: 0\n"))?;
    assert_eq!(e.gpu_display()?.unwrap().1,None);
    f.put(limit,row)?;f.put(status,&text.replace("Freq: 546000","Freq: 546000000"))?;
    assert_eq!(e.gpu_ui("")?.unwrap().current_hz,Some(546000000));
    Ok(())
}

#[test]
fn generic_devfreq_name_is_verified_without_accepting_a_bus_or_stale_hint()->io::Result<()> {
    let f=Fixture::new()?;let e=f.engine()?;
    for name in ["gpu-ddr","gpu_bw","abc.memlat","gpu-busmon","devfreq2"] {
        let d=format!("sys/class/devfreq/{name}");
        for (k,v) in [("name","10000000.panthor"),("available_frequencies","200000000 500000000 800000000"),("max_freq","500000000"),("cur_freq","200000000")] {
            f.put(&format!("{d}/{k}"),v)?;
        }
        if name!="devfreq2" {assert!(e.gpu_observe(name).is_none());}
    }
    let v=e.gpu_observe("").unwrap();assert_eq!(v.hint,"devfreq2");assert_eq!(v.current_hz,Some(200000000));
    f.put("sys/class/devfreq/devfreq2/name","mfg-bus")?;assert!(e.gpu_observe("devfreq2").is_none());
    Ok(())
}
#[test]
fn kgsl_thermal_and_gmu_readbacks_do_not_change_the_control_axis()->io::Result<()> {
    let f=Fixture::new()?;
    for (k,v) in [("num_pwrlevels","4"),("gpu_available_frequencies","900000000 600000000 400000000 200000000"),("gpuclk","200000000"),("max_gpuclk","900000000"),("max_pwrlevel","0"),("thermal_pwrlevel","1"),("gmu/dcvs/aggregated_max_gpuclk","400000000")] {
        f.put(&format!("{KGSL}/{k}"),v)?;
    }
    let e=f.engine()?;let v=e.gpu_ui("")?.unwrap();assert_eq!(v.limit_hz,Some(400000000));assert_eq!(v.current_hz,Some(200000000));
    assert_eq!(v.gpu.max_hz,Some(900000000));
    f.put(&format!("{KGSL}/gmu/dcvs/aggregated_max_gpuclk"),"999")?;
    assert_eq!(e.gpu_ui("")?.unwrap().limit_hz,Some(600000000));
    assert!(!f.0.join(JOURNAL).exists());Ok(())
}

#[test]
fn dynamic_bound_step_cannot_bypass_an_external_cap_or_table_change()->io::Result<()>{
    let f=Fixture::cpu()?;let table=MAX0.replace("scaling_max_freq","scaling_available_frequencies");
    f.put(&table,"384000 787200 1555200 1785600 1996800 2112000 3628800")?;
    let mut e=f.engine()?;e.foreground_context(1);let p=e.topology()?.remove(0);
    assert!(!e.dynamic_step(&p,1996800,1785600,&||true)?.submitted);
    assert!(e.foreground_patrol(&p,1996800,false,None,&||true)?.submitted);
    assert!(!e.try_owned_step(0,1996800,1785600,&||true)?.submitted);
    assert!(!e.dynamic_step(&p,1996800,1555200,&||true)?.submitted);
    f.put(&table,"384000 787200 1555200 1785600 1900800 1996800 2112000 3628800")?;
    assert!(!e.dynamic_step(&p,1996800,1785600,&||true)?.submitted);
    f.put(&table,"384000 787200 1555200 1785600 1996800 2112000 3628800")?;
    let permit=std::cell::Cell::new(0);
    assert!(!e.dynamic_step(&p,1996800,1785600,&||{permit.set(permit.get()+1);permit.get()<3})?.submitted);
    assert_eq!(permit.get(),3);assert_eq!(f.read(MAX0)?.trim(),"1996800");
    assert!(e.dynamic_step(&p,1996800,1785600,&||true)?.submitted);
    assert!(e.withdraw_cpu(0,1785600,1996800)?);
    assert_eq!(f.read(MAX0)?.trim(),"1996800");
    assert!(e.dynamic_step(&p,1996800,1785600,&||true)?.submitted);
    f.put(MAX0,"1555200")?;e.withdraw_cpu(0,1785600,1996800)?;
    assert_eq!(f.read(MAX0)?.trim(),"1555200");assert!(e.handoff()?.is_empty());
    assert_eq!(f.read(MAX0)?.trim(),"1555200");Ok(())
}
