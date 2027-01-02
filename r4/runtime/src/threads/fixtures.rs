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
    static LOST: std::cell::Cell<Option<i32>> = const { std::cell::Cell::new(None) };
}
pub(super) fn affinity_get(tid: i32) -> io::Result<Option<Mask>> {
    MASKS.with(|m| Ok(m.borrow().get(&tid).copied()))
}
pub(super) fn affinity_set(tid: i32, mask: Mask) -> io::Result<bool> {
    WRITES.with(|w| w.borrow_mut().push((tid, mask)));
    if LOST.get() != Some(tid) {
        external(tid, mask);
    }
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
        LOST.set(None);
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
        r.put("data/system/packages.list", "dev.example 10046 0\n");
        r.task(500, "Profile Saver", 1);
        r.task(501, "Profile Saver", 2);
        r.task(502, "RenderThread", 3);
        r
    }
    fn tick(&mut self, now: i64) {
        self.input.now = now;
        self.worker.refresh_rules(&self.p).unwrap();
        self.worker
            .step(&self.p, &self.cfg, &self.input, self.gen, || true)
            .unwrap();
    }
    fn rules(&mut self, raw: &str) {
        use std::os::unix::fs::PermissionsExt;
        self.put("data/adb/soc_freqcap/rules.tmp", raw);
        let tmp = self.p.data.join("rules.tmp");
        fs::set_permissions(&tmp, fs::Permissions::from_mode(0o600)).unwrap();
        fs::rename(tmp, self.p.data.join("thread_rules.conf")).unwrap();
        self.worker.refresh_rules(&self.p).unwrap();
    }
    fn profile(&mut self, raw: &str) {
        self.put("data/adb/soc_freqcap/thread_profile.conf", raw);
        self.worker.refresh_rules(&self.p).unwrap();
    }
}
#[test]
fn static_immediate_even_under_pressure_and_without_focus() {
    let mut r = Rig::new();
    r.input.sample.psi_pct = 99;
    r.input.package = None;
    r.input.confirmed = false;
    r.input.screen = Some(false);
    r.profile("dev.example=low\n[6+2]\ndev.example{Render*}=7\n");
    r.tick(1000);
    assert_eq!(affinity_get(502).unwrap(), Some(128));
    assert_eq!(affinity_get(501).unwrap(), Some(63));
    let n = writes().len();
    r.tick(3000);
    assert_eq!(writes().len(), n);
    r.worker.release(&r.p).unwrap();
    assert!(!r.p.runtime.join("affinity.saved").exists());
    for i in 500..503 {
        assert_eq!(affinity_get(i).unwrap(), Some(255));
    }
}
#[test]
fn external_drift_repaired_and_original_preserved() {
    let mut r = Rig::new();
    r.rules("dev.example|all|3-5\n");
    external(501, 15);
    r.tick(1000);
    assert_eq!(affinity_get(501).unwrap(), Some(56));
    external(501, 255);
    r.tick(3000);
    assert_eq!(affinity_get(501).unwrap(), Some(56));
    r.rules("");
    assert_eq!(affinity_get(501).unwrap(), Some(15));
}
#[test]
fn registration_and_pid_reuse() {
    let mut r = Rig::new();
    r.rules("dev.example|all|0-2\n");
    r.put("data/system/packages.list", "dev.example 10099 0\n");
    r.tick(1000);
    assert!(writes().is_empty());
    r.put("data/system/packages.list", "dev.example 10046 0\n");
    r.tick(3000);
    assert_eq!(affinity_get(501).unwrap(), Some(7));
    r.task(501, "different", 500);
    external(501, 7);
    r.rules("");
    assert_eq!(affinity_get(501).unwrap(), Some(7));
}
#[test]
fn no_rules_no_automatic_fallback() {
    let mut r = Rig::new();
    r.rules("dev.other|all|7\n");
    r.tick(1000);
    r.tick(5000);
    assert!(writes().is_empty());
    assert_eq!(r.worker.candidates, 0);
    r.profile("dev.example{Render*}=peak\n");
    r.tick(6000);
    assert_eq!(writes(), [(502, 192)]);
    r.rules("dev.example|e:52656e646572546872656164|system\n");
    r.tick(7000);
    assert!(r.worker.owned.is_empty());
}
#[test]
fn foreground_background_and_clipped_group_restore() {
    let mut r = Rig::new();
    r.rules("dev.example|all|3-5\n");
    r.tick(1000);
    r.put("proc/500/task/502/cpuset", "/background");
    r.put("dev/cpuset/background/effective_cpus", "0-3");
    external(502, 15);
    r.input.package = Some("dev.other".into());
    r.tick(1300);
    assert_eq!(affinity_get(502).unwrap(), Some(8));
    assert_eq!(affinity_get(501).unwrap(), Some(56));
    r.put("dev/cpuset/background/effective_cpus", "0-7");
    r.tick(3400);
    assert_eq!(affinity_get(502).unwrap(), Some(56));
    r.worker.release(&r.p).unwrap();
    assert_eq!(affinity_get(502).unwrap(), Some(255));
}
#[test]
fn game_and_daily_switches_are_independent_across_processes() {
    let mut r = Rig::new();
    r.rules("dev.example|all|0-2\ndev.game|all|7\n");
    r.put(
        "data/system/packages.list",
        "dev.example 10046 0\ndev.game 10047 0\n",
    );
    r.put("proc/900/cmdline", "dev.game\0");
    r.put("proc/900/task/900/cpuset", "/top-app");
    r.put(
        "proc/900/status",
        "Tgid: 900\nUid: 10047 10047 10047 10047\n",
    );
    let st = fs::read_to_string(r.p.root.join("proc/500/stat"))
        .unwrap()
        .replacen("500 (", "900 (", 1);
    r.put("proc/900/stat", &st);
    external(900, 255);
    for (i, (daily, game)) in [(1, 0), (1, 1), (0, 1), (0, 0)].into_iter().enumerate() {
        r.cfg=Config::parse(crate::config::Fields::parse(&format!("STRATEGY=cap\nTHREAD_ALLOC={daily}\nR4_OPT_THREAD_ALLOC=1\nTHREAD_ALLOC_GAME={game}\nR4_OPT_THREAD_ALLOC_GAME=1\n")));
        r.cfg.games = vec![Box::<str>::from("dev.game")].into_boxed_slice();
        r.gen[0] += 1;
        r.tick(1000 + i as i64);
        assert_eq!(
            affinity_get(501).unwrap(),
            Some(if daily == 1 { 7 } else { 255 })
        );
        assert_eq!(
            affinity_get(900).unwrap(),
            Some(if game == 1 { 128 } else { 255 })
        );
    }
}
#[test]
fn explicit_exceptions_and_critical_threads() {
    let mut r = Rig::new();
    r.task(503, "Job.Worker 1", 4);
    r.task(504, "binder:500_1", 5);
    r.task(505, "AudioTrack", 6);
    r.rules("dev.example|all|0-3\ndev.example|e:52656e646572546872656164|system\ndev.example|p:4a6f62|7\n");
    r.tick(1000);
    for (id, m) in [
        (500, 15),
        (501, 15),
        (502, 255),
        (503, 128),
        (504, 255),
        (505, 255),
    ] {
        assert_eq!(affinity_get(id).unwrap(), Some(m));
    }
    let mut s = String::new();
    r.worker.status(&mut s);
    assert!(s.contains("ta_bind_api=1\n") && s.contains("ta_active=3\n"));
    r.rules("bad\n");
    r.tick(3000);
    assert_eq!(r.worker.why, "rules");
    assert!(r.worker.owned.is_empty());
}
#[test]
fn revoked_generation_must_not_apply() {
    let mut r = Rig::new();
    r.rules("dev.example|all|7\n");
    r.input.now = 1000;
    r.worker
        .step(&r.p, &r.cfg, &r.input, r.gen, || false)
        .unwrap();
    assert!(writes().is_empty());
    fs::remove_file(r.p.data.join("thread_rules.conf")).unwrap();
    r.worker
        .step(&r.p, &r.cfg, &r.input, r.gen, || true)
        .unwrap();
    assert!(writes().is_empty());
    assert!(!r.p.runtime.join("affinity.saved").exists());
}
#[test]
fn sweep_resumes_across_large_process_and_prunes_dead_threads() {
    let mut r = Rig::new();
    for i in 510..1060 {
        r.task(i, "worker", 12);
    }
    r.rules("dev.example|all|low\n");
    r.tick(1000);
    assert!(r.worker.owned.len() <= 512);
    r.tick(1400);
    assert_eq!(r.worker.owned.len(), 553);
    fs::remove_dir_all(r.p.root.join("proc/500/task/515")).unwrap();
    r.tick(3400);
    r.tick(3800);
    assert_eq!(r.worker.owned.len(), 552);
    r.worker.release(&r.p).unwrap();
    assert!(!r.worker.has_pending());
}
#[test]
fn delay_applies_once_per_process_not_on_focus_switch() {
    let mut r = Rig::new();
    r.cfg = Config::parse(crate::config::Fields::parse(
        "STRATEGY=cap\nTHREAD_ALLOC=1\nR4_OPT_THREAD_ALLOC=1\nTHREAD_DELAY_SEC=1\n",
    ));
    r.rules("dev.example|all|low\n");
    r.tick(1000);
    assert!(writes().is_empty());
    r.tick(2000);
    assert_eq!(writes().len(), 3);
    r.input.package = None;
    r.tick(3000);
    assert_eq!(writes().len(), 3);
    assert!(r.worker.reserve_game(&r.p, Some("dev.example")).unwrap());
    r.tick(3100);
    assert!(r.worker.reserve_game(&r.p, None).unwrap());
    r.tick(3200);
    assert_eq!(affinity_get(501).unwrap(), Some(63));
}
#[test]
fn clipped_restore_does_not_widen_outside_group() {
    let mut r = Rig::new();
    r.rules("dev.example|all|0-2\n");
    r.tick(1000);
    r.put("dev/cpuset/top-app/effective_cpus", "0-3");
    LOST.set(Some(501));
    r.worker.yield_tasks(&r.p).unwrap();
    assert!(writes()[3..].iter().all(|&(_, m)| m == 15));
    assert_eq!(affinity_get(502).unwrap(), Some(15));
    assert_eq!(r.worker.owned.len(), 1);
    assert!(r.worker.has_pending());
    LOST.set(None);
    r.put("dev/cpuset/top-app/effective_cpus", "0-7");
    r.worker.release(&r.p).unwrap();
    assert_eq!(affinity_get(501).unwrap(), Some(255));
    assert_eq!(affinity_get(502).unwrap(), Some(15));
    assert!(!r.worker.has_pending());
}
#[test]
fn system_and_empty_intersection_never_replace_a_thread() {
    let mut r = Rig::new();
    r.put("sys/devices/system/cpu/present", "0-7");
    r.put("dev/cpuset/top-app/effective_cpus", "0-3");
    r.profile("dev.example=low\n");
    r.rules("dev.example|all|7\n");
    r.tick(1000);
    assert!(writes().is_empty());
    assert!(inspect(&r.p, b"dev.example|all|8\n").is_none());
    let info = inspect(&r.p, b"dev.example|all|7\n").unwrap();
    assert!(info.contains("peak=6-7\n"));
}

fn game_rig(other_uid: u32) -> Rig {
    let mut r = Rig::new();
    r.cfg=Config::parse(crate::config::Fields::parse("STRATEGY=cap\nTHREAD_ALLOC=1\nR4_OPT_THREAD_ALLOC=1\nTHREAD_ALLOC_GAME=1\nR4_OPT_THREAD_ALLOC_GAME=1\n"));
    r.cfg.games = vec![Box::<str>::from("dev.example")].into_boxed_slice();
    r.put("data/system/packages.list", &format!("dev.example 10046 0\ndev.other {other_uid} 0\n"));
    for (pid,pkg,uid) in [(600,"dev.example:game",10046),(700,"dev.other",other_uid)] {
        r.put(&format!("proc/{pid}/cmdline"), &format!("{pkg}\0"));
        r.put(&format!("proc/{pid}/task/{pid}/cpuset"), "/top-app");
        r.put(&format!("proc/{pid}/status"), &format!("Tgid: {pid}\nUid: {uid} {uid} {uid} {uid}\n"));
        let st=fs::read_to_string(r.p.root.join("proc/500/stat")).unwrap().replacen("500 (",&format!("{pid} ("),1);
        r.put(&format!("proc/{pid}/stat"), &st);
        external(pid,255);
    }
    r.profile("dev.example{Render*}=peak\n[6+2]\ndev.example:game=7\ndev.other=0-2\n");
    r.tick(1000);
    r
}

#[test]
fn game_reservation_only_yields_matching_threads_and_invalidates_scans() {
    let mut r = game_rig(10047);
    let masks=||[502,600,700].map(|id|affinity_get(id).unwrap().unwrap());
    assert_eq!(masks(),[192,128,7]);
    let count=writes().len();
    assert!(r.worker.reserve_game(&r.p, Some("dev.example")).unwrap());
    r.tick(1100);
    assert_eq!(masks(),[255,255,7]);
    assert!(r.worker.reserve_game(&r.p, None).unwrap());
    r.tick(1200);
    assert_eq!(masks(),[192,128,7]);
    assert!(!writes()[count..].iter().any(|&(id,_)|id==700));
}

#[test]
fn only_proven_unrelated_pending_can_coexist_with_game_control() {
    for uid in [10046, 10047] {
        let mut r = game_rig(uid);
        LOST.set(Some(700));
        assert!(!r.worker.reserve_game(&r.p, Some("dev.other")).unwrap());
        let split = writes().len();
        assert!(r.worker.reserve_game(&r.p, Some("dev.example")).unwrap());
        assert!(!writes()[split..].iter().any(|&(tid, _)| tid == 700));
        r.tick(1200);
        assert_eq!([502, 600, 700].map(|id| affinity_get(id).unwrap().unwrap()), [255, 255, 7]);
        assert!(r.worker.has_pending());
        assert!(r.worker.confirm_game_clear(&r.p, "dev.example"));
        let mut status = String::new();
        r.worker.status(&mut status);
        assert!(status.contains("ta_pending=1\n"));
        assert!(status.contains("ta_game_clear=dev.example\n"));
        for cmd in ["", "invalid command", "dev.example:worker\0"] {
            r.put("proc/700/cmdline", cmd);
            assert!(!r.worker.confirm_game_clear(&r.p, "dev.example"));
            assert!(!r.worker.reserve_game(&r.p, Some("dev.example")).unwrap());
            status.clear();
            r.worker.status(&mut status);
            assert!(!status.contains("ta_game_clear=dev.example\n"));
        }
        assert!(r.worker.release(&r.p).is_err());
        LOST.set(None);
        r.worker.release(&r.p).unwrap();
        assert_eq!(affinity_get(700).unwrap(), Some(255));
    }
}

#[test]
fn unresolved_child_blocks_the_game_until_readback() {
    let mut r = game_rig(10047);
    LOST.set(Some(600));
    assert!(!r.worker.reserve_game(&r.p, Some("dev.example")).unwrap());
    r.tick(1200);
    assert_eq!(affinity_get(502).unwrap(), Some(255));
    assert_eq!(affinity_get(700).unwrap(), Some(7));
    LOST.set(None);
    assert!(r.worker.reserve_game(&r.p, Some("dev.example")).unwrap());
    assert_eq!(affinity_get(600).unwrap(), Some(255));
    r.worker.release(&r.p).unwrap();
}

#[test]
fn registry_change_revokes_queued_writes_even_at_same_length() {
    let mut r = Rig::new();
    r.rules("dev.example|all|low\n");
    r.input.now = 1000;
    let count = std::cell::Cell::new(0);
    let list = r.p.root.join("data/system/packages.list");
    let replacement = list.with_extension("new");
    fs::write(&replacement, "dev.example 10047 0\n").unwrap();
    r.worker
        .step(&r.p, &r.cfg, &r.input, r.gen, || {
            count.set(count.get() + 1);
            if count.get() == 3 {
                fs::rename(&replacement, &list).unwrap();
            }
            true
        })
        .unwrap();
    assert!(writes().is_empty());
    assert!(!r.p.runtime.join("affinity.saved").exists());
    r.tick(3000);
    assert!(writes().is_empty());
    r.put("data/system/packages.list", "dev.example 10046 0\n");
    r.tick(5000);
    assert_eq!(r.worker.owned.len(), 3);
}

#[test]
fn background_progress_survives_focus_changes_and_sweep_is_not_a_death_notice() {
    let mut r = Rig::new();
    for tid in 503..1524 {
        r.task(tid, "worker", 12);
    }
    r.put("data/system/packages.list", "dev.example 10046 0\ndev.second 10046 0\n");
    r.put("proc/2000/cmdline", "dev.second\0");
    r.put("proc/2000/task/2000/cpuset", "/top-app");
    r.put("proc/2000/status", "Tgid: 2000\nUid: 10046 10046 10046 10046\n");
    let st = fs::read_to_string(r.p.root.join("proc/500/stat")).unwrap();
    r.put("proc/2000/stat", &st.replacen("500 (", "2000 (", 1));
    external(2000, 255);
    r.rules("dev.example|all|low\ndev.second|all|7\n");
    r.tick(1000);
    assert!(!r.worker.pass.queue.is_empty());
    assert_eq!(affinity_get(2000).unwrap(), Some(255));
    r.input.package = Some("dev.unrelated".into());
    r.tick(1400);
    r.input.package = Some("dev.example".into());
    r.tick(1800);
    assert_eq!(r.worker.owned.len(), 1025);
    assert_eq!(affinity_get(2000).unwrap(), Some(128));
    r.tick(4000);
    assert!(!r.worker.pass.queue.is_empty());
    assert_eq!(r.worker.owned.len(), 1025);
    assert_eq!(affinity_get(2000).unwrap(), Some(128));
    r.rules("dev.second|all|7\n");
    assert!(r.worker.pass.queue.is_empty());
    r.tick(4400);
    assert_eq!(r.worker.owned.len(), 1);
    assert_eq!(affinity_get(2000).unwrap(), Some(128));
    r.gen[0] += 1;
    r.cfg = Config::parse(crate::config::Fields::parse("THREAD_ALLOC=0\n"));
    r.tick(4800);
    assert_eq!(affinity_get(2000).unwrap(), Some(255));
}

#[test]
fn online_change_invalidates_an_unfinished_sweep() {
    let mut r = Rig::new();
    for tid in 503..1015 {
        r.task(tid, "worker", 12);
    }
    r.rules("dev.example|all|7\n");
    r.tick(1000);
    assert!(!r.worker.pass.queue.is_empty());
    let split = writes().len();
    r.put("sys/devices/system/cpu/online", "0-6");
    r.tick(1400);
    assert_eq!(r.worker.plan.unwrap().online, 127);
    assert!(!writes()[split..].iter().any(|&(_, mask)| mask == 128));
    r.put("sys/devices/system/cpu/online", "0-7");
    r.worker.release(&r.p).unwrap();
}

#[test]
fn pending_survives_interrupted_restore_without_republishing_or_reclaiming() {
    use std::os::unix::fs::MetadataExt;
    let mut r = Rig::new();
    r.rules("dev.example|all|0-2\n");
    r.tick(1000);
    let saved = r.p.runtime.join("affinity.saved");
    let before = fs::read(&saved).unwrap();
    let rows = journal::decode(&before, "11111111-2222-3333-4444-555555555555").unwrap();
    assert!(rows.iter().all(|row| row.pending));
    // Replay the real decoder with simulated task state. Never relax load()'s
    // production-only path check or use the running system's journal.
    r.worker.owned = rows.into_iter().map(|row| (row.tid, row)).collect();
    r.worker.dirty = true;
    LOST.set(Some(501));
    external(502, 31);
    assert!(!r.worker.reserve_game(&r.p, Some("dev.example")).unwrap());
    assert_eq!(affinity_get(502).unwrap(), Some(31));
    assert_eq!(r.worker.owned.len(), 1);
    let file = fs::File::open(&saved).unwrap();
    let inode = file.metadata().unwrap().ino();
    assert!(fs::read_to_string(&saved).unwrap().ends_with(" pending\n"));
    assert!(!r.worker.reserve_game(&r.p, Some("dev.example")).unwrap());
    assert_eq!(saved.metadata().unwrap().ino(), inode);
    let start = writes().len();
    r.tick(1200);
    assert!(r.worker.has_pending());
    assert!(writes()[start..].iter().all(|&q| q == (501, 255)));
    assert_eq!(saved.metadata().unwrap().ino(), inode);
    LOST.set(None);
    r.tick(1400);
    assert!(!r.worker.has_pending());
    assert!(!saved.exists());
    assert_eq!(affinity_get(501).unwrap(), Some(255));
    assert!(r.worker.reserve_game(&r.p, Some("dev.example")).unwrap());
    assert!(r.worker.reserve_game(&r.p, Some("dev.other")).unwrap());
    r.tick(1500);
    assert_eq!(affinity_get(501).unwrap(), Some(7));
}

#[test]
fn old_process_and_nested_task_ids_cannot_be_restored_after_reuse() {
    let mut r = Rig::new();
    r.rules("dev.example|all|0-2\n");
    r.tick(1000);
    let split = writes().len();
    r.task(500, "new leader", 85);
    external(500, 7);
    r.worker.release(&r.p).unwrap();
    assert_eq!(writes().len(), split);
    assert!(r.worker.owned.is_empty());
}

#[test]
fn unresolved_return_is_not_rebound_when_a_rule_changes() {
    let mut r = Rig::new();
    r.rules("dev.example|all|0-2\n");
    r.tick(1000);
    LOST.set(Some(501));
    r.rules("dev.example|all|7\n");
    let split = writes().len();
    r.tick(1200);
    let calls = writes();
    assert_eq!(calls[split], (501, 255));
    assert!(!calls[split..].contains(&(501, 128)));
    assert_eq!(affinity_get(502).unwrap(), Some(128));
    assert!(r.worker.has_pending());
    LOST.set(None);
    r.tick(1300);
    assert_eq!(affinity_get(501).unwrap(), Some(255));
    assert!(!r.worker.has_pending());
    r.tick(3400);
    assert_eq!(affinity_get(501).unwrap(), Some(128));
}

#[test]
fn failed_intent_publication_never_calls_affinity_set() {
    let mut r = Rig::new();
    r.rules("dev.example|all|0-2\n");
    fs::create_dir(r.p.runtime.join("affinity.saved")).unwrap();
    assert!(r.worker.step(&r.p, &r.cfg, &r.input, r.gen, || true).is_err());
    assert!(writes().is_empty());
    assert!(r.worker.owned.is_empty());
}

#[test]
fn background_retry_rotates_past_blocked_tasks_but_release_drains_all() {
    let mut r = Rig::new();
    for tid in 503..(501 + RETRY_BATCH as i32 * 2) {
        r.task(tid, "worker", 12);
    }
    r.rules("dev.example|all|low\n");
    r.tick(1000);
    let n = r.worker.owned.len();
    assert_eq!(n, RETRY_BATCH * 2 + 1);
    r.put("dev/cpuset/top-app/effective_cpus", "unknown");
    assert!(r.worker.release(&r.p).is_err());
    assert!(r.worker.owned.values().all(|r| r.pending));
    r.tick(1100);
    r.put("dev/cpuset/top-app/effective_cpus", "0-7");
    let split = writes().len();
    r.tick(1200);
    assert_eq!(writes().len() - split, RETRY_BATCH);
    assert_eq!(r.worker.owned.len(), n - RETRY_BATCH);
    assert_eq!(affinity_get(500).unwrap(), Some(63));
    assert_eq!(affinity_get(500 + RETRY_BATCH as i32).unwrap(), Some(255));
    r.worker.release(&r.p).unwrap();
    assert_eq!(writes().len() - split, n);
    assert!(!r.p.runtime.join("affinity.saved").exists());
}

#[test]
fn stale_leader_hint_cannot_authorize_a_restore_write() {
    let mut r = Rig::new();
    r.rules("dev.example|all|low\n");
    r.tick(1000);
    let mut hint = LeaderHint::default();
    r.worker.restore_one(&r.p, 501, &mut hint).unwrap();
    r.task(500, "new leader", 90);
    let split = writes().len();
    r.worker.restore_one(&r.p, 502, &mut hint).unwrap();
    assert_eq!(writes().len(), split);
    assert!(r.worker.has_pending());
    r.worker.release(&r.p).unwrap();
    assert_eq!(writes().len(), split);
    let path = r.p.root.join("proc/500/cmdline");
    assert_eq!(text(&path, 12).unwrap(), b"dev.example\0");
    assert!(text(&path, 11).is_err());
}

#[test]
fn new_unattributed_return_invalidates_the_frozen_game_receipt() {
    let mut r = game_rig(10047);
    assert!(r.worker.reserve_game(&r.p, Some("dev.example")).unwrap());
    LOST.set(Some(700));
    r.worker.yield_tasks(&r.p).unwrap();
    assert!(r.worker.has_pending());
    fs::remove_file(r.p.root.join("proc/700/cmdline")).unwrap();
    let split = writes().len();
    assert!(!r.worker.confirm_game_clear(&r.p, "dev.example"));
    assert_eq!(writes().len(), split);
    let mut status = String::new();
    r.worker.status(&mut status);
    assert!(!status.contains("ta_game_clear="));
    LOST.set(None);
    r.worker.release(&r.p).unwrap();
}

#[test]
fn negative_registry_restores_and_unrelated_focus_keeps_the_scheduled_scan(){
    let mut r=Rig::new();
    r.rules("dev.example|all|0-2\n");r.tick(1000);assert!(!r.worker.owned.is_empty());
    r.put("data/system/packages.list","dev.other 10049 0\n");r.tick(3000);
    assert!(r.worker.owned.is_empty());assert_eq!(affinity_get(501).unwrap(),Some(255));
    let deadline=r.worker.next_scan;assert!(deadline>=5000);
    r.input.package=Some("dev.unrelated".into());r.tick(3400);assert_eq!(r.worker.next_scan,deadline);
    r.put("data/system/packages.list","dev.example 10046 0\n");
    r.input.package=Some("dev.example".into());r.tick(3750);
    assert_eq!(affinity_get(501).unwrap(),Some(7));
    r.worker.release(&r.p).unwrap();
}
#[test]
fn nonmatching_command_scratch_does_not_leak_a_prior_match(){
    let mut r=Rig::new();r.rules("dev.example|all|0-2\n");
    for bad in ["dev.ex", "", "dev.example:unlisted", &format!("dev.example\0{}","x".repeat(4097))] {
        r.put("proc/500/cmdline",bad);r.worker.next_scan=0;r.tick(1000);assert!(r.worker.owned.is_empty());
    }
    r.put("proc/500/cmdline","dev.example\0ok");r.worker.next_scan=0;r.tick(1500);
    assert_eq!(affinity_get(501).unwrap(),Some(7));r.worker.release(&r.p).unwrap();
}

#[test]
fn negative_uid_hints_never_select_root_or_a_shared_target(){
    let ids=BTreeSet::from([10046,10123]);
    for uid in [0,1000,10046,10123,110046]{assert!(!unrelated_uid(uid,&ids));}
    assert!(unrelated_uid(10047,&ids));
}
#[test]
fn unmatched_workers_skip_affinity_but_still_restore(){
    let mut r=Rig::new();r.rules("dev.example|all|0-3\n");r.tick(1000);
    assert_eq!(r.worker.owned.len(),3);
    r.rules("dev.example|all|system\ndev.example|e:52656e646572546872656164|low\n");
    r.tick(3500);assert_eq!(r.worker.owned.len(),1);assert!(r.worker.owned.contains_key(&502));
    assert_eq!(affinity_get(501).unwrap(),Some(255));
    r.put("proc/500/task/502/status","Tgid: 500\nUid: 10048 10048 10048 10048\n");
    let n=writes().len();r.tick(6000);assert_eq!(writes().len(),n);
}
