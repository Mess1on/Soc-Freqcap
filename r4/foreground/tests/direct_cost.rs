// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0
//! Separate process for exact query counter deltas.
use sf_foreground::{query_costs, Observer};
use std::{fs, io};

#[test]
fn strict_window_does_not_fork_an_unusable_input_fallback() -> io::Result<()> {
    let temp = std::env::temp_dir().join(format!("sf-strict-{}", std::process::id()));
    fs::create_dir(&temp)?;
    let root = temp.canonicalize()?;
    for (key, value) in [
        ("sys/class/backlight/panel0-backlight/brightness", "80"),
        ("dev/soc_freqcap/dumpsys_power", "mWakefulness=Awake"),
        ("dev/cpuset/top-app/cgroup.procs", "31"),
        ("proc/31/cmdline", "dev.reader"),
        ("dev/soc_freqcap/dumpsys_input", "FocusedWindows:\n displayId=0, name='dev.reader/.Main'\n"),
    ] {
        let path = root.join(key);
        fs::create_dir_all(path.parent().unwrap())?;
        fs::write(path, value)?;
    }
    let mut o = Observer::default();
    let start = query_costs();
    for t in 0..120 {
        let f = o.patrol_strict(&root, 100 + t*350, false, false, |_|false, |_|true);
        assert!(!f.confirmed && f.package.is_none());
    }
    let end = query_costs();
    let ordinary = o.sample(&root, 43000, true);
    assert!(ordinary.confirmed && ordinary.source == "input");
    assert_eq!(query_costs()[1].0-end[1].0, 1);
    fs::remove_dir_all(root)?;
    assert_eq!(end[0].0-start[0].0, 120);
    assert_eq!(end[1].0-start[1].0, 0);
    Ok(())
}
