// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0
use super::*;
use crate::config::Config;
use std::{
    cell::Cell,
    os::unix::fs::{symlink, PermissionsExt},
    panic::{catch_unwind, AssertUnwindSafe},
};

struct Root(Paths);
impl Root {
    fn new(mask: u8) -> Self {
        let temp = disk::private_dir(&std::env::temp_dir(), "scene-test").unwrap();
        let p = Paths::at(&temp);
        fs::create_dir_all(&p.data).unwrap();
        fs::set_permissions(&p.data, fs::Permissions::from_mode(0o700)).unwrap();
        fs::write(p.config(), "STRATEGY=cap\n").unwrap();
        for (i, line) in [" demo.a =full\r\n", "Video=demo.a\r\n", "demo.a\r\n"]
            .into_iter()
            .enumerate()
        {
            if mask & (1 << i) != 0 {
                write(&p.data.join(FILES[i].1), &Image::private(line.into())).unwrap();
            }
        }
        Self(p)
    }
    fn session<'a>(&'a self, hook: Hook<'a>) -> Journal<'a> {
        Journal {
            hook: Some(hook),
            ..Journal::new(&self.0)
        }
    }
    fn snapshot(&self) -> Snapshot {
        disk::snapshot(&self.0.data).unwrap()
    }
    fn blocked(&self) {
        assert_eq!(Config::identity(&self.0)[0], 0);
        assert!(Config::load(&self.0).is_err());
        assert!(Config::cli_snapshot(&self.0).is_err());
    }
    fn crash(&self, point: &str, index: usize, publishing: bool) {
        // No production failure knob. Unwind at an operation boundary instead
        // of executing error-handling code, then open a new recovery session.
        let hook = |op: &str, i: usize| {
            if (op, i) == (point, index) {
                panic!("simulated exit");
            }
            Ok(())
        };
        let tx = self.session(&hook);
        assert!(catch_unwind(AssertUnwindSafe(|| {
            if publishing {
                let _ = tx.set(&args(), false);
            } else {
                let _ = tx.restore();
            }
        }))
        .is_err());
        self.blocked();
    }
    fn recover_twice(&self, expected: &Snapshot) {
        for _ in 0..2 {
            self.session(&noop).command(&["recover".into()]).unwrap();
            assert_eq!(self.snapshot(), *expected);
            assert!(!self.0.data.join(PENDING).exists());
            assert_ne!(Config::identity(&self.0)[0], 0);
            Config::load(&self.0).unwrap();
        }
    }
}
impl Drop for Root {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.0.root).unwrap();
    }
}
fn noop(_: &str, _: usize) -> io::Result<()> {
    Ok(())
}
fn args() -> [OsString; 4] {
    ["audio", "demo.b", "demo.a", "demo.b"].map(OsString::from)
}

#[test]
fn dangling_transaction_cannot_authorize_a_snapshot() {
    let root = Root::new(7);
    symlink("missing", root.0.data.join(PENDING)).unwrap();
    root.blocked();
    assert!(root.session(&noop).restore().is_err());
    assert!(root.0.data.join(PENDING).is_symlink());
}

#[test]
fn interrupted_publication_and_restoration() {
    for mask in [0, 5, 7] {
        for i in 0..3 {
            for phase in ["before-publish", "after-publish"] {
                let root = Root::new(mask);
                let old = root.snapshot();
                root.crash(phase, i, true);
                root.recover_twice(&old);
            }
            for phase in ["before-restore", "after-restore"] {
                let root = Root::new(mask);
                let old = root.snapshot();
                root.crash("after-publish", 2, true);
                root.crash(phase, i, false);
                root.recover_twice(&old);
            }
        }
    }
}

#[test]
fn complete_scene_is_consistent_and_unlocked_writes_fail() {
    let root = Root::new(7);
    let old = root.snapshot();
    assert_eq!(Journal::new(&root.0).set(&args(), false), Err(Error::Write));
    assert_eq!(root.snapshot(), old);
    let hook = |op: &str, _: usize| {
        if op.contains("publish") || op == "verify" {
            root.blocked();
        }
        Ok(())
    };
    root.session(&hook).set(&args(), false).unwrap();
    let new = root.snapshot();
    let images = new.each_ref().map(|f| f.as_ref().unwrap());
    assert_eq!(images.map(|v| v.mode), [0o644; 3]);
    assert_eq!(
        images.map(|v| v.text.as_str()),
        ["", "audio=demo.b\naudio=demo.a\n", ""]
    );
    let cfg = Config::load(&root.0).unwrap();
    assert!(!cfg.is_game("demo.a") && !cfg.has_app_mode("demo.a"));
    assert_eq!(cfg.category("demo.a"), Some(5));
    root.recover_twice(&new);
}

#[test]
fn io_failure_rolls_back_or_keeps_proof() {
    for phase in ["backup", "before-publish", "after-publish", "verify"] {
        let root = Root::new(5);
        let old = root.snapshot();
        let failed = Cell::new(false);
        let hook = |op: &str, _: usize| {
            if op == phase && !failed.replace(true) {
                return Err(io::Error::from_raw_os_error(libc::ENOSPC));
            }
            Ok(())
        };
        assert_eq!(root.session(&hook).set(&args(), false), Err(Error::Write));
        assert!(failed.get());
        assert!(!root.0.data.join(PENDING).exists());
        assert_eq!(root.snapshot(), old);
    }
    let root = Root::new(7);
    let old = root.snapshot();
    let hook = |op: &str, _: usize| {
        if matches!(op, "after-publish" | "before-restore") {
            return Err(io::ErrorKind::PermissionDenied.into());
        }
        Ok(())
    };
    assert_eq!(
        root.session(&hook).set(&args(), false),
        Err(Error::Recovery)
    );
    root.blocked();
    root.recover_twice(&old);
}

#[test]
fn corrupt_or_unowned_journal_is_not_permission_to_overwrite() {
    for name in [
        "games.old",
        "games.absent",
        "manifest",
        "modes.old",
        "unrelated",
    ] {
        let root = Root::new(7);
        root.crash("after-publish", 2, true);
        let tx = root.session(&noop);
        let target = tx.pending.join(name);
        if name == "modes.old" {
            fs::remove_file(&target).unwrap();
            symlink(root.0.config(), &target).unwrap();
        } else {
            fs::write(&target, "damaged").unwrap();
        }
        let live = root.snapshot();
        assert!(tx.restore().is_err());
        assert_eq!(root.snapshot(), live);
        root.blocked();
    }
    let root = Root::new(7);
    let hook = |op: &str, i: usize| {
        if op == "after-publish" && i == 1 {
            fs::write(root.0.data.join(FILES[1].1), "third.party\n")?;
        }
        Ok(())
    };
    assert_eq!(
        root.session(&hook).set(&args(), false),
        Err(Error::Recovery)
    );
    assert_eq!(root.snapshot()[1].as_ref().unwrap().text, "third.party\n");
    root.blocked();
}

#[test]
fn legacy_journal_and_interrupted_copy() {
    let root = Root::new(7);
    let dir = root.0.data.join(PENDING);
    fs::create_dir(&dir).unwrap();
    for key in ["modes", "games"] {
        write(
            &dir.join(format!("{key}.old")),
            &Image::private("# old\r\n".into()),
        )
        .unwrap();
    }
    fs::write(dir.join("modes.back"), [0xfe]).unwrap();
    fs::write(dir.join("categories.absent"), "").unwrap();
    let old = Some(Image::private("# old\r\n".into()));
    root.recover_twice(&[old.clone(), None, old]);
}

#[test]
fn no_link_or_loose_permissions_and_lock_loss_stops_recovery() {
    let root = Root::new(7);
    let old = root.snapshot();
    let lost = Cell::new(false);
    let hook = |op: &str, _: usize| {
        if op == "after-publish" {
            lost.set(true);
        }
        if op == "lock" && lost.get() {
            return Err(io::ErrorKind::PermissionDenied.into());
        }
        Ok(())
    };
    assert_eq!(
        root.session(&hook).set(&args(), false),
        Err(Error::Recovery)
    );
    root.blocked();
    root.recover_twice(&old);
    let dst = root.0.data.join(FILES[0].1);
    fs::set_permissions(&dst, fs::Permissions::from_mode(0o666)).unwrap();
    assert!(root.session(&noop).set(&args(), false).is_err());
    fs::remove_file(&dst).unwrap();
    fs::hard_link(root.0.config(), &dst).unwrap();
    assert!(root.session(&noop).set(&args(), false).is_err());
    fs::remove_file(&dst).unwrap();
    symlink(root.0.config(), &dst).unwrap();
    assert!(root.session(&noop).set(&args(), false).is_err());
    assert_eq!(
        fs::read_to_string(root.0.config()).unwrap(),
        "STRATEGY=cap\n"
    );
}
