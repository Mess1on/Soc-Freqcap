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

#[test]
fn list_edits_are_scoped_and_reject_stale_or_untrusted_files() {
    let Lab(ref p) = Lab::new();
    let edit = |args: &[&str]| lists::edit(p, args, true, || Ok(()));
    let modes = p.data.join("app_modes.conf");
    let games = p.data.join("games.txt");
    let cats = p.data.join("app_categories.conf");
    assert_eq!(edit(&["games_del", "a.b"]), Err(error(4, "NO_LIST")));
    assert_eq!(edit(&["modes_del", "a.b"]), Err(error(4, "NO_MODES")));
    for bad in ["", "65/", "0:12", ":", " 12", "12#x", "12\n", "FoO", "55/66/77", "101"] {
        assert_eq!(edit(&["modes_set", "a.b", bad]), Err(error(1, "BAD_MODE")));
    }
    assert_eq!(edit(&["games_add", "a..b"]), Err(error(1, "BAD_PKG")));
    assert!(!modes.exists() && !games.exists() && !cats.exists());
    fs::write(&games, b"keep.game\r\na.b").unwrap();
    assert_eq!(edit(&["games_add", "a.b"]).unwrap(), "DUP a.b\n");
    for v in ["FULL", "KEEP", "SOFF", "25", ":55", "65:", "65/55:44"] {
        assert_eq!(edit(&["modes_set", "a.b", v]).unwrap(), format!("OK a.b={}\n", v.to_ascii_lowercase()));
    }
    assert_eq!(fs::read(&games).unwrap(), b"keep.game\r\na.b");
    assert!(!cats.exists());
    let change = ["modes_del", "a.b"];
    assert_eq!(lists::edit(p, &change, true, || {
        fs::write(&modes, "a.b=keep\n")
    }), Err(error(8, "STALE")));
    assert_eq!(fs::read(&modes).unwrap(), b"a.b=keep\n");
    symlink(&modes, &cats).unwrap();
    assert_eq!(edit(&["cat_init"]), Err(error(5, "WRITE")));
    symlink("missing", p.data.join(".scene.pending")).unwrap();
    assert_eq!(edit(&change), Err(error(5, "RECOVERY")));
    assert_eq!(fs::read(&modes).unwrap(), b"a.b=keep\n");
}

#[test]
fn list_limits_and_balanced_category_defaults() {
    let Lab(ref p) = Lab::new();
    let edit = |args: &[&str]| lists::edit(p, args, true, || Ok(()));
    let cats = p.data.join("app_categories.conf");
    let defs = p.data.join("defaults");
    fs::create_dir(&defs).unwrap();
    fs::write(defs.join("app_categories.conf"), "# note\n video_cpu =44\nvideo=demo.a\nnews_cpu_mid2=30\n").unwrap();
    fs::write(defs.join("app_categories_bal.conf"), "video_cpu=72\n").unwrap();
    assert_eq!(edit(&["cat_set_many", "video", "23", "70", "101"]), Err(error(1, "RANGE")));
    assert!(!cats.exists());
    assert_eq!(edit(&["cat_init"]).unwrap(), "");
    assert_eq!(fs::read(&cats).unwrap(), b"# note\nvideo=demo.a\n");
    assert_eq!(edit(&["cat_set", "video", "cpu_mid2", "35"]).unwrap(), "OK video_cpu_mid2=35\n");
    assert_eq!(edit(&["cat_move", "demo.a", "news"]).unwrap(), "OK demo.a=news\n");
    assert_eq!(fs::read(&cats).unwrap(), b"# note\nvideo_cpu_mid2=35\nnews=demo.a\n");
    for (file, row, args) in [
        ("games.txt", "", vec!["games_add", "demo.extra"]),
        ("app_modes.conf", "=keep", vec!["modes_set", "demo.extra", "65"]),
        ("app_categories.conf", "", vec!["cat_move", "demo.extra", "news"]),
    ] {
        let prefix = if file == "app_categories.conf" { "video=" } else { "" };
        let raw = (0..512).map(|i| format!("{prefix}example.app{i}{row}\n")).collect::<String>();
        let path = p.data.join(file);
        fs::write(&path, &raw).unwrap();
        assert_eq!(edit(&args), Err(error(8, "LIMIT")));
        assert_eq!(fs::read_to_string(path).unwrap(), raw);
    }
}

#[test]
fn kin_commit_rechecks_the_frame_hardware_and_generation() {
    let lab=Lab::new();
    let p=&lab.0;
    for d in [p.root.join("proc/self"),p.root.join("proc/42"),p.runtime.clone()] {
        fs::create_dir_all(d).unwrap();
    }
    fs::write(p.lock(),"42\n").unwrap();
    fs::write(p.root.join("proc/42/comm"),"socfreqd\n").unwrap();
    fs::write(p.root.join("proc/42/exe"),"fixture").unwrap();
    fs::hard_link(p.root.join("proc/42/exe"),p.root.join("proc/self/exe")).unwrap();
    let id=crate::config::Config::identity(p);
    let loaded=crate::config::kin_stamp(id,false);
    let probe=format!("cap 42 {loaded}");
    let hw=ai_probe::snapshot(p,true).unwrap();
    let frame=format!("pid=42\nstrat=0\nscreen=on\nstate=normal\nkin_protocol=3\nkin_loaded={loaded}\nkin_overlay=0\nkin_external=0\nkin_fresh=1\nkin_tune_axes=1\nlearn_gen=7\ntelemetry_ms=0\nhandoff_pending=0\ngpu_result=matched\n");
    let token="a".repeat(64);
    let call=|ticket:&str,plan:bool,hardware:&str,body:&str| ai::edit(p,&[ticket,"cap",&token,"7",&probe,hardware,"gpu","AI_CAP_GPU_PCT=41:45"],plan,body.as_bytes(),||Ok(()));
    let before=fs::read(p.config()).unwrap();
    let hw=hw.trim_end();
    let ticket=call("-",true,hw,"").unwrap();
    for bad in [frame.replace("normal","game"),frame.replace("learn_gen=7","learn_gen=8"),frame.replace("matched","locked"),format!("{frame}kin_fresh=1\n")] {
        fs::write(p.status(),&bad).unwrap();
        assert!(call(ticket.trim(),false,hw,&bad).is_err());
    }
    fs::write(p.status(),&frame).unwrap();
    assert!(call(ticket.trim(),false,"different",&frame).is_err());
    assert_eq!(fs::read(p.config()).unwrap(),before);
    call(ticket.trim(),false,hw,&frame).unwrap();
    assert!(fs::read_to_string(p.config()).unwrap().ends_with("AI_CAP_GPU_PCT=41:45\n"));
    assert!(call(ticket.trim(),false,hw,&frame).is_err());
}
