// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0
use sf_fas::{Observer, Report};
use std::fmt::Write;
use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};

const CONFIG: &str = "STRATEGY=cap\nFAS_ENABLED=1\nFAS_OBSERVE=0\n";
const GAME: Option<&str> = Some("dev.arc");
const DISPLAY: &str = "Display: mDisplayId=0
mCurrentFocus=Window{a3 u0 dev.arc/dev.arc.Draw}
mFocusedApp=ActivityRecord{b2 u0 dev.arc/.Draw t71}
mTopFullscreenOpaqueWindowState=Window{a3 u0 dev.arc/.Draw}
mAwake=true mScreenOnFully=true isKeyguardShowing=false
";
const VISIBLE: &str = "  Window #0 Window{a3 u0 dev.arc/dev.arc.Draw}:
    mDisplayId=0 mSession=Session{fa 765:u0a42}
    mOwnerUid=10042 package=dev.arc
    mAttrs={(0,0)(fillxfill) ty=BASE_APPLICATION fmt=OPAQUE}
    mActivityRecord=ActivityRecord{b2 u0 dev.arc/.Draw t71}
    mViewVisibility=0x0 mHaveFrame=true mObscured=false
    Frames: parent=[0,0][720,960] display=[0,0][720,960] frame=[0,0][720,960]
    isOnScreen=true isVisible=true
";
const LAYER: &str = "SurfaceView[dev.arc/.Draw](BLAST)#88\n";

struct Mirror(PathBuf);
impl Drop for Mirror {
    fn drop(&mut self) { let _ = fs::remove_dir_all(&self.0); }
}
impl Mirror {
    fn new() -> Self {
        static N: AtomicUsize = AtomicUsize::new(0);
        let id = N.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!("sf-fas-{}-{id}", std::process::id()));
        fs::create_dir(&path).unwrap();
        let m = Self(path.canonicalize().unwrap());
        m.dump("window_displays", DISPLAY);
        m.dump("window_visible", VISIBLE);
        m.dump("surface_list", LAYER);
        m.latency(50_000);
        m
    }
    fn put(&self, path: &str, text: &str) {
        let p = self.0.join(path);
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        use std::io::Write as _;
        use std::os::unix::fs::OpenOptionsExt;
        let mut f = fs::OpenOptions::new().write(true).create(true).truncate(true)
            .mode(0o600).open(p).unwrap();
        f.write_all(text.as_bytes()).unwrap();
    }
    fn dump(&self, name: &str, text: &str) { self.put(&format!("dev/soc_freqcap/{name}"), text); }
    fn latency(&self, ms: i64) {
        let mut text = String::from("10000000\n");
        for i in (0..=60).rev() { writeln!(text, "1 {} 3", (ms - i * 10) * 1_000_000).unwrap(); }
        self.dump("surface_latency", &text);
    }
    fn read(&self) -> Report { Observer::default().step(&self.0, CONFIG, GAME, 50_000) }
}

fn has(r: &Report, line: &str) {
    assert!(r.status.lines().any(|v| v == line), "missing {line}: {}", r.status);
    assert!(r.status.ends_with('\n'));
}

#[test]
fn mirror_observation() {
    let m = Mirror::new();
    let mut observer = Observer::default();
    let seed = observer.step(&m.0, CONFIG, GAME, 50_000);
    for line in ["fas_api=2", "fas_tune_api=2", "fas_mode=1", "fas_state=observe", "fas_fps=0",
        "fas_avg=-", "fas_low=-", "fas_at=50000", "fas_frames=0", "fas_last_pkg=-"] {
        has(&seed, line);
    }
    assert_eq!(seed.status.lines().count(), 24);
    for i in 1..=22 {
        let now = 50_000 + i * 400;
        m.latency(now);
        let r = observer.step(&m.0, CONFIG, GAME, now);
        assert!(r.history.is_none());
        for line in ["fas_state=observe", "fas_reason=observe", "fas_policy=-", "fas_base=0",
            "fas_target=0", "fas_actual=0", "fas_effective=0", "fas_pending=0", "fas_exclusive=0",
            "fas_avg=100.00", "fas_last_applied=0"] { has(&r, line); }
        assert_eq!((r.fps_milli, r.jank), (100_000, 0));
        if i < 3 { has(&r, "fas_low=-"); } else { has(&r, "fas_low=100.00"); }
        if i < 6 { has(&r, "fas_fps=0"); } else { has(&r, "fas_fps=100"); }
        if i >= 15 { has(&r, "fas_frames=600"); }
    }
    let end = observer.step(&m.0, CONFIG, None, 59_000);
    for line in ["fas_state=waiting", "fas_reason=not_game", "fas_frames=0", "fas_avg=-",
        "fas_last_frames=600", "fas_last_pkg=dev.arc", "fas_last_fps=100", "fas_last_reason=foreground"] {
        has(&end, line);
    }
    assert!(end.history.unwrap().contains("fas_last_avg=100.00"));
    let next = observer.step(&m.0, CONFIG, None, 59_001);
    has(&next, "fas_last_fps=100");
    assert!(next.history.is_none());
}

#[test]
fn display_and_overlay_rejections() {
    let m = Mirror::new();
    for text in [
        DISPLAY.replace("isKeyguardShowing=false", ""),
        DISPLAY.replace("isKeyguardShowing=false", "mKeyguardShowing=true"),
        DISPLAY.replace("mAwake=true", "mAwake=false"),
        DISPLAY.replace(".Draw t71", ".Draw2 t71"),
        DISPLAY.replace(" u0 ", " u10 "),
        format!("{DISPLAY}mScreenOnEarly=false"),
        format!("{DISPLAY}mCurrentFocus=null"),
        format!("{DISPLAY}mTopFocusedDisplayId=2"),
        format!("{DISPLAY}mObscuringWindow=Window{{d3 u0 Panel}}"),
        format!("{DISPLAY}{DISPLAY}"),
    ] {
        m.dump("window_displays", &text);
        has(&m.read(), "fas_reason=foreground");
    }
    m.dump("window_displays", &format!("{DISPLAY}Display: mDisplayId=2\nmAwake=false"));
    has(&m.read(), "fas_state=observe");
    for text in [
        VISIBLE.replace("u0a42", "u0a43"),
        VISIBLE.replace("765:", "0765:"),
        VISIBLE.replace("t71", "t72"),
        VISIBLE.replace("frame=[0", "frame=[1"),
        VISIBLE.replace("isVisible=true", "isVisible=false"),
        format!("{VISIBLE}mInMultiWindowMode=true"),
        format!("{VISIBLE}Frames: frame=[1,0][400,500]"),
        format!("{VISIBLE}{VISIBLE}"),
        format!("Window #1 Window{{de u0 Panel}}:\nmDisplayId=0 isVisible=true\n{VISIBLE}"),
        format!("Window #1 Window{{de u0 Panel}}:\n{VISIBLE}"),
    ] {
        m.dump("window_visible", &text);
        has(&m.read(), "fas_reason=overlay");
    }
}

#[test]
fn exact_layer_and_retry() {
    let m = Mirror::new();
    let mut o = Observer::default();
    m.dump("surface_list", &format!("SurfaceView[dev.arc/dev.arc.Draw]#87\n{LAYER}"));
    has(&o.step(&m.0, CONFIG, GAME, 50_000), "fas_state=observe");
    m.dump("surface_list", LAYER);
    m.latency(50_400);
    has(&o.step(&m.0, CONFIG, GAME, 50_400), "fas_frames=40");
    m.dump("surface_list", &LAYER.replace("88", "89"));
    let failed = o.step(&m.0, CONFIG, GAME, 50_800);
    has(&failed, "fas_state=cooldown");
    has(&failed, "fas_reason=layer");
    has(&failed, "fas_last_frames=40");
    assert!(failed.history.is_none());
    m.latency(56_800);
    has(&o.step(&m.0, CONFIG, GAME, 56_799), "fas_state=cooldown");
    has(&o.step(&m.0, CONFIG, GAME, 56_800), "fas_state=observe");
    has(&o.step(&m.0, CONFIG, GAME, 58_000), "fas_reason=timeout");
    assert!(o.step(&m.0, CONFIG, None, 58_001).history.is_some());
    assert!(o.step(&m.0, CONFIG, None, 58_002).history.is_none());
}

#[test]
fn reject_incomplete_or_unsafe_mirrors() {
    let m = Mirror::new();
    m.put("system/bin/dumpsys", "not executable");
    for s in ["Permission Denial", "DUMP TIMEOUT", "\0", "", &"a".repeat(16383)] {
        m.dump("surface_latency", s);
        has(&m.read(), "fas_reason=timeout");
    }
    m.dump("surface_latency", "10 2\n20 1\n");
    has(&m.read(), "fas_reason=sequence");
    m.latency(50_000);
    let target = m.0.join("dev/soc_freqcap/surface_latency");
    let path = target.with_extension("other");
    fs::rename(&target, &path).unwrap();
    std::os::unix::fs::symlink(path, target).unwrap();
    has(&m.read(), "fas_reason=timeout");
    let root = m.0.join("dev/..");
    has(&Observer::default().step(&root, CONFIG, GAME, 50_000), "fas_reason=config");
}

#[test]
fn fail_closed_configuration() {
    let m = Mirror::new();
    for cfg in ["", "FAS_ENABLED=1\n", "STRATEGY=cap\nFAS_MODE=1\n",
        "STRATEGY=cap\nFAS_ENABLED=1\0bad\n", "STRATEGY=cap\nFAS_ENABLED=01\n",
        "STRATEGY=cap\nFAS_ENABLED=1\nFAS_OBSERVE =0\n",
        "STRATEGY=cap\nFAS_ENABLED=1\nFAS_OBSERVE=1\nFAS_OBSERVE=0\n",
        "STRATEGY=cap\nFAS_ENABLED=1\nSTRATEGY=smart\n"] {
        let r = Observer::default().step(&m.0, cfg, GAME, 50_000);
        has(&r, "fas_mode=0");
        has(&r, "fas_state=off");
    }
    let smart = CONFIG.replace("cap", "smart");
    let r = Observer::default().step(&m.0, &smart, GAME, 50_000);
    has(&r, "fas_mode=1");
    has(&r, "fas_state=smart");
    m.put("data/adb/soc_freqcap/games.txt", "dev.arc\n");
    m.put("data/adb/soc_freqcap/socfreq.conf", CONFIG);
    m.put("data/adb/soc_freqcap/app_modes.conf", "dev.arc=full # keep\n");
    has(&m.read(), "fas_reason=protected");
    m.put("data/adb/soc_freqcap/app_modes.conf", "dev.arc=full\ndev.arc=80/70:55\n");
    has(&m.read(), "fas_reason=observe");
    let path = "data/adb/soc_freqcap/fas_excluded.txt";
    for text in ["bad\n", "dev.arc", "dev.arc\ndev.arc\n", "dev.arc\n\n"] {
        m.put(path, text);
        has(&m.read(), "fas_reason=config");
    }
    m.put(path, "dev.arc\n");
    has(&m.read(), "fas_reason=excluded");
    m.put(path, "dev.arc2\n");
    has(&m.read(), "fas_reason=observe");
    m.put("data/adb/soc_freqcap/pause", "");
    has(&m.read(), "fas_reason=not_game");
}

#[test]
fn pid_reuse_and_competing_game() {
    let m = Mirror::new();
    m.put("dev/cpuset/top-app/cgroup.procs", "765\n");
    m.put("proc/765/cmdline", "dev.arc\0");
    m.put("proc/765/status", "Uid:\t10042\t10042\t10042\t10042\n");
    let stat = |birth| format!("765 (g)ame) S {}{birth} 0 0\n", "0 ".repeat(18));
    m.put("proc/765/stat", &stat(42));
    let mut o = Observer::default();
    has(&o.step(&m.0, CONFIG, GAME, 50_000), "fas_state=observe");
    m.put("proc/765/stat", &stat(43));
    has(&o.step(&m.0, CONFIG, GAME, 50_400), "fas_reason=identity");
    m.put("dev/cpuset/top-app/cgroup.procs", "765\n888\n");
    m.put("proc/888/cmdline", "dev.other\0");
    has(&m.read(), "fas_reason=identity");
}

#[test]
fn prepared_and_raw_modes_agree_across_sessions_and_invalid_config() {
    let m = Mirror::new();
    let (mut a, mut b) = (Observer::default(), Observer::default());
    let mut now = 50_000;
    for config in [CONFIG, "STRATEGY=smart\nFAS_ENABLED=1\n", "STRATEGY=cap\nFAS_ENABLED=0\n",
                   "STRATEGY=cap\nFAS_ENABLED=1\nFAS_ENABLED=1\n", CONFIG,
                   "STRATEGY=cap\nFAS_ENABLED=1\nFAS_OBSERVE =1\n", CONFIG] {
        let snapshot = sf_fas::Prepared::new(config.into());
        assert_eq!(snapshot.raw(), config);
        for game in [GAME, GAME, None, None, GAME] {
            m.latency(now);
            assert_eq!(a.step(&m.0, config, game, now), b.step_prepared(&m.0, &snapshot, game, now));
            now += 400;
        }
    }
}
