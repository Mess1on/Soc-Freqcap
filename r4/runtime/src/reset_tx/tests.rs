// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0
use super::*;
use crate::{config::Fields, sleep_caps::Limits};
use std::{
    cell::Cell,
    os::unix::fs::{symlink, DirBuilderExt, PermissionsExt},
    panic::{catch_unwind, AssertUnwindSafe},
    sync::atomic::{AtomicU64, Ordering},
};

const PM: &[u8] = b"package:android\npackage:com.z\r\npackage:com.y\npackage:com.a\npackage:com.a\n#reset-pm-end\n";
const BASE: &str =
    "STRATEGY=cap\nCPU_PCT_BIG=62\nKERNEL_TUNE=2\nTHREAD_ALLOC=0\nFAS_ENABLED=0\nFAS_OBSERVE=0\n";
const SCRIPT: &str = "ds_conf_write() {\ncat <<'EOF'\n# test\nenable=1\nsleep_caps=auto\nEOF\n}\n";
fn noop(_: &str, _: usize) -> io::Result<()> {
    Ok(())
}
struct Root(Paths);
impl Drop for Root {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.0.root).unwrap();
    }
}
impl Root {
    fn new() -> Self {
        static N: AtomicU64 = AtomicU64::new(0);
        let path = std::env::temp_dir().join(format!(
            "reset-test.{}.{}.{}",
            std::process::id(),
            crate::mono_ms(),
            N.fetch_add(1, Ordering::Relaxed)
        ));
        fs::DirBuilder::new().mode(0o700).create(&path).unwrap();
        let p = Paths::at(&path);
        let defaults = p.data.join("defaults");
        let scripts = p.module.join("scripts");
        for d in [&defaults, &scripts] {
            fs::DirBuilder::new()
                .mode(0o700)
                .recursive(true)
                .create(d)
                .unwrap();
        }
        for name in FILES {
            Image::new(format!("old {name}\n"), 0o600)
                .write(&p.data.join(name))
                .unwrap();
        }
        for (path, value) in [
            (defaults.join(FILES[0]), BASE),
            (p.module.join(FILES[1]), "com.z=full\n"),
            (
                defaults.join(FILES[2]),
                " video_cpu_big =40\nvideo=com.y\ntool_gpu=50",
            ),
            (defaults.join("app_categories_bal.conf"), "video_gpu=30\n"),
            (scripts.join("deep_sleep.sh"), SCRIPT),
            (
                scripts.join("builtin_white.txt"),
                "com.z # z\ncom.x\n com.a\ncom.a\n",
            ),
        ] {
            Image::new(value.into(), 0o644).write(&path).unwrap();
        }
        Self(p)
    }
    fn session<'a>(&'a self, hook: Hook<'a>) -> Session<'a> {
        Session {
            p: &self.0,
            hook: Some(hook),
        }
    }
    fn apply(&self, hook: Hook<'_>) -> Result<(), Error> {
        self.session(hook).command(&["apply".into()], PM)
    }
    fn recover(&self) -> Result<(), Error> {
        self.session(&noop)
            .command(&["recover".into()], io::empty())
    }
    fn snapshot(&self) -> Snapshot {
        Dir::open(&self.0.data).unwrap().snapshot().unwrap()
    }
    fn crash(&self, phase: &str, index: usize) {
        let hook = |op: &str, i: usize| {
            assert_ne!((op, i), (phase, index), "simulated exit");
            Ok(())
        };
        let op = if phase.ends_with("restore") {
            "recover"
        } else {
            "apply"
        };
        assert!(catch_unwind(AssertUnwindSafe(|| self
            .session(&hook)
            .command(&[op.into()], PM)))
        .is_err());
        assert!(self.0.data.join(PENDING).is_dir());
    }
    fn recovered_twice(&self, expected: &Snapshot) {
        for _ in 0..2 {
            self.recover().unwrap();
            for (a, b) in self.snapshot().iter().zip(expected) {
                assert!(disk::equal(a, b));
            }
            disk::absent(&self.0.data.join(PENDING)).unwrap();
        }
    }
}

#[test]
fn every_publish_and_rollback_boundary_recovers() {
    for i in 0..FILES.len() {
        for phase in [
            "before-publish",
            "after-publish",
            "before-restore",
            "after-restore",
        ] {
            let root = Root::new();
            let old = root.snapshot();
            if phase.ends_with("restore") {
                root.crash("verify", 0);
            }
            root.crash(phase, i);
            root.recovered_twice(&old);
        }
    }
}

#[test]
fn absent_files_rollback_without_templates_or_pm() {
    let r = Root::new();
    for name in FILES {
        fs::remove_file(r.0.data.join(name)).unwrap();
    }
    r.crash("verify", 0);
    fs::remove_dir_all(&r.0.module).unwrap();
    fs::remove_dir_all(r.0.data.join("defaults")).unwrap();
    r.crash("after-restore", 1);
    r.recovered_twice(&Snapshot::default());
}

#[test]
fn fixed_scope_sorted_intersection_and_local_grants() {
    let r = Root::new();
    let d = &r.0.data;
    let other = [
        "pause",
        "safemode",
        "boot_guard",
        "games.txt",
        "fas_excluded.txt",
        "thread_rules.conf",
        "thread_profile.conf",
        "adapt.conf",
        "learn_more.tsv",
        "ai_app_caps_smart.conf",
        "ds_snap.conf",
    ];
    for name in other {
        fs::write(d.join(name), "keep").unwrap();
    }
    let grants = "R4_OPT_THREAD_ALLOC=1\nR4_OPT_KERNEL_TUNE=1\nR4_OPT_FAS_OBSERVE=1\n";
    fs::write(
        r.0.config(),
        format!("STRATEGY=smart\nKERNEL_TUNE=2\nFAS_OBSERVE=1\n{grants}"),
    )
    .unwrap();
    fs::write(d.join(FILES[3]), "enable=1\nwhite=old.pkg\n").unwrap();
    r.apply(&noop).unwrap();
    let new = r.snapshot();
    let [conf, modes, cat, sleep] = [0, 1, 2, 3].map(|i| {
        let image = new[i].as_ref().unwrap();
        assert_eq!(image.mode, 0o644);
        image.text.as_str()
    });
    assert_eq!(
        conf,
        format!(
            "{}{grants}",
            BASE.replace("KERNEL_TUNE=2", "KERNEL_TUNE=0")
                .replace("FAS_OBSERVE=0", "FAS_OBSERVE=1")
        )
    );
    assert_eq!(modes, "com.z=full\n");
    assert_eq!(cat, "video=com.y\ntool_gpu=50\n");
    assert_eq!(sleep, "# test\nenable=1\nwhite=com.a\nwhite=com.z\n");
    assert!(new[4..].iter().all(Option::is_none));
    for name in other {
        assert_eq!(fs::read(d.join(name)).unwrap(), b"keep");
    }
    r.recovered_twice(&new);
}

#[test]
fn reset_never_enlarges_sleep_consent() {
    for (old, legacy) in [
        ("enable=1\n", false),
        ("enable=1\n", true),
        ("enable=0\nsleep_caps=auto\n", false),
        ("enable=1\nsleep_caps=0:45,gpu:60\n", false),
        ("enable=1\nsleep_caps=invalid\n", true),
        ("enable=1\nsleep_caps=auto\nsleep_caps=auto\n", true),
        ("enable=1\nenable=1\n", true),
        ("", false),
    ] {
        let r = Root::new();
        let conf = format!("STRATEGY=cap\nDEEP_SLEEP_FREQ={}\n", u8::from(legacy));
        fs::write(r.0.config(), &conf).unwrap();
        fs::write(r.0.data.join(FILES[3]), old).unwrap();
        let linked = Limits::read(&r.0, &Fields::parse(&conf)).enabled;
        r.apply(&noop).unwrap();
        let new = r.snapshot();
        assert_eq!(
            Limits::read(&r.0, &Fields::parse(&new[0].as_ref().unwrap().text)).enabled,
            linked
        );
        let sleep = &new[3].as_ref().unwrap().text;
        assert_eq!(sleep.contains("sleep_caps=auto"), linked);
        if !old.contains("enable=1") {
            assert!(sleep.contains("enable=0"));
        }
    }
}

#[test]
fn no_unlocked_reset_no_untrusted_or_short_inputs() {
    let r = Root::new();
    let old = r.snapshot();
    assert_eq!(
        Session {
            p: &r.0,
            hook: None
        }
        .command(&["apply".into()], PM),
        Err(Error::Busy)
    );
    assert_eq!(
        r.session(&noop)
            .command(&["apply".into(), "path".into()], PM),
        Err(Error::Arguments)
    );
    for bad in [
        "",
        "package:com.z\n",
        "#reset-pm-end\n",
        "package:com.z\nenable=1\n#reset-pm-end\n",
    ] {
        assert_eq!(
            r.session(&noop).command(&["apply".into()], bad.as_bytes()),
            Err(Error::Packages)
        );
    }
    let defaults = r.0.data.join("defaults/socfreq.conf");
    for line in [
        "R4_OPT_THREAD_ALLOC=1",
        "DEEP_SLEEP_FREQ=1",
        "FAS_ENABLED=1",
        "THREAD_ALLOC_GAME=1",
    ] {
        fs::write(&defaults, format!("{BASE}{line}\n")).unwrap();
        assert_eq!(r.apply(&noop), Err(Error::Defaults));
    }
    fs::remove_file(&defaults).unwrap();
    assert_eq!(r.apply(&noop), Err(Error::Defaults));
    symlink(r.0.config(), &defaults).unwrap();
    assert!(r.apply(&noop).is_err());
    assert_eq!(r.snapshot(), old);
}

#[test]
fn compact_catalog_without_installation_side_effects() {
    let r = Root::new();
    fs::remove_dir_all(r.0.data.join("defaults")).unwrap();
    fs::write(r.0.module.join("scripts/defaults.ini"), format!("#@sf socfreq.conf\n{BASE}#@sf app_modes.conf\ncom.a=full\n#@sf app_categories.conf\nvideo=com.a\n")).unwrap();
    r.session(&noop)
        .command(&["apply-catalog".into()], PM)
        .unwrap();
    let new = r.snapshot();
    assert_eq!(new[1].as_ref().unwrap().text, "com.a=full\n");
    assert!(!r.0.data.join("defaults").exists());
    assert!(!r.0.data.join("games.txt").exists());
}

#[test]
fn interrupted_write_lock_loss_and_foreign_edits() {
    let r = Root::new();
    let old = r.snapshot();
    let pending = r.0.data.join(PENDING);
    let truncate = |op: &str, i: usize| {
        if (op, i) == ("before-publish", 2) {
            fs::write(pending.join("next"), "partial")?;
        }
        Ok(())
    };
    assert_eq!(r.apply(&truncate), Err(Error::Write));
    r.recovered_twice(&old);
    let lost = Cell::new(false);
    let lose = |op: &str, i: usize| {
        if (op, i) == ("after-publish", 1) {
            lost.set(true);
        }
        check(op != "lock" || !lost.get())
    };
    assert_eq!(r.apply(&lose), Err(Error::Recovery));
    let third = r.0.data.join(FILES[10]);
    fs::write(&third, "external").unwrap();
    let mixed = r.snapshot();
    assert_eq!(r.recover(), Err(Error::Recovery));
    assert_eq!(r.snapshot(), mixed);
    assert!(pending.is_dir());
    fs::write(third, &old[10].as_ref().unwrap().text).unwrap();
    r.recovered_twice(&old);
}

#[test]
fn links_corrupt_backup_and_stale_source_are_refused() {
    let r = Root::new();
    let old = r.snapshot();
    let d = &r.0.data;
    let hook = |op: &str, _: usize| {
        if op == "prepared" {
            fs::write(
                d.join("defaults/socfreq.conf"),
                format!("{BASE}# changed\n"),
            )?;
        }
        Ok(())
    };
    assert!(r.apply(&hook).is_err());
    let path = d.join(PENDING);
    symlink("missing", &path).unwrap();
    assert_eq!(r.recover(), Err(Error::Recovery));
    fs::remove_file(&path).unwrap();
    fs::set_permissions(r.0.config(), fs::Permissions::from_mode(0o666)).unwrap();
    assert!(r.apply(&noop).is_err());
    fs::set_permissions(r.0.config(), fs::Permissions::from_mode(0o600)).unwrap();
    r.recovered_twice(&old);
    r.crash("after-publish", 6);
    let mixed = r.snapshot();
    symlink(r.0.config(), path.join("next")).unwrap();
    assert_eq!(r.recover(), Err(Error::Recovery));
    fs::remove_file(path.join("next")).unwrap();
    fs::write(path.join("learn_meta.tsv.old"), "corrupt").unwrap();
    assert_eq!(r.recover(), Err(Error::Recovery));
    assert_eq!(r.snapshot(), mixed);
}
