// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0
use sf_foreground::Observer;
use std::fs;
use std::os::unix::fs::symlink;
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};

const GROUP: &str = "dev/cpuset/top-app/cgroup.procs";
const PUSH: &str = "data/user/0/com.mess1on.socfreqcap/files/fg_acc";
const PANEL: &str = "sys/class/backlight/panel0-backlight/brightness";
const POWER: &str = "dev/soc_freqcap/dumpsys_power";
const WINDOW: &str = "dev/soc_freqcap/dumpsys_window";
const INPUT: &str = "dev/soc_freqcap/dumpsys_input";

struct Fixture(PathBuf);
impl Fixture {
    fn new() -> Self {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let serial = NEXT.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!("sf-foreground-{}-{serial}", std::process::id()));
        fs::create_dir(&path).unwrap();
        Self(fs::canonicalize(path).unwrap())
    }
    fn write(&self, file: &str, text: &str) {
        let path = self.0.join(file);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    }
    fn remove(&self, file: &str) { fs::remove_file(self.0.join(file)).unwrap(); }
}
impl Drop for Fixture {
    fn drop(&mut self) { let _ = fs::remove_dir_all(&self.0); }
}

#[test]
fn pid_set_name_reuse_and_switch_recheck() {
    let f = Fixture::new();
    f.write(PANEL, "882\n");
    f.write(GROUP, "33 34 35\n");
    f.write("proc/33/cmdline", "com.test.game:ui\0ignored\0");
    f.write("proc/34/cmdline", "com.test.game\0");
    f.write("proc/35/cmdline", "com.google.android.webview:sandboxed_process0\0");
    let mut o = Observer::default();
    let a = o.sample(&f.0, 100, false);
    assert_eq!(a.package.as_deref(), Some("com.test.game"));
    assert_eq!(a.screen_on, Some(true));
    assert!(a.confirmed && !o.changed(&f.0));
    f.write(GROUP, "35\n33\n34\n");
    assert!(!o.changed(&f.0));
    f.write("proc/34/cmdline", "com.miui.home\0");
    assert!(o.changed(&f.0));
    assert!(o.sample(&f.0, 110, false).package.is_none());
    f.write(WINDOW, "mCurrentFocus=Window{f u0 com.miui.home/.Main}\n");
    assert!(o.sample(&f.0, 8_109, false).package.is_none());
    let home = o.sample(&f.0, 8_110, false);
    assert_eq!(home.package.as_deref(), Some("com.miui.home"));
    assert!(home.confirmed && home.source == "window");
    f.write("proc/34/stat", &format!("34 (a ) name) S {}100 0", "0 ".repeat(18)));
    assert!(o.changed(&f.0));
    o.sample(&f.0, 8_112, false);
    f.write("proc/34/stat", &format!("34 (a ) name) S {}200 0", "0 ".repeat(18)));
    assert!(o.changed(&f.0));
}

#[test]
fn switching_during_lookup_discards_old_answer() {
    let f = Fixture::new();
    f.write(PANEL, "5");
    f.write(GROUP, "31");
    f.write("proc/31/cmdline", "com.test.prior");
    f.write(WINDOW, "mCurrentFocus=Window{u0 com.test.prior/.Main}");
    let mut o = Observer::default();
    let stale = o.sample_with_game(&f.0, 1, false, |_| {
        f.write("proc/31/cmdline", "com.test.next");
        true
    });
    assert!(stale.package.is_none() && !stale.confirmed);
    assert_eq!(o.sample(&f.0, 2, false).package.as_deref(), Some("com.test.next"));
    f.write(PUSH, "com.test.next\nwindow\n");
    assert!(o.changed(&f.0));
    let agreed = o.sample(&f.0, 3, false);
    assert!(agreed.confirmed && agreed.source == "acc");
    f.remove(WINDOW);
    f.write(PUSH, "com.test.prior\nwindow\n");
    assert!(o.sample(&f.0, 4, true).package.is_none());
    o.set_acc(false);
    assert_eq!(o.sample(&f.0, 5, false).source, "top");
}

#[test]
fn refuse_links_and_uncertain_groups() {
    let f = Fixture::new();
    let outside = Fixture::new();
    outside.write("33/cmdline", "com.test.outside");
    outside.write("acc", "com.test.outside\nwindow\n");
    f.write(GROUP, "33\n");
    symlink(&outside.0, f.0.join("proc")).unwrap();
    fs::create_dir_all(f.0.join(PUSH).parent().unwrap()).unwrap();
    symlink(outside.0.join("acc"), f.0.join(PUSH)).unwrap();
    let mut o = Observer::default();
    assert!(o.sample(&f.0, 0, false).package.is_none());
    assert!(o.sample(&f.0.join(".."), 1, false).package.is_none());
    assert!(o.sample(std::path::Path::new("relative"), 1, false).package.is_none());
    f.remove("proc");
    f.write("proc/33/cmdline", "com.real.game");
    f.write(GROUP, "33 89");
    assert!(o.sample(&f.0, 4, true).package.is_none());
    f.write(GROUP, "33 invalid");
    assert!(o.sample(&f.0, 5, true).package.is_none());
}

#[test]
fn screen_transitions_do_not_turn_unknown_into_dark() {
    let f = Fixture::new();
    let mut o = Observer::default();
    assert_eq!(o.sample(&f.0, 0, true).screen_on, None);
    f.write(PANEL, "0\n");
    f.write(WINDOW, "mCurrentFocus=Window{1 u0 com.real.chat/.Main}");
    assert_eq!(o.sample(&f.0, 10, true).screen_on, None);
    f.write(POWER, " mWakefulness=Asleep\n");
    let off = o.sample(&f.0, 20, true);
    assert_eq!(off.screen_on, Some(false));
    assert!(!off.confirmed && off.package.is_none());
    f.write(PANEL, "85");
    f.write(POWER, "mWakefulness: Awake\n");
    assert!(o.changed(&f.0));
    let on = o.sample(&f.0, 30, false);
    assert_eq!(on.screen_on, Some(true));
    assert_eq!(on.package.as_deref(), Some("com.real.chat"));
    f.write(PANEL, "0");
    for t in 40..43 { assert_eq!(o.sample(&f.0, t, true).screen_on, Some(true)); }
    o.invalidate();
    f.write(PANEL, "99");
    f.remove(POWER);
    assert_eq!(o.sample(&f.0, 50, false).screen_on, None);
    let alt = Fixture::new();
    alt.write("sys/class/graphics/fb0/blank", "0");
    assert_eq!(o.sample(&alt.0, 51, false).screen_on, Some(true));
    alt.write("sys/class/graphics/fb0/blank", "4");
    alt.write(POWER, "mWakefulness=Dozing");
    assert_eq!(o.sample(&alt.0, 52, false).screen_on, Some(false));
}

#[test]
fn bounded_service_output_and_overlay_downgrade() {
    let f = Fixture::new();
    let mut o = Observer::default();
    f.write("sys/class/backlight/other/brightness", "1");
    f.write(INPUT, "FocusedWindows:\n displayId=1, name='no com.test.other/.Mirror'\n displayId=0, name='yes com.test.real:ui/.Main'\n");
    f.write(WINDOW, &format!("mCurrentFocus=Window{{u0 com.test.stale/.Main}}\n{}", "x".repeat(17000)));
    let fresh = o.sample(&f.0, 100, false);
    assert_eq!(fresh.package.as_deref(), Some("com.test.real"));
    assert!(fresh.confirmed && fresh.source == "input" && fresh.screen_on == Some(true));
    f.write(WINDOW, "mCurrentFocus=Window{u0 com.chat.app/.Float}\n* Task{a A=42:com.chat.app visible=true visibleRequested=true mode=freeform}");
    let obscured = o.sample(&f.0, 11, true);
    assert!(obscured.overlay && !obscured.confirmed && obscured.package.is_none());
}

#[test]
fn unified_cpuset_and_task_only_downgrade() {
    let f = Fixture::new();
    f.write("sys/fs/cgroup/top-app/cgroup.procs", "101");
    f.write("proc/101/cmdline", "com.test.real");
    let mut o = Observer::default();
    assert!(o.sample(&f.0, 1, false).package.is_none());
    f.write("sys/fs/cgroup/top-app/cpuset.cpus.effective", "0-7\n");
    assert!(o.sample(&f.0, 2, false).confirmed);
    f.remove("sys/fs/cgroup/top-app/cpuset.cpus.effective");
    f.write("dev/cpuset/top-app/tasks", "101");
    let weak = o.sample(&f.0, 3, false);
    assert_eq!(weak.package.as_deref(), Some("com.test.real"));
    assert!(!weak.confirmed);
}

#[test]
fn probe_costs_follow_the_existing_command_paths() {
    let f = Fixture::new();
    f.write(PANEL, "7");
    f.write(POWER, "mWakefulness=Awake\n");
    f.write(GROUP, "41\n");
    f.write("proc/41/cmdline", "com.test.game\0");
    f.write(WINDOW, "mCurrentFocus=Window{u0 com.test.game/.Main}\n");
    let before = sf_foreground::query_costs();
    let mut o = Observer::default();
    // A game in the top cpuset is the slow path: one window probe, and the
    // due screen update owns the only power read of that frame.
    let first = o.sample_with_game(&f.0, 100, false, |name| name == "com.test.game");
    assert_eq!(first.package.as_deref(), Some("com.test.game"));
    assert!(first.confirmed && first.source == "window" && first.screen_on == Some(true));
    let after = sf_foreground::query_costs();
    assert!(after[0].0 > before[0].0, "window probe not counted");
    assert!(after[2].0 > before[2].0, "power read not counted");
    // Only true failures may be reported, and only as a subset of the calls.
    for (calls, failures, elapsed) in after {
        assert!(failures <= calls, "{failures} failures over {calls} calls");
        assert!(elapsed < 1_000_000_000);
    }
    // Repeated reads are monotone and never consume the totals.
    let again = sf_foreground::query_costs();
    for (old, new) in after.iter().zip(again.iter()) {
        assert!(new.0 >= old.0 && new.1 >= old.1 && new.2 >= old.2);
    }
}

#[test]
fn dark_subpatrol_checks_edges_and_revalidates_power() {
    let f = Fixture::new();
    let mut o = Observer::default();
    f.write(PANEL, "0");
    f.write(POWER, "mWakefulness=Dozing");
    assert_eq!(o.sample(&f.0, 10, false).screen_on, Some(false));
    assert!(o.still_dark(&f.0, 1610));
    f.write(PANEL, "123");
    assert!(!o.still_dark(&f.0, 3210));
    f.write(PANEL, "0");
    assert!(o.still_dark(&f.0, 4810));
    f.remove(PANEL);
    assert!(!o.still_dark(&f.0, 6410));
    f.write(PANEL, "0");
    f.write(POWER, "mWakefulness=Awake");
    assert!(!o.still_dark(&f.0, 10010));
    assert!(!o.still_dark(&Fixture::new().0, 11010));
}

#[test]
fn pid_churn_is_not_a_display_transition() {
    let f=Fixture::new();f.write(PANEL,"99");f.write(GROUP,"71");
    f.write("proc/71/cmdline","dev.first");f.write(WINDOW,"mCurrentFocus=Window{a u0 dev.first/.Ui}");
    let mut o=Observer::default();
    let a=o.sample_with_game(&f.0,100,false,|_|{f.write("proc/71/cmdline","dev.next");true});
    assert_eq!(a.screen_on,Some(true));assert!(a.package.is_none()&&!a.confirmed);
    assert!(o.changed(&f.0));
    let b=o.sample_with_game(&f.0,140,false,|_|{f.write(PANEL,"0");true});
    assert_eq!(b.screen_on,None);assert!(!b.confirmed);assert!(o.dark_panel(&f.0).is_none());
}
#[test]
fn panel_recovers_only_after_corroborated_fresh_observations() {
    let f=Fixture::new();f.write(PANEL,"0");f.write(POWER,"mWakefulness=Awake");
    let mut o=Observer::default();for t in [0,100,200]{assert_eq!(o.sample(&f.0,t,true).screen_on,Some(true));}
    f.remove(POWER);f.write(PANEL,"88");assert_eq!(o.sample(&f.0,210,false).screen_on,None);
    f.write(POWER,"mWakefulness=Dozing\nmDeviceIdleMode=true");f.write(PANEL,"0");
    assert_eq!(o.sample(&f.0,12000,false).screen_on,Some(false));assert!(o.dark_panel(&f.0).is_none());
    assert_eq!(o.sample(&f.0,14000,false).screen_on,Some(false));assert!(o.dark_panel(&f.0).is_some());
}
#[test]
fn unreadable_top_does_not_reprobe_every_tick() {
    let f=Fixture::new();f.write(PANEL,"56");f.write(GROUP,"34");
    let mut o=Observer::default();assert!(o.sample(&f.0,1,false).package.is_none());
    f.write(WINDOW,"mCurrentFocus=Window{w u0 dev.restored/.A}");
    assert!(o.sample(&f.0,100,false).package.is_none());
    assert_eq!(o.sample(&f.0,8001,false).package.as_deref(),Some("dev.restored"));
}

#[test]
fn held_query_always_refreshes_window_but_real_panel_edge_wins() {
    let f=Fixture::new();let mut o=Observer::default();
    f.write(PANEL,"50");f.write(POWER,"mWakefulness=Awake");
    f.write(WINDOW,"mCurrentFocus=Window{w u0 com.test.first/.A}");
    assert_eq!(o.patrol(&f.0,10,true,false,|_|false).package.as_deref(),Some("com.test.first"));
    f.write(WINDOW,"mCurrentFocus=Window{w u0 com.test.second/.A}");
    assert_eq!(o.patrol(&f.0,150,true,false,|_|false).package.as_deref(),Some("com.test.second"));
    f.write(PANEL,"0");f.write(POWER,"mWakefulness=Dozing");
    assert_eq!(o.patrol(&f.0,151,true,false,|_|false).screen_on,Some(false));
    assert!(o.dark_panel(&f.0).is_none());
}

#[test]
fn late_app_change_invalidates_only_identity_and_no_dark_grant() {
    let f=Fixture::new(); let mut o=Observer::default();
    f.write(GROUP,"30");f.write("proc/30/cmdline","dev.chat");f.write(PANEL,"8");
    assert!(o.sample(&f.0,100,false).confirmed);
    f.write("proc/30/cmdline","dev.scan");
    assert_eq!(o.recheck(&f.0),Err(Some(true)));
    assert!(!o.stable_lit(&f.0));
    f.write(PANEL,"0");assert_eq!(o.recheck(&f.0),Err(None));
    assert!(o.dark_panel(&f.0).is_none());
}

#[test]
fn mixed_group_does_not_reuse_focus_or_pid_directory() {
    let f=Fixture::new();f.write(PANEL,"88");f.write(POWER,"mWakefulness=Awake");
    f.write(GROUP,"31 32 33");f.write("proc/31/cmdline","dev.first");f.write("proc/32/cmdline","dev.second");f.write("proc/33/cmdline","system_server");
    let mut o=Observer::default();
    for (k,who) in ["dev.first","dev.second","dev.first"].iter().enumerate(){
        f.write(WINDOW,&format!("mCurrentFocus=Window{{u0 {who}/.Ui}}\n"));
        let a=o.sample(&f.0,100+k as i64,false);
        assert!(a.confirmed && a.source=="window" && !o.stable_lit(&f.0));assert_eq!(a.package.as_deref(),Some(*who));
    }
    fs::rename(f.0.join("proc/31"),f.0.join("proc/old")).unwrap();
    symlink("old",f.0.join("proc/31")).unwrap();assert!(o.changed(&f.0));
    f.remove(WINDOW);assert!(!o.sample(&f.0,120,false).confirmed);
}

#[test]
fn child_process_needs_live_window_not_just_its_base_name() {
    let f=Fixture::new(); let mut o=Observer::default();
    f.write(PANEL,"200"); f.write(GROUP,"33"); f.write("proc/33/cmdline","dev.chat:push\0");
    let weak=o.sample(&f.0,100,false);
    assert!(!weak.confirmed && !o.stable_lit(&f.0));
    f.write(WINDOW,"mCurrentFocus=Window{1 u0 dev.real/.Home}");
    let live=o.sample(&f.0,200,false);
    assert_eq!(live.package.as_deref(),Some("dev.real"));assert_eq!(live.source,"window");
    f.write("proc/33/cmdline","dev.chat");f.write(PUSH,"dev.chat\nwindow\n");
    assert_eq!(o.sample(&f.0,350,false).source,"acc");
    f.remove(WINDOW);
    assert!(!o.sample(&f.0,360,true).confirmed,"forced query failed; a hint is not a fresh window");
}

#[test]
fn revoked_hint_cannot_win_after_failed_forced_window() {
    let f=Fixture::new();let mut o=Observer::default();f.write(PANEL,"9");f.write(GROUP,"32");
    f.write("proc/32/cmdline","dev.mail"); f.write(PUSH,"dev.mail\nwindow\n");
    assert!(!o.sample(&f.0,100,true).confirmed);
}

#[test]
fn contradictory_default_focus_never_confirms_an_app(){
    let f=Fixture::new();let mut o=Observer::default();f.write(PANEL,"9");f.write(GROUP,"32 33");
    f.write("proc/32/cmdline","dev.first");f.write("proc/33/cmdline","dev.next");
    f.write(INPUT,"FocusedWindows:\n displayId=0, name='abc dev.first/.Ui'\n");
    for second in ["Window{u0 dev.next/.Main}","null","Window{u0 NotificationShade}"] {
        f.write(WINDOW,&format!("mCurrentFocus=Window{{u0 dev.first/.Ui}}\nmCurrentFocus={second}\n"));
        let x=o.sample(&f.0,100,true);assert!(!x.confirmed && x.package.is_none());
    }
    f.write(WINDOW,"mCurrentFocus=Window{u0 dev.next/.Ui}\nmCurrentFocus=Window{u0 dev.next/.Ui}");
    assert_eq!(o.sample(&f.0,101,true).package.as_deref(),Some("dev.next"));
}

#[test]
fn mixed_recheck_does_not_issue_authority_or_cross_a_focus_edge(){
    let f=Fixture::new(); let mut o=Observer::default();
    f.write(GROUP,"33 34 35 36");f.write(PANEL,"99");f.write(POWER,"mWakefulness=Awake");
    for (pid,app) in [(33,"dev.daily"),(34,"com.android.systemui"),(35,"system_server"),(36,"dev.web:sandboxed_process0")] {
        f.write(&format!("proc/{pid}/cmdline"),app);
        f.write(&format!("proc/{pid}/stat"),&format!("{pid} (t) S {}103 0", "0 ".repeat(18)));
    }
    f.write(WINDOW,"mCurrentFocus=Window{f u0 dev.daily/.Ui}");
    let x=o.sample(&f.0,100,false);assert!(x.confirmed && x.source=="window");
    assert_eq!(o.window_causes(),[0,0,0,1,0]);
    assert!(!o.stable_package(&f.0,"dev.daily"));
    assert!(o.unchanged_window_group(&f.0,"dev.daily",|_|false));
    assert!(!o.unchanged_window_group(&f.0,"dev.daily",|_|true));
    f.write(PUSH,"dev.next\n");assert!(!o.unchanged_window_group(&f.0,"dev.daily",|_|false));
    f.remove(PUSH);f.remove(WINDOW);assert!(!o.sample(&f.0,450,false).confirmed);
    f.write(GROUP,"33 35");assert!(!o.sample(&f.0,850,false).confirmed);
    f.write(GROUP,"33");assert!(o.sample(&f.0,1200,false).confirmed);
    assert!(!o.stable_package(&f.0,"dev.next"));
    assert_eq!(o.window_causes(),[0,0,0,3,0]);
}

#[test]
fn released_game_power_reuse_is_bounded_and_never_authorizes_exit() {
    let f=Fixture::new();let mut o=Observer::default();
    f.write(PANEL,"80"); f.write(POWER,"mWakefulness=Awake");
    f.write(WINDOW,"mCurrentFocus=Window{u0 dev.game/.Main}");
    let game=|p:&str|p=="dev.game";
    assert!(o.released_game(&f.0,100,game).confirmed);
    f.write(POWER,"mWakefulness=Asleep");
    assert_eq!(o.released_game(&f.0,1099,game).screen_on,Some(true));
    let dark=o.released_game(&f.0,1100,game);
    assert!(!dark.confirmed && dark.screen_on==Some(false));
    f.write(POWER,"mWakefulness=Awake");assert!(o.released_game(&f.0,1500,game).confirmed);
    f.write(POWER,"mWakefulness=Asleep");f.write(WINDOW,"mCurrentFocus=Window{u0 dev.daily/.Home}");
    let exit=o.released_game(&f.0,1550,game);
    assert!(!exit.confirmed && exit.screen_on==Some(false));
    f.write(POWER,"mWakefulness=Awake");assert!(o.released_game(&f.0,1710,game).confirmed);
    f.write(PANEL,"0");f.write(POWER,"mWakefulness=Asleep");
    assert_eq!(o.released_game(&f.0,1730,game).screen_on,Some(false));
}

#[test]
fn reused_snapshot_buffers_keep_each_pid_identity_bounded() {
    let f=Fixture::new(); let mut o=Observer::default();
    f.write(PANEL,"40"); f.write(GROUP,"71 72");
    // The second, shorter cmdline must not inherit bytes from the first.
    f.write("proc/71/cmdline","com.test.game:longservice\0ignored\0");
    f.write("proc/72/cmdline","com.test.game\0");
    let first=o.sample(&f.0,1,false);
    assert_eq!(first.package.as_deref(),Some("com.test.game"));
    assert!(first.confirmed && first.screen_on==Some(true));
    assert!(!o.changed(&f.0));
    f.write("proc/71/cmdline","dev.next\0");
    assert!(o.changed(&f.0));
    assert!(o.sample(&f.0,2,false).package.is_none());
    f.write(GROUP,"72");
    assert_eq!(o.sample(&f.0,3,false).package.as_deref(),Some("com.test.game"));
}

#[test]
fn clean_overlay_target_needs_direct_window_and_torn_answer_revokes(){
    let f=Fixture::new(); f.write(GROUP,"33");f.write("proc/33/cmdline","dev.overlay");f.write(PANEL,"42");
    f.write(POWER,"mWakefulness=Awake");let mut o=Observer::default();
    let probe=|o:&mut Observer,at|o.patrol_strict(&f.0,at,false,false,|_|false,|name|name=="dev.overlay");
    f.write(WINDOW,"mCurrentFocus=Window{1 u0 dev.overlay/.A}");
    let good=probe(&mut o,100);assert!(good.confirmed);assert_eq!(good.source,"window");
    f.write(WINDOW,"mCurrentFocus=Window{1 u0 dev.other/.A}");assert!(!probe(&mut o,400).confirmed);
    f.remove(WINDOW);assert!(!probe(&mut o,600).confirmed);
}

#[test]
fn p9_unknown_power_cannot_authorize_an_app_or_waste_a_window() {
    let f=Fixture::new();let mut o=Observer::default();
    f.write(GROUP,"41 42");f.write("proc/41/cmdline","dev.one");f.write("proc/42/cmdline","dev.two");
    f.write(WINDOW,"mCurrentFocus=Window{u0 dev.one/.Main}");
    let x=o.patrol(&f.0,100,false,false,|_| false);
    assert_eq!(x.screen_on,None);assert!(!x.confirmed && x.package.is_none());
    assert_eq!(o.window_causes(),[0;5]);
    f.write(PANEL,"35");f.write(POWER,"mWakefulness=Awake");
    let y=o.patrol(&f.0,450,false,false,|_|false);
    assert_eq!(y.package.as_deref(),Some("dev.one"));assert!(y.confirmed);
}

#[test]
fn p9_failed_mixed_probes_back_off_once_but_never_cache_a_positive() {
    let f=Fixture::new();let mut o=Observer::default();
    f.write(GROUP,"31 32");f.write(PANEL,"60");f.write(POWER,"mWakefulness=Awake");
    f.write("proc/31/cmdline","dev.one");f.write("proc/32/cmdline","com.android.systemui");
    for t in [100,450,800,1150,1500,1850]{
        let x=o.patrol(&f.0,t,false,false,|_|false);
        assert!(!x.confirmed && x.package.is_none());
    }
    assert_eq!(o.window_causes()[3],3);
    f.write(WINDOW,"mCurrentFocus=Window{u0 dev.game/.Main}");
    let x=o.patrol(&f.0,1900,true,false,|p|p=="dev.game");
    assert_eq!(x.package.as_deref(),Some("dev.game"));
    f.write(WINDOW,"mCurrentFocus=Window{u0 dev.two/.Main}");
    assert_eq!(o.patrol(&f.0,2000,false,false,|_|false).package.as_deref(),Some("dev.two"));
}

#[test]
fn p9_contradictory_idle_cannot_grant_deep_sleep(){
    let f=Fixture::new();f.write(PANEL,"0");
    for suffix in ["mDeviceIdleMode=false","mDeviceIdleMode=0","mIsPowered=unknown","mInteractive=invalid"] {
        let mut o=Observer::default();
        f.write(POWER,&format!("mWakefulness=Asleep\nmDeviceIdleMode=true\n{suffix}\n"));
        assert_eq!(o.sample(&f.0,10,true).screen_on,Some(false));
        assert!(!o.deep_idle(),"{suffix}");assert!(o.dark_panel(&f.0).is_none());
    }
}

#[test]
fn p9_input_cannot_hide_conflicting_focus_on_default_display(){
    let f=Fixture::new();f.write(PANEL,"120");f.write(POWER,"mWakefulness=Awake");
    let mut o=Observer::default();
    for second in ["name='dev.game/.Main'","name='NotificationShade'","name='com.android.systemui/.Panel'","broken"]{
        f.write(INPUT,&format!("FocusedWindows:\n displayId=0, name='dev.one/.Main'\n displayId=0, {second}\n"));
        let x=o.sample(&f.0,100,true);assert!(!x.confirmed && x.package.is_none());
    }
}

#[test]
fn p10_malformed_tail_cannot_confirm_prior_focus() {
    let f=Fixture::new(); f.write(PANEL,"90");f.write(POWER,"mWakefulness=Awake");
    f.write(GROUP,"33 34");f.write("proc/33/cmdline","dev.chat");f.write("proc/34/cmdline","com.android.systemui");
    let mut o=Observer::default();
    let path=f.0.join(WINDOW);
    fs::write(&path,b"mCurrentFocus=Window{u0 dev.chat/.Main}\nmCurrentFocus=Window{u0 dev.\xff/.Other}\n").unwrap();
    let x=o.sample(&f.0,100,true);
    assert!(!x.confirmed && x.package.is_none());
    f.write(WINDOW,"mCurrentFocus=Window{u0 dev.game/.Main}\n");
    assert_eq!(o.sample(&f.0,450,true).package.as_deref(), Some("dev.game"));
}

#[test]
fn p10_live_pid_without_start_cannot_confirm_a_clean_group() {
    let f=Fixture::new(); f.write(PANEL,"90");f.write(POWER,"mWakefulness=Awake");
    f.write(GROUP,"33");f.write("proc/33/cmdline","dev.chat");
    f.write("proc/33/stat",&format!("33 (x) S {}0 1", "0 ".repeat(18)));
    let mut o=Observer::default();
    assert!(!o.sample(&f.0,100,false).confirmed);
}

#[test]
fn pace_checkpoint_vetoes_unknowns_pid_reuse_and_game_or_full_switches(){
    let f=Fixture::new();let mut o=Observer::default();
    f.write(POWER,"mWakefulness=Awake");f.write(PANEL,"42");
    f.write(WINDOW,"mCurrentFocus=Window{d u0 dev.daily/.App}");
    f.write(GROUP,"10 11 12");
    for (pid,name) in [(10,"dev.daily"),(11,"system_server"),(12,"dev.web:sandboxed_process2")] {
        f.write(&format!("proc/{pid}/cmdline"),name);
        f.write(&format!("proc/{pid}/stat"),&format!("{pid} (app) S {}100 0", "0 ".repeat(18)));
    }
    let check=|o:&Observer|o.checkpoint_lit(&f.0,"dev.daily",1400,|p|p=="dev.game");
    assert_eq!(o.sample(&f.0,1000,false).source,"window");
    assert!(check(&o));assert!(!o.checkpoint_lit(&f.0,"dev.daily",1400,|_|true));
    assert!(!o.checkpoint_lit(&f.0,"dev.daily",24000,|_|false));
    f.write("proc/10/stat",&format!("10 (app) S {}101 0", "0 ".repeat(18)));assert!(!check(&o));
    f.write("proc/12/cmdline","dev.game:svc");o.sample(&f.0,1200,false);assert!(!check(&o));
    f.write("proc/12/cmdline","dev.other");o.sample(&f.0,1250,false);assert!(!check(&o));
    f.write(GROUP,"10 11 12 13");o.sample(&f.0,1300,false);assert!(!check(&o));
    f.write(GROUP,"10 11");o.sample(&f.0,1310,false);assert!(check(&o));
    f.write(PANEL,"0");assert!(!check(&o));
    f.write(PANEL,"21");f.write(WINDOW,"mCurrentFocus=Window{d u0 dev.game/.Play}");
    let y=o.patrol(&f.0,1580,false,false,|s|s=="dev.game");assert_eq!(y.package.as_deref(),Some("dev.game"));
}

const SAME: &str="Display: mDisplayId=0\nmIsImeShowing=false\nmImeShowing=false mLastDrawn=false\nmCurrentFocus=Window{1 u0 dev.daily/.Main}\nmFocusedApp=ActivityRecord{x u0 dev.daily/.Main t32}\n* Task{x A=10352:dev.daily visible=true visibleRequested=true mode=fullscreen}\nmTopFullscreenOpaqueWindowState=Window{1 u0 dev.daily/.Main}\n";
fn mixed_fixture()->Fixture {
    let f=Fixture::new();f.write(PANEL,"75");f.write(POWER,"mWakefulness=Awake");f.write(WINDOW,SAME);
    f.write(GROUP,"31 32 33 34 35 36 37");
    for (i,name) in ["dev.daily","dev.daily","system_server","dev.web:sandboxed_process1","dev.worker:push","dev.web:sandboxed_process2","dev.accessibility:service"].iter().enumerate(){
        let pid=31+i;f.write(&format!("proc/{pid}/stat"),&format!("{pid} (task) S {}300 0", "0 ".repeat(18)));
        f.write(&format!("proc/{pid}/cmdline"),name);f.write(&format!("proc/{pid}/status"),"Uid:\t10352 10352 10352 10352\n");
    }f
}
#[test]
fn same_owner_auxiliary_is_wait_only_never_a_cached_pick(){
    let f=mixed_fixture();let mut o=Observer::default();let check=|o:&Observer|o.checkpoint_lit(&f.0,"dev.daily",1350,|_|false);
    o.sample(&f.0,600,false);assert!(!check(&o));let y=o.sample(&f.0,1000,false);assert_eq!(y.source,"window");assert!(y.confirmed && check(&o));
    assert!(!o.stable_package(&f.0,"dev.daily"));assert!(!o.unchanged_window_group(&f.0,"dev.daily",|_|false));
    assert!(!o.checkpoint_lit(&f.0,"dev.daily",1600,|_|false));
    assert!(!o.checkpoint_lit(&f.0,"dev.daily",1350,|p|p=="dev.worker"));
    f.write("proc/32/status","Uid: 10352 10352 10352 41011\n");assert!(!check(&o));
    f.write("proc/32/status","Uid: 10352 10352 10352 10352\n");f.write("proc/32/stat",&format!("32 (task) S {}303 0", "0 ".repeat(18)));assert!(!check(&o));
    f.write(WINDOW,"mCurrentFocus=Window{0 u0 dev.game/.App}");let y=o.patrol(&f.0,1500,false,false,|p|p=="dev.game");assert_eq!(y.package.as_deref(),Some("dev.game"));assert!(!o.checkpoint_lit(&f.0,"dev.daily",1850,|_|false));
    f.remove(WINDOW);let y=o.sample(&f.0,2200,false);assert!(!y.confirmed && y.package.is_none());
}
#[test]
fn protected_or_nonexclusive_evidence_cannot_extend_ambiguous_group(){
    let f=mixed_fixture();let mut o=Observer::default();
    for text in [SAME.replace("mImeShowing=false","mImeShowing=true"), SAME.replace("mIsImeShowing=","missing="), SAME.replace("A=10352:","A=10112:"),SAME.replace("u0 ","u10 "),SAME.replace("mode=fullscreen","mode=pinned"),
        SAME.replace("mode=fullscreen","mode=split-screen-primary"),SAME.replace("mFocusedApp=","oldApp="),SAME.replace("mTopFullscreenOpaqueWindowState=","gone="),
        format!("{SAME}Display #1:\n"),format!("{SAME}* Task{{x A=42:dev.other visible=true visibleRequested=true mode=fullscreen}}"),
        format!("{SAME}* Task{{x visible=true mode=unknown}}"),format!("{SAME}mCurrentFocus=Window{{2 u0 dev.other/.Main}}"),
        format!("{SAME}topResumedActivity=ActivityRecord{{u0 dev.other/.Main}}")]{
        f.write(WINDOW,&text);o.sample(&f.0,600,false);o.sample(&f.0,1000,false);assert!(!o.checkpoint_lit(&f.0,"dev.daily",1350,|_|false),"{text}");
    }
    f.write(WINDOW,SAME);
    for name in ["dev.other","dev.accessibility","dev.inputmethod","dev.camera:worker","dev.launcher","dev.game:worker","dev.incallui","dev.bad:invalid/worker",""]{
        f.write("proc/37/cmdline",name);o.invalidate();o.patrol(&f.0,600,false,false,|s|s=="dev.game");o.patrol(&f.0,1000,false,false,|s|s=="dev.game");assert!(!o.checkpoint_lit(&f.0,"dev.daily",1350,|s|s=="dev.game"),"{name}");
    }
    f.write("proc/37/cmdline","dev.accessibility:service");o.sample(&f.0,1000,true);assert!(!o.checkpoint_lit(&f.0,"dev.daily",1350,|_|false));
}

#[test]
fn idle_ime_child_needs_two_negative_flags_and_no_other_focus(){
    let f=mixed_fixture(); let mut o=Observer::default();
    f.write("proc/35/cmdline","dev.inputmethod:worker");
    for (s,want) in [(SAME.to_string(),true),
        (SAME.replace("mImeShowing=false","mImeShowing=unknown"),false),
        (SAME.replace("mIsImeShowing=false","mIsImeShowing=true"),false),
        (SAME.replace("mImeShowing=","untrusted="),false),
        (format!("{SAME}mImeShowing=false\n"),false),
        (format!("{SAME}* Task{{a A=10352:dev.daily visible=true visibleRequested=true mode=fullscreen}}"),false)]{
        f.write(WINDOW,&s);o.invalidate();o.sample(&f.0,1000,false);o.sample(&f.0,1400,false);
        assert_eq!(o.checkpoint_lit(&f.0,"dev.daily",1750,|_|false),want);
        assert!(!o.checkpoint_lit(&f.0,"dev.other",1750,|_|false));
    }
    f.write(WINDOW,SAME);f.write("proc/37/cmdline","dev.accessibility:overlay");
    o.sample(&f.0,2000,false);o.sample(&f.0,2400,false);assert!(!o.checkpoint_lit(&f.0,"dev.daily",2750,|_|false));
}

#[test]
fn dynamic_requires_fresh_exclusive_window_and_can_cancel_during_read(){
    let f=mixed_fixture();
    let fresh=||sf_foreground::FocusFence::acquire(&f.0,"dev.daily",|_|false,||true);
    let g=fresh().expect("one verified visible task");
    assert!(g.same_window(&f.0,"dev.daily",||true));
    assert!(!g.same_window(&f.0,"dev.daily",||false));
    assert!(!g.same_window(&f.0,"dev.other",||true));
    for key in ["mImeShowing=false","mIsImeShowing=false","mode=fullscreen","mCurrentFocus="]{
        f.write(WINDOW,&SAME.replace(key,"unknown"));assert!(fresh().is_none());assert!(!g.same_window(&f.0,"dev.daily",||true));
    }
    f.write(WINDOW,SAME);assert!(sf_foreground::FocusFence::acquire(&f.0,"dev.daily",|p|p=="dev.worker",||true).is_none());
    f.write("proc/31/status","Uid: 10352 10352 10352 10353");assert!(fresh().is_none());
    f.write("proc/31/status","Uid: 10352 10352 10352 10352");
    f.write("proc/31/stat",&format!("31 (task) S {}303 0", "0 ".repeat(18)));assert!(!g.stable(&f.0));
}
