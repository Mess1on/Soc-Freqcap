// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0
use super::*;
use std::cell::Cell;
use std::os::unix::fs::symlink;

struct Lab(Paths);
impl Lab {
    fn new() -> Self {
        let path = std::env::temp_dir().join(format!(
            "sfc-tx-{}-{}",
            std::process::id(),
            SEQ.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&path).unwrap();
        let p = Paths::at(&path);
        fs::create_dir_all(&p.data).unwrap();
        fs::set_permissions(&p.data, Permissions::from_mode(0o700)).unwrap();
        fs::write(
            p.config(),
            "# untouched\nSTRATEGY=cap\nGPU_PCT=41\n GPU_PCT=43\n\n",
        )
        .unwrap();
        Self(p)
    }
}
static SEQ: AtomicU64 = AtomicU64::new(0);
impl Drop for Lab {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.0.root).unwrap();
    }
}
fn unchanged(p: &Paths, before: &[u8]) {
    assert_eq!(fs::read(p.config()).unwrap(), before);
    assert_eq!(fs::read_dir(&p.data).unwrap().count(), 1);
}

#[test]
fn sleep_requires_the_exact_authorized_edit() {
    let mut old = Snapshot {
        token: "present".into(),
        bytes: b"enable=1\nwhite=demo.app\n".to_vec(),
    };
    let linked = b"enable=1\nwhite=demo.app\nsleep_caps=auto\n";
    assert!(!sleep_change(&old, linked, &[]));
    assert!(!sleep_change(&old, linked, &["add", "demo.chat"]));
    assert!(!sleep_change(&old, linked, &["enable", "1"]));
    assert!(sleep_change(&old, linked, &["caps", "auto"]));
    assert!(sleep_change(&old, b"enable=1\n", &["del", "demo.app"]));
    old.bytes = b"enable=1\nsleep_caps=broken\n".to_vec();
    assert!(!sleep_change(&old, b"enable=1\nsleep_caps=auto\n", &["seed", ""]));
    old.token = "absent".into();
    old.bytes.clear();
    assert!(sleep_change(
        &old,
        b"# default\nenable=1\nsleep_caps=auto\n",
        &["init", ""]
    ));
    assert!(!sleep_change(&old, linked, &["enable", "0"]));
    assert!(!sleep_change(&old, linked, &["caps", "auto"]));
}

#[test]
fn all_or_none_duplicate_repair_import_and_locked_sync() {
    let Lab(ref p) = Lab::new();
    let before = fs::read(p.config()).unwrap();
    let call = |args: &[&str]| conf(p, args, || Ok(()));
    assert!(call(&["conf_set_many", "GPU_PCT=36", "TH_HIGH=0"]).is_err());
    assert!(call(&["conf_import_many", "THREAD_ALLOC=1", "R4_OPT_THREAD_ALLOC=1"]).is_err());
    assert!(call(&["conf_set_many", "FAS_ENABLED=0", "FAS_ENABLED=1"]).is_err());
    assert_eq!(
        call(&["conf_import_many", "DEEP_SLEEP_FREQ=1"]).unwrap(),
        "OK 0\n"
    );
    unchanged(p, &before);
    assert_eq!(call(&["conf_set", "GPU_PCT", "42"]).unwrap(), "OK GPU_PCT=42\n");
    assert_eq!(
        fs::read_to_string(p.config()).unwrap(),
        "# untouched\nSTRATEGY=cap\n\nGPU_PCT=42\n"
    );
    let imported = call(&[
        "conf_import_many",
        "FAS_ENABLED=1",
        "FAS_OBSERVE=0",
        "THREAD_ALLOC=1",
        "THREAD_ALLOC_GAME=1",
        "DEEP_SLEEP_FREQ=1",
    ])
    .unwrap();
    assert_eq!(imported, "OK 4\n");
    let raw = fs::read_to_string(p.config()).unwrap();
    for k in ["FAS_OBSERVE", "THREAD_ALLOC", "THREAD_ALLOC_GAME"] {
        assert!(raw.contains(&format!("R4_OPT_{k}=0\n")));
    }
    assert!(!raw.contains("DEEP_SLEEP_FREQ"));
    let out = call(&["conf_sync"]).unwrap();
    for k in ["FAS_OBSERVE=1", "THREAD_ALLOC=0", "THREAD_ALLOC_GAME=0"] {
        assert!(out.lines().any(|v| v == k));
    }
    unchanged(p, raw.as_bytes());
    assert!(execute(p, &["conf", "conf_set", "GPU_PCT", "75"], io::empty()).is_err());
    unchanged(p, raw.as_bytes());
}

#[test]
fn private_public_modes_and_stale_stamp() {
    let Lab(ref p) = Lab::new();
    for kind in [Kind::Config, Kind::Fas, Kind::Profile, Kind::Rules, Kind::Sleep] {
        let target = Target::new(p, kind).unwrap();
        let old = target.load().unwrap();
        target.publish(&old, Some(b"test\n"), || Ok(())).unwrap();
        assert_eq!(target.path.metadata().unwrap().mode() & 0o777, kind.spec().2);
        let new = target.load().unwrap();
        assert_ne!(old, new);
        assert_eq!(target.publish(&old, Some(b"oops"), || Ok(())).unwrap_err().0, 8);
        assert_eq!(target.load().unwrap(), new);
        if kind == Kind::Profile {
            target.publish(&new, None, || Ok(())).unwrap();
            assert_eq!(target.load().unwrap().token, "absent");
        }
    }
}

#[test]
fn swapped_target_ambiguous_commit_and_lock_loss_are_not_replayed() {
    let Lab(ref p) = Lab::new();
    let target = Target::new(p, Kind::Config).unwrap();
    let old = target.load().unwrap();
    assert_eq!(
        target
            .publish(&old, Some(b"candidate"), || Err(invalid()))
            .unwrap_err()
            .0,
        8
    );
    unchanged(p, &old.bytes);
    assert_eq!(
        target
            .publish(&old, Some(b"candidate"), || fs::write(p.config(), b"other"))
            .unwrap_err()
            .0,
        8
    );
    unchanged(p, b"other");
    let old = target.load().unwrap();
    let once = Cell::new(false);
    let r = target.publish(&old, Some(b"candidate"), || {
        if once.replace(true) {
            fs::write(p.config(), b"newer")?;
        }
        Ok(())
    });
    assert_eq!(r.unwrap_err(), error(6, "VERIFY"));
    unchanged(p, b"newer");
}

#[test]
fn interrupted_publication_keeps_one_complete_generation() {
    use std::panic::{catch_unwind, AssertUnwindSafe};
    for cutoff in [1, 2] {
        let Lab(ref p) = Lab::new();
        let t = Target::new(p, Kind::Config).unwrap();
        let old = t.load().unwrap();
        let n = Cell::new(0);
        let body = b"STRATEGY=cap\nGPU_PCT=46\n";
        assert!(catch_unwind(AssertUnwindSafe(|| {
            let _ = t.publish(&old, Some(body), || {
                n.set(n.get() + 1);
                if n.get() == cutoff {
                    panic!("injected interruption");
                }
                Ok(())
            });
        }))
        .is_err());
        unchanged(p, if cutoff == 1 { &old.bytes } else { body });
    }
}

#[test]
fn foreign_staging_file_is_not_published_or_unlinked() {
    let Lab(ref p) = Lab::new();
    let t = Target::new(p, Kind::Config).unwrap();
    let old = t.load().unwrap();
    let result = t.publish(&old, Some(b"new"), || {
        let scratch = fs::read_dir(&p.data)?
            .filter_map(Result::ok)
            .find(|x| x.file_name().to_string_lossy().starts_with(".soc-tx."))
            .unwrap()
            .path();
        fs::remove_file(&scratch)?;
        fs::write(scratch, b"foreign")
    });
    assert_eq!(result, Err(error(5, "WRITE")));
    assert_eq!(t.load().unwrap(), old);
    assert_eq!(fs::read_dir(&p.data).unwrap().count(), 2);
}

#[test]
fn reject_links_insecure_modes_and_overflow() {
    let Lab(ref p) = Lab::new();
    let target = Target::new(p, Kind::Config).unwrap();
    let old = target.load().unwrap();
    assert_eq!(
        target
            .publish(&old, Some(&vec![0; LIMIT + 1]), || Ok(()))
            .unwrap_err()
            .0,
        5
    );
    unchanged(p, &old.bytes);
    let alias = p.data.join("alias");
    fs::hard_link(p.config(), &alias).unwrap();
    assert!(target.load().is_err());
    fs::remove_file(p.config()).unwrap();
    symlink(&alias, p.config()).unwrap();
    assert!(target.load().is_err());
    fs::remove_file(p.config()).unwrap();
    fs::rename(alias, p.config()).unwrap();
    fs::set_permissions(p.config(), Permissions::from_mode(0o666)).unwrap();
    assert!(target.load().is_err());
    fs::set_permissions(&p.data, Permissions::from_mode(0o777)).unwrap();
    assert!(Target::new(p, Kind::Config).is_err());
}
