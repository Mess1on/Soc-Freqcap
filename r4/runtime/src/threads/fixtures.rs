// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0
//! 用临时 proc/sys 镜像驱动与设备相同的会话；只替换两处 affinity 系统调用。
use super::*;
use std::{
    cell::RefCell,
    collections::BTreeMap,
    sync::atomic::{AtomicUsize, Ordering},
};
thread_local! {
    static MASKS: RefCell<BTreeMap<i32,Mask>> = const { RefCell::new(BTreeMap::new()) };
    static WRITES: RefCell<Vec<(i32,Mask)>> = const { RefCell::new(Vec::new()) };
}
pub(super) fn affinity_get(tid: i32) -> io::Result<Option<Mask>> {
    MASKS.with(|m| Ok(m.borrow().get(&tid).copied()))
}
pub(super) fn affinity_set(tid: i32, mask: Mask) -> io::Result<bool> {
    WRITES.with(|w| w.borrow_mut().push((tid, mask)));
    external(tid, mask);
    Ok(true)
}
fn external(tid: i32, mask: Mask) {
    MASKS.with(|m| {
        m.borrow_mut().insert(tid, mask);
    });
}
fn writes() -> Vec<(i32, Mask)> {
    WRITES.with(|w| w.borrow().clone())
}
struct Rig {
    p: Paths,
    cfg: Config,
    input: Input,
    worker: Threads,
    gen: [u64; 9],
}
impl Drop for Rig {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.p.root);
    }
}
impl Rig {
    fn put(&self, path: &str, s: &str) {
        let d = self.p.root.join(path);
        fs::create_dir_all(d.parent().unwrap()).unwrap();
        fs::write(d, s).unwrap();
    }
    fn task(&self, tid: i32, name: &str, born: u64) {
        let dir = if tid == 500 {
            "proc/500".to_string()
        } else {
            format!("proc/500/task/{tid}")
        };
        let mut st = format!("{tid} ({name}) S");
        for i in 4..=44 {
            write!(st, " {}", if i == 22 { born } else { 0 }).unwrap();
        }
        self.put(&format!("{dir}/stat"), &st);
        self.put(
            &format!("{dir}/status"),
            "Tgid:\t500\nUid:\t10046 10046 10046 10046\n",
        );
        self.put(&format!("proc/500/task/{tid}/cpuset"), "/top-app");
        external(tid, 255);
    }
    fn new() -> Self {
        static N: AtomicUsize = AtomicUsize::new(0);
        let dir = std::env::temp_dir().join(format!(
            "sf-aff-{}-{}",
            std::process::id(),
            N.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&dir).unwrap();
        let p = Paths::at(&dir);
        fs::create_dir_all(&p.runtime).unwrap();
        let cfg = Config::parse(crate::config::Fields::parse(
            "STRATEGY=cap\nTHREAD_ALLOC=1\nR4_OPT_THREAD_ALLOC=1\nTHREAD_SCAN_SEC=2\n",
        ));
        let input = Input {
            screen: Some(true),
            confirmed: true,
            source: "window".into(),
            package: Some("dev.example".into()),
            ..Default::default()
        };
        let r = Self {
            p,
            cfg,
            input,
            worker: Threads::default(),
            gen: [1; 9],
        };
        WRITES.with(|w| w.borrow_mut().clear());
        MASKS.with(|m| m.borrow_mut().clear());
        r.put(
            "proc/sys/kernel/random/boot_id",
            "11111111-2222-3333-4444-555555555555",
        );
        r.put("sys/devices/system/cpu/online", "0-7");
        for (id, list, max) in [(0, "0-5", "3532800"), (6, "6-7", "4320000")] {
            let path = format!("sys/devices/system/cpu/cpufreq/policy{id}");
            r.put(&format!("{path}/related_cpus"), list);
            r.put(&format!("{path}/cpuinfo_max_freq"), max);
        }
        r.put("dev/cpuset/top-app/cgroup.procs", "500\n");
        r.put("dev/cpuset/top-app/effective_cpus", "0-7");
        r.put("proc/500/cmdline", "dev.example\0");
        r.task(500, "Profile Saver", 1);
        r.task(501, "Profile Saver", 2);
        r.task(502, "RenderThread", 3);
        r
    }
    fn tick(&mut self, now: i64) {
        self.input.now = now;
        self.worker
            .step(&self.p, &self.cfg, &self.input, false, self.gen, || true)
            .unwrap();
    }
    fn claim(&mut self) {
        self.tick(1000);
        self.tick(1350);
        assert!(writes().is_empty());
        self.tick(1700);
        assert_eq!(writes(), [(501, 63)]);
        assert!(self.p.runtime.join("affinity.saved").exists());
    }
}
#[test]
fn stable_affinity_no_repeat_then_exit_and_restore() {
    let mut r = Rig::new();
    r.claim();
    r.tick(2050);
    r.tick(2400);
    assert_eq!(writes().len(), 1);
    r.input.screen = Some(false);
    r.tick(2750);
    assert_eq!(writes(), [(501, 63), (501, 255)]);
    assert!(!r.p.runtime.join("affinity.saved").exists());
}
#[test]
fn external_owner_and_reused_tid_are_never_overwritten() {
    let mut r = Rig::new();
    r.claim();
    external(501, 255);
    r.tick(2100);
    for t in [3200, 3600, 4000, 6200, 6600, 7000] {
        r.tick(t);
    }
    assert_eq!(writes(), [(501, 63)]);
    let mut r = Rig::new();
    r.claim();
    r.task(501, "Profile Saver", 100);
    external(501, 63);
    r.input.camera = true;
    r.tick(2200);
    assert_eq!(writes(), [(501, 63)]);
}
#[test]
fn group_change_keeps_pending_until_full_restore() {
    let mut r = Rig::new();
    r.claim();
    r.put("dev/cpuset/top-app/effective_cpus", "0-5");
    r.tick(2050);
    assert!(r.worker.has_pending());
    assert_eq!(writes().len(), 1);
    r.put("dev/cpuset/top-app/effective_cpus", "0-7");
    r.tick(2400);
    assert!(!r.worker.has_pending());
    assert_eq!(writes(), [(501, 63), (501, 255)]);
}

#[test]
fn scan_resumes_after_budget_and_does_not_wrap_in_place() {
    let mut r = Rig::new();
    for tid in 510..660 {
        r.task(tid, "unknown", 22);
    }
    let root = r.p.root.join("proc/500/task");
    let tid = fs::read_dir(&root)
        .unwrap()
        .skip(128)
        .map(|e| {
            e.unwrap()
                .file_name()
                .to_string_lossy()
                .parse::<i32>()
                .unwrap()
        })
        .find(|&tid| tid >= 510)
        .unwrap();
    r.task(tid, "arch_disk_io_2", 22);
    r.tick(1000);
    assert!(!r.worker.candidates.iter().any(|c| c.tid == tid));
    r.tick(3000);
    assert!(r.worker.candidates.iter().any(|c| c.tid == tid));
    assert!(r.worker.scan.is_none());
}
#[test]
fn game_scheduler_handoff_does_not_change_task_affinity() {
    let mut r = Rig::new();
    r.put("data/adb/soc_freqcap/socfreq.conf", "STRATEGY=cap\nBOOT_FULL_S=0\nTHREAD_ALLOC=1\nR4_OPT_THREAD_ALLOC=1\nTHREAD_ALLOC_GAME=1\nR4_OPT_THREAD_ALLOC_GAME=1\nTHREAD_SCAN_SEC=2\n");
    r.put("data/adb/soc_freqcap/games.txt", "dev.game\n");
    r.task(540, "RHIThread", 25);
    let mut d = crate::daemon::Daemon::claim(&r.p).unwrap();
    let mut now = crate::mono_ms();
    for (pkg, expected) in [("dev.example", 63), ("dev.game", 255), ("dev.example", 63)] {
        r.put("proc/500/cmdline", &format!("{pkg}\0"));
        r.input.package = Some(pkg.into());
        for _ in 0..10 {
            now += 350;
            r.input.now = now;
            let valid = d.prepare(&r.p).is_some();
            let status = d.sampled(&r.p, &r.input, valid).unwrap();
            if pkg == "dev.game" {
                assert!(status.lines().any(|l| l == "state=game"));
                assert!(!r.p.runtime.join("affinity.saved").exists());
                assert_eq!(writes(), [(501, 63), (501, 255)]);
            }
        }
        assert_eq!(affinity_get(501).unwrap(), Some(expected));
    }
}
#[test]
fn changed_configuration_and_pressure_end_a_lease() {
    let mut r = Rig::new();
    r.claim();
    r.gen[1] += 1;
    r.tick(2050);
    assert_eq!(writes(), [(501, 63), (501, 255)]);
    let mut r = Rig::new();
    r.claim();
    r.input.sample.psi_pct = 16;
    r.tick(2050);
    assert_eq!(writes(), [(501, 63), (501, 255)]);
    let mut r = Rig::new();
    r.tick(1000);
    r.tick(1350);
    r.input.now = 1700;
    r.worker
        .step(&r.p, &r.cfg, &r.input, false, r.gen, || false)
        .unwrap();
    assert!(writes().is_empty());
    assert!(!r.p.runtime.join("affinity.saved").exists());
}
#[test]
fn counter_reset_source_switch_and_queue_spike_require_new_samples() {
    let mut r = Rig::new();
    for (ms, run, wait) in [
        (1000, 1, 1),
        (1350, 2, 2),
        (1700, 1, 3),
        (2050, 2, 4),
        (2400, 3, 5),
        (2750, 4, 100_000_000),
    ] {
        r.put("proc/500/task/501/schedstat", &format!("{run} {wait} 9"));
        r.tick(ms);
        if ms < 2400 {
            assert!(writes().is_empty());
        }
    }
    assert_eq!(writes(), [(501, 63), (501, 255)]);
    let mut r = Rig::new();
    r.tick(1000);
    r.tick(1350);
    r.put("proc/500/task/501/schedstat", "100 1 2");
    r.tick(1700);
    r.tick(2050);
    assert!(writes().is_empty());
    r.tick(2400);
    assert_eq!(writes(), [(501, 63)]);
    r.tick(4400);
    assert_eq!(writes().last(), Some(&(501, 255)));
}
#[test]
fn do_not_claim_restricted_or_protected_threads() {
    let mut r = Rig::new();
    external(501, 3);
    for t in [1000, 1400, 1800] {
        r.tick(t);
    }
    assert!(writes().is_empty());
    r.input.camera = true;
    assert_eq!(Threads::gate(&r.cfg, &r.input, false), Err("protected"));
    r.input.camera = false;
    r.input.source = "underlay".into();
    assert_eq!(Threads::gate(&r.cfg, &r.input, false), Err("foreground"));
    r.input.source = "window".into();
    r.input.confirmed = false;
    assert_eq!(Threads::gate(&r.cfg, &r.input, false), Err("foreground"));
    assert!(role("Job.Worker 8", true, 0, 1).is_none());
    assert!(role("Job.Worker 8", true, -1, 0).is_none());
    assert!(role("Job.Worker 8x", true, 0, 0).is_none());
}

impl Rig {
    fn rules(&mut self, raw: &str) {
        use std::os::unix::fs::PermissionsExt;
        self.put("data/adb/soc_freqcap/rules.tmp", raw);
        let tmp = self.p.data.join("rules.tmp");
        fs::set_permissions(&tmp, fs::Permissions::from_mode(0o600)).unwrap();
        fs::rename(tmp, self.p.data.join("thread_rules.conf")).unwrap();
        self.worker.refresh_rules(&self.p).unwrap();
    }
}
#[test]
fn app_default_exact_override_and_reload_restore() {
    let mut r = Rig::new();
    r.task(503, "Job.Worker 1", 4);
    r.task(504, "binder:500_1", 5);
    r.task(505, "AudioTrack", 6);
    r.task(506, "Existing", 7);
    external(506, 15);
    r.rules("dev.example|all|0-3\ndev.example|e:52656e646572546872656164|system\ndev.example|p:4a6f62|7\n");
    for now in [1000, 1350, 1700] {
        r.tick(now);
    }
    assert_eq!(affinity_get(500).unwrap(), Some(15));
    assert_eq!(affinity_get(501).unwrap(), Some(15));
    assert_eq!(affinity_get(502).unwrap(), Some(255));
    assert_eq!(affinity_get(503).unwrap(), Some(128));
    assert_eq!(affinity_get(504).unwrap(), Some(255));
    assert_eq!(affinity_get(505).unwrap(), Some(255));
    assert_eq!(affinity_get(506).unwrap(), Some(15));
    let mut status = String::new();
    r.worker.status(&mut status);
    assert!(status.contains("ta_custom=3\n") && status.contains("ta_active=3\n"));
    r.rules("");
    assert!(r.worker.owned.is_empty());
    for tid in [500, 501, 503] {
        assert_eq!(affinity_get(tid).unwrap(), Some(255));
    }
    assert_eq!(affinity_get(506).unwrap(), Some(15));
}
#[test]
fn custom_zones_respect_online_and_authority() {
    let mut r = Rig::new();
    r.put("sys/devices/system/cpu/present", "0-7");
    let raw = "dev.example|all|peak\n";
    let info = inspect(&r.p, raw.as_bytes()).unwrap();
    assert!(info.contains("peak=6-7\n") && info.contains("middle=-\n"));
    assert!(inspect(&r.p, b"dev.example|all|8\n").is_none());
    r.rules(raw);
    for now in [1000, 1350, 1700] {
        r.tick(now);
    }
    assert_eq!(affinity_get(500).unwrap(), Some(192));
    r.rules("broken\n");
    r.tick(2050);
    assert_eq!(r.worker.why, "rules");
    assert_eq!(affinity_get(500).unwrap(), Some(255));
    r.rules("dev.other|all|7\n");
    r.tick(2400);
    r.tick(2750);
    r.tick(3100);
    assert_eq!(affinity_get(500).unwrap(), Some(255));
    assert_eq!(affinity_get(501).unwrap(), Some(63));
    r.rules(raw);
    r.cfg = Config::parse(crate::config::Fields::parse(
        "STRATEGY=cap\nTHREAD_ALLOC=1\n",
    ));
    r.tick(3450);
    assert!(!r.worker.enabled && r.worker.owned.is_empty());
}
#[test]
fn changing_rules_between_scan_and_write_cancels_the_request() {
    let mut r = Rig::new();
    r.rules("dev.example|all|0-3\n");
    r.tick(1000);
    r.tick(1350);
    fs::remove_file(r.p.data.join("thread_rules.conf")).unwrap();
    r.tick(1700);
    assert!(writes().is_empty());
    assert!(!r.worker.has_pending());
}
