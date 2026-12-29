// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0
//! Synthetic replay only. The optional companion script supplies a real Shell
//! trace via a private file. Normal cargo test always exercises the Rust cases.
use super::{
    alarm::{classify, Alarm},
    model::*,
    probes::{Probe::*, *},
    records::*,
};
const NOW: u64 = 1_800_000_000;
// A Shell trace line carries the same input followed by independent expected
// results. No commands, real-time inputs, or device paths in the Rust replay.
fn trace_frame<'a>(c: &'a Config, values: &[&str]) -> Frame<'a> {
    let t = values[1].parse().unwrap();
    let kind = values[2];
    let mut f = frame(c, t);
    f.worker.uptime = 12345;
    f.first = Readback {
        force: values[3].parse().ok(),
        deep: Deep::parse(values[4]),
    };
    f.attempts[0].before = f.first;
    f.attempts[1].before = f.first;
    if f.first.deep == Some(Deep::Idle) {
        f.last = f.first;
    }
    match kind {
        "media" => f.media.playing = Some(true),
        "game" => f.verify.game = Some(true),
        "sharing" => f.sharing = Some(true),
        "lit" | "stuck" => f.guard.screen = Some(Screen::Lit),
        "plug" => f.guard.charging = Some(true),
        "power" => f.guard.charging = None,
        "soon" => f.alarm = Alarm::Soon,
        "unknown" => f.alarm = Alarm::Unknown,
        "reminder" => f.alarm = Alarm::Reminder,
        "ordinary" => f.alarm = Alarm::Ordinary,
        "future" => f.alarm = Alarm::Future,
        "disabled" => f.enabled[0] = Some(false),
        "reject" | "noop" => {
            f.attempts[0].observed = FIRST;
            f.release = [[Some(false); 3]; 2];
            if kind == "reject" {
                f.attempts[0].reply = Reply::Failure;
            }
        }
        "timeout" => f.attempts[0].reply = Reply::Failure,
        "unsupported" => {
            f.attempts[0].reply = Reply::Unsupported;
            f.attempts[0].observed = FIRST;
        }
        "natural" | "external" | "maintenance" | "lost" | "ok" | "off" => (),
        _ => panic!("unrecognized replay event {kind}"),
    }
    if kind == "stuck" {
        f.release = [[Some(true); 3]; 2];
    }
    f
}
fn writes(actions: &[Action]) -> String {
    actions
        .iter()
        .map(|a| match a {
            Action::Snapshot(s) if s.contains("dozed=1") => "snap1,",
            Action::Snapshot(_) => "snap0,",
            Action::Publish(_) => "publish,",
            Action::SaveWakes(_) => "wakes,",
            Action::SaveState(_) => "state,",
            Action::Force(Source::Cmd) => "cmd-force,",
            Action::Force(Source::Dumpsys) => "dumpsys-force,",
            Action::Unforce(Source::Cmd) => "cmd-unforce,",
            Action::Unforce(Source::Dumpsys) => "dumpsys-unforce,",
            Action::BeginEvents => "begin,",
            Action::EndEvents => "end,",
            Action::ThawLegacy => "thaw,",
            Action::RestoreWakeOps => "ops,",
            Action::RestoreAppOps => "appops,",
            // Deletions are compared by the resulting lease and snapshot below.
            Action::ClearIdle | Action::Retire => "",
            _ => panic!("unexpected write {a:?}"),
        })
        .collect()
}
#[test]
fn shell_trace() {
    let path = std::env::var_os("SFC_SLEEP_SHADOW_TRACE");
    let raw=path.as_ref().map_or_else(||format!("reset\ntick|0|ok|false|INACTIVE|enable=1;dsactive=0;dsidle=0;dsalarm=unknown;dsphase=waiting;dsforce=0;wcsince=0;dsw=;dswc=;||0|0|0|10|state,||boot={BOOT};since=0;\n"),|p|std::fs::read_to_string(p).unwrap());
    let mut m = Model::default();
    let mut lease = String::new();
    let mut ticks = 0;
    let mut alarms = 0;
    for (idx, line) in raw.lines().enumerate() {
        let values: Vec<_> = line.split('|').collect();
        if values[0] == "reset" {
            m = Model::default();
            lease.clear();
            continue;
        }
        if values[0] == "alarm" {
            alarms += 1;
            let reply = values[1].replace("\\n", "\n");
            assert_eq!(
                classify(Complete(&reply), NOW, NOW, NOW).label(),
                values[2],
                "alarm line {}: {reply}",
                idx + 1
            );
            continue;
        }
        ticks += 1;
        assert_eq!(values.len(), 14, "trace line {}: {line}", idx + 1);
        let mut c = cfg();
        if values[2] == "off" {
            c.enabled = false;
        }
        let f = trace_frame(&c, &values);
        let p = m.advance(&f);
        for action in &p.actions {
            match action {
                Action::ClearIdle => lease.clear(),
                Action::Publish(s) => lease = s.clone(),
                _ => (),
            }
        }
        let wait = match p.wake {
            Wake::Poll(t) | Wake::Events(t) | Wake::Fallback(t) => t,
            Wake::Quit => 0,
        };
        let results = [
            ("ds_state", m.state.replace('\n', ";")),
            (
                "ds_snap",
                m.snapshot.as_deref().unwrap_or("").replace('\n', ";"),
            ),
            ("step", m.step.to_string()),
            ("next", m.next.to_string()),
            ("pending", u8::from(m.pending).to_string()),
            ("wait", wait.to_string()),
            ("actions", writes(&p.actions)),
            ("idle-v1", lease.replace('\n', ";")),
            ("ds_wakes", m.wakes.render(BOOT).replace('\n', ";")),
        ];
        for ((name, value), expected) in results.into_iter().zip(&values[5..]) {
            assert_eq!(
                value,
                *expected,
                "line {} t={} kind={} field={name} plan={p:?}",
                idx + 1,
                values[1],
                values[2]
            );
        }
    }
    if path.is_some() {
        assert_eq!((alarms, ticks), (14, 135));
        eprintln!("matched {alarms} alarm captures and {ticks} Shell transitions (9 fields each)");
    }
}
const BOOT: &str = "11111111-2222-3333-4444-555555555555";
const CLEAR: &str = "Next alarm clock information: none";
const OFF: Guard = Guard {
    screen: Some(Screen::Dark),
    charging: Some(false),
    game: Some(false),
};
const FIRST: Readback = Readback {
    deep: Some(Deep::Inactive),
    force: Some(false),
};
const FORCED: Readback = Readback {
    deep: Some(Deep::Idle),
    force: Some(true),
};
const UNFORCE: [Option<bool>; 3] = [Some(true), Some(false), Some(false)];
fn frame(cfg: &Config, delta: u64) -> Frame<'_> {
    let now = NOW + delta;
    let attempt = Attempt {
        at: now,
        guard: OFF,
        permitted: true,
        before: FIRST,
        reply: Reply::Success,
        observed: FORCED,
    };
    Frame {
        live: None,
        now,
        end: now,
        event: Event::Timer,
        worker: Identity {
            boot: BOOT,
            pid: 1234,
            start: 123,
            uptime: 12345 + delta,
        },
        config: cfg,
        paused: false,
        no_active: false,
        alarm: Alarm::Clear,
        guard: OFF,
        verify: OFF,
        after: OFF,
        first: FIRST,
        last: FORCED,
        enabled: [Some(true); 2],
        attempts: [attempt; 2],
        release: [UNFORCE; 2],
        media: Media {
            playing: Some(false),
            packages: vec![],
        },
        sharing: Some(false),
        white: Some(vec!["dev.keep".into()]),
        white_after: Some(vec!["dev.keep".into()]),
        sms: None,
        counters: Board::default(),
        fail_snapshot: None,
        fail_idle: false,
        fifo: true,
    }
}
fn cfg() -> Config {
    Config::parse("enable=1\nwhite=dev.keep\n")
}
fn prepared(c: &Config) -> Model {
    let mut m = Model::default();
    for t in [0, 19, 20, 59] {
        let p = m.advance(&frame(c, t));
        assert_eq!(m.active, t >= 20);
        assert!(!m.owned());
        if t == 20 {
            assert_eq!(p.wake, Wake::Events(40));
        }
    }
    m
}
fn requested(actions: &[Action]) -> bool {
    actions.iter().any(|a| matches!(a, Action::Force(_)))
}
fn released(actions: &[Action]) -> bool {
    actions.iter().any(|a| matches!(a, Action::Unforce(_)))
}

#[test]
fn alarm_sources_clocks_and_pending_proof() {
    use Alarm::*;
    let scan = |s: &str| classify(Complete(s), NOW, NOW, NOW);
    for (s,want) in [
        ("Next alarm clock information:\n user:0 pendingSend:false time:1800000060000",Soon),
        ("mNextAlarmClockForUser={0=AlarmClockInfo{triggerTime=1800003600000}}",Future),
        ("mNextAlarmClockForUser={0=none, 10=AlarmClockInfo{triggerTime=1800001800000}}",Soon),
        ("Next alarm clock information:\n user:0 pendingSend:true time:1800003600000",Unknown),
        ("Next alarm clock information: none\nScheduled user wakeups:\n 1 user wakeups scheduled:\n userId: 10, userStartTime: +15m0s0ms",Soon),
        ("Next alarm clock information: none\nScheduled user wakeups:\n 1 user wakeups scheduled:",Unknown),
        ("Next alarm clock information: none\nRTC_WAKEUP #1: Alarm{a type 0 origWhen 1800000060000 whenElapsed 123 dev.sync} flags 0x8",Clear),
        ("Next alarm clock information: none\nPermission Denial: alarm",Unknown),
        ("Next alarm clock information: 1800001800001",Future),
        ("Next alarm clock information: 1799999999",Unknown),
        ("Next alarm clock information: 18000000600",Unknown),
        ("Next alarm clock information:",Unknown),
        ("Next alarm clock information: none\nRTC_WAKEUP #1: Alarm{a type 0 origWhen 1800003600000 whenElapsed 123 dev.reminder} flags 0x0",Reminder),
        ("Next alarm clock information: none\nRTC_WAKEUP #1: Alarm{a type 0 origWhen 1800003600000 whenElapsed 123 dev.reminder} flags 0x4",Future),
        ("Next alarm clock information: none\nTop Alarms:\nRTC_WAKEUP #1: Alarm{a type 0 origWhen 1800000060000 whenElapsed 123 dev.reminder}",Clear),
    ] {assert_eq!(scan(s),want,"{s}");}
    for pkg in [
        "com.bbk.clock",
        "com.miui.alarm",
        "com.android.deskclock",
        "com.coloros.alarmclock",
    ] {
        assert_eq!(scan(&format!("{CLEAR}\nRTC_WAKEUP #1: Alarm{{a type 0 origWhen 1800000060000 whenElapsed 123 {pkg}}} flags 0x8")),Soon);
    }
    let users=format!("{CLEAR}\nScheduled user wakeups:\n2 user wakeups scheduled:\nuserId: 0, userStartTime: +1d2h3m4s5ms\nuserId: 10, userStartTime: +30m1ms");
    assert_eq!(scan(&users), Future);
    assert_eq!(scan(&users.replace("10,", "0,")), Unknown);
    assert_eq!(scan(&users.replace("30m1ms", "1m2h")), Unknown);
    let pending="nowRTC=1800000000000 nowELAPSED=100\nNext alarm clock information:\n1 pending alarm:\nRTC_WAKEUP #1: Alarm{a type 0 origWhen 1800000060000 whenElapsed 123 dev.sync}\ntype=RTC_WAKEUP origWhen=1800000060000 flags=0x8\nLazyAlarmStore stats:\nPending user blocked background alarms:\nnone\nPending alarms per uid: []\nApp Alarm History:\nAlarm Stats:";
    assert_eq!(scan(pending), Clear);
    assert_eq!(scan(&pending.replace("flags=0x8", "flags=?")), Ordinary);
    assert_eq!(scan(&pending.replace("1 pending", "2 pending")), Unknown);
    assert_eq!(
        scan(&pending.replace("nowRTC=1800000000", "nowRTC=1800001000")),
        Unknown
    );
    assert_eq!(scan(&pending.replace("dev.sync", "dev.reminder")), Soon);
    for (p, start, end, prev) in [
        (Timeout, NOW, NOW, NOW),
        (Truncated, NOW, NOW, NOW),
        (Complete(CLEAR), NOW, NOW + 11, NOW),
        (Complete(CLEAR), NOW, NOW, NOW + 1),
        (Complete(CLEAR), NOW, NOW - 1, NOW),
        (Complete(CLEAR), 0, 0, 0),
    ] {
        assert_eq!(classify(p, start, end, prev), Unknown);
    }
}
#[test]
fn screen_power_and_current_scene() {
    for lock in [
        "PARTIAL_WAKE_LOCK GPSProvider",
        "PARTIAL_WAKE_LOCK Navigation",
        "PROXIMITY_SCREEN_OFF_WAKE_LOCK",
    ] {
        assert_eq!(
            screen(Complete(&format!("mWakefulness=Dozing\n{lock}"))),
            Some(Screen::Busy)
        );
    }
    assert_eq!(
        screen(Complete("Display Power: state=DOZE_SUSPEND")),
        Some(Screen::Dark)
    );
    assert_eq!(
        screen(Complete("mWakefulness:3\nmInteractive=true")),
        Some(Screen::Lit)
    );
    assert_eq!(screen(Truncated), None);
    assert_eq!(panel("1", &["0", "11"]), Some(Screen::Lit));
    let mut cache = PanelHistory::default();
    for t in [NOW, NOW + 60, NOW + 120] {
        assert_eq!(
            cache.observe(t, panel("1", &[]), Some(Screen::Lit), false, false),
            Some(Screen::Lit)
        );
    }
    assert_eq!(
        cache.observe(NOW + 121, panel("0", &[]), Some(Screen::Dark), false, false),
        Some(Screen::Dark)
    );
    let battery = Supply {
        name: "battery",
        kind: "Battery",
        online: "1",
        status: "Discharging\r",
    };
    assert_eq!(charging(std::slice::from_ref(&battery), &[]), Some(false));
    assert_eq!(
        charging(
            &[
                battery,
                Supply {
                    name: "usb",
                    kind: "USB",
                    online: "1",
                    status: ""
                }
            ],
            &[]
        ),
        Some(true)
    );
    assert_eq!(
        charging(&[], &[Complete("AC powered: false\nUSB powered: false")]),
        None
    );
    assert_eq!(
        charging(&[], &[Timeout, Complete("mPlugType=0")]),
        Some(false)
    );
    assert_eq!(
        charging(&[], &[Complete("status:3\nmIsPowered=true")]),
        Some(true)
    );
    assert_eq!(game(Complete("fg=dev.game\ngame_pkg=dev.game")), Some(true));
    assert_eq!(game(Complete("soff_game=1\nfg=-")), Some(true));
    assert_eq!(game(Complete("fg=-\ngame_pkg=-")), Some(false));
    assert_eq!(game(Truncated), None);
    assert_eq!(
        idle(&[
            (Timeout, false),
            (
                Complete("mDeepState : INACTIVE mLightState=IDLE mForceIdle=false"),
                true
            )
        ]),
        (Some(Deep::Inactive), Some(false))
    );
    assert_eq!(
        idle(&[(
            Complete("mState=IDLE mDeepState=ACTIVE mLightState=IDLE"),
            true
        )]),
        (None, None)
    );
    assert_eq!(
        idle(&[
            (Complete("IDLE_MAINTENANCE"), false),
            (Complete("true"), false)
        ]),
        (Some(Deep::Maintenance), Some(true))
    );
}
#[test]
fn session_counts_audio_and_sharing() {
    let zero = Complete("Sessions Stack - have 0 sessions:");
    let quiet = Complete("players:\n ducked players piids:\n- Actual mode = MODE_NORMAL");
    assert_eq!(media(zero, quiet).playing, Some(false));
    assert_eq!(
        media(
            zero,
            Complete("players:\n ducked players piids:\n- Actual mode = MODE_IN_COMMUNICATION")
        )
        .playing,
        Some(true)
    );
    assert_eq!(
        media(
            Complete("Media Sessions Stack - 1 session:\nstate=null"),
            quiet
        )
        .playing,
        Some(false)
    );
    assert_eq!(
        media(
            Complete("Media Sessions Stack - 2 sessions:\nstate=null"),
            quiet
        )
        .playing,
        None
    );
    assert_eq!(media(zero, Timeout).playing, None);
    let music = media(
        Complete("package=dev.play PlaybackState {state=3, speed=1}"),
        quiet,
    );
    assert_eq!(music.packages, ["dev.play"]);
    assert_eq!(music.playing, Some(true));
    let tether = Complete(
        " Tether state:\n wlan0 - AvailableState - lastError = 0\n Upstream wanted: false",
    );
    assert_eq!(
        sharing(tether, Complete("Media Projection:\n null")),
        Some(false)
    );
    assert_eq!(
        sharing(tether, Complete("Media Projection: active")),
        Some(true)
    );
    assert_eq!(sharing(tether, Truncated), None);
    assert_eq!(
        sharing(
            Complete("Tether state:\nwlan0 - TetheredState - lastError = 0"),
            Timeout
        ),
        Some(true)
    );
}
#[test]
fn whitelist_snapshot_boards_and_exact_contracts() {
    let c = Config::parse(
        "enable=1\nwhite=dev.keep # protect\nnice=dev.nice\npush=dev.push:p\npush=dev.push:q\n",
    );
    assert_eq!(c.push, ["dev.push"]);
    assert_eq!(c.nice, ["dev.nice"]);
    assert!(!Config::parse("enable=1\nenable=0").enabled);
    assert_eq!(
        whitelist(Complete("Whitelist:\nuser,dev.keep,10001\ndev.bare")).unwrap(),
        ["dev.keep", "dev.bare"]
    );
    assert_eq!(whitelist(Timeout), None);
    let mut m = Model::default();
    m.advance(&frame(&c, 0));
    let mut f = frame(&c, 20);
    f.sms = Some("dev.sms");
    f.media.packages.push("dev.music".into());
    f.counters = Board::collect(Complete(
        "  Top Alarms:\n4 wakeups 5 alarms: u0a1:dev.keep\nAlarm Stats:",
    ));
    let p = m.advance(&f);
    assert!(p.actions.contains(&Action::Missing(vec![
        "dev.push".into(),
        "dev.push".into(),
        "dev.sms".into(),
        "dev.music".into()
    ])));
    let text = "added=dev.push\nadded=dev.sms\nadded=dev.music\ndozed=0\n";
    assert_eq!(m.snapshot.as_deref(), Some(text));
    assert_eq!(Snapshot::parse(Complete(text)).unwrap().render(), text);
    assert_eq!(m.state,"enable=1\ndsactive=1\ndsidle=0\ndsalarm=clear\ndsphase=prepare\ndsforce=0\nwcsince=0\ndsw=\ndswc=\n");
    let mut exit = frame(&c, 30);
    exit.event = Event::Exit;
    exit.counters=Board::collect(Complete("Top Alarms:\n1,000 wakeups 6 alarms: u0a1:dev.keep\n2 wakeups 2 alarms: dev.keep\nAlarm Stats:\n7 wakeups 7 alarms: dev.keep"));
    let p = m.advance(&exit);
    assert!(p.actions.contains(&Action::Remove("dev.push".into())));
    assert!(!p.actions.contains(&Action::Remove("dev.keep".into())));
    assert_eq!(m.stats, "A dev.keep=998\n");
    assert_eq!(
        m.wakes.render(BOOT),
        format!("boot={BOOT}\nsince=0\nA dev.keep=998\nS dev.keep=998\n")
    );
    assert!(m
        .state
        .ends_with("dsw=dev.keep:998:1\ndswc=dev.keep:998:1\n"));
    assert!(!m.wakes.update(f.counters));
    assert_eq!(Wakes::load(&m.wakes.render(BOOT), "other", NOW).since, 0);
    assert_eq!(
        Wakes::load(&m.wakes.render(BOOT), BOOT, NOW).total,
        m.wakes.total
    );
}
#[test]
fn ladder_events_and_release_before_cleanup() {
    let c = cfg();
    let mut m = prepared(&c);
    let mut t = 60;
    for (i, interval) in [60, 300, 1800, 3600, 3600].into_iter().enumerate() {
        let mut f = frame(&c, t);
        if i > 0 {
            f.first = FORCED;
        }
        let p = m.advance(&f);
        assert_eq!(m.next, t + NOW + interval);
        assert!(m.idle && m.owned());
        assert_eq!(requested(&p.actions), i == 0);
        assert_eq!(p.wake, Wake::Events(interval.min(300)));
        if i == 0 {
            assert!(
                matches!(&p.actions[..],[Action::Snapshot(s),Action::Force(Source::Cmd),Action::Publish(_),Action::SaveState(_)] if s==&format!("dozed=1\nboot={BOOT}\n"))
            );
        }
        t += interval;
    }
    let mut f = frame(&c, t - 3000);
    f.first = FORCED;
    f.event = Event::Recheck;
    f.fifo = false;
    let p = m.advance(&f);
    assert_eq!(p.wake, Wake::Fallback(30));
    assert_eq!(m.next, t + NOW);
    assert_eq!(p.actions[0], Action::ClearIdle);
    f.event = Event::Exit;
    assert!(matches!(
        &m.advance(&f).actions[..],
        [
            Action::ClearIdle,
            Action::EndEvents,
            Action::Unforce(Source::Cmd),
            Action::RestoreWakeOps,
            Action::ThawLegacy,
            Action::RestoreAppOps,
            Action::Retire,
            Action::SaveState(_)
        ]
    ));
    assert!(!m.active && !m.owned());
}
#[test]
fn every_guard_and_request_race() {
    let c = cfg();
    for i in 0..22 {
        let mut m = prepared(&c);
        let mut f = frame(&c, 60);
        match i {
            0 => f.paused = true,
            1 => f.guard.charging = Some(true),
            2 => f.guard.charging = None,
            3 => f.guard.screen = None,
            4 => f.alarm = Alarm::Unknown,
            5 => f.alarm = Alarm::Reminder,
            6 => f.alarm = Alarm::Ordinary,
            7 => f.first.deep = Some(Deep::Maintenance),
            8 => f.first = FORCED,
            9 => f.first.force = None,
            10 => f.verify.game = Some(true),
            11 => f.media.playing = None,
            12 => f.sharing = Some(true),
            13 => f.verify.screen = Some(Screen::Busy),
            14 => f.enabled[0] = Some(false),
            15 => f.attempts[0].at += 16,
            16 => f.attempts[0].before = FORCED,
            17 => f.attempts[0].permitted = false,
            18 => f.fail_snapshot = Some(1),
            19 => f.no_active = true,
            20 => f.guard.screen = Some(Screen::Lit),
            _ => f.now = NOW,
        }
        let p = m.advance(&f);
        assert!(
            !m.idle && !m.owned() && !requested(&p.actions) && !released(&p.actions),
            "guard {i}: {p:?}"
        );
    }
    for i in 0..6 {
        let mut m = prepared(&c);
        let mut f = frame(&c, 60);
        match i {
            0 => f.attempts[0].reply = Reply::Failure,
            1 => f.attempts[0].observed.deep = Some(Deep::Active),
            2 => f.after.charging = Some(true),
            3 => f.last.deep = None,
            4 => f.end += 16,
            _ => f.after.screen = Some(Screen::Lit),
        }
        let p = m.advance(&f);
        assert!(requested(&p.actions) && released(&p.actions) && !m.idle && !m.owned());
    }
    let mut m = prepared(&c);
    let mut f = frame(&c, 60);
    f.first.deep = Some(Deep::Idle);
    f.last = f.first;
    f.alarm = Alarm::Future;
    let p = m.advance(&f);
    assert!(m.idle && !m.owned() && !requested(&p.actions));
    f.event = Event::Stop;
    let p = m.advance(&f);
    assert_eq!(p.wake, Wake::Quit);
    assert!(!released(&p.actions));
}
#[test]
fn retry_and_crash_recovery() {
    let c = cfg();
    let mut m = prepared(&c);
    let mut f = frame(&c, 60);
    f.alarm = Alarm::Soon;
    m.advance(&f);
    assert_eq!(m.phase, Phase::Alarm);
    m.advance(&frame(&c, 119));
    assert_eq!(m.phase, Phase::Alarm);
    m.advance(&frame(&c, 120));
    assert_eq!(m.phase, Phase::Prepare);
    f = frame(&c, 121);
    f.attempts[0].reply = Reply::Unsupported;
    f.attempts[0].observed = FIRST;
    let p = m.advance(&f);
    assert!(m.owned() && m.idle);
    assert!(p.actions.contains(&Action::Force(Source::Dumpsys)));
    let text = m.snapshot.clone().unwrap();
    f.event = Event::Exit;
    f.release = [[Some(true); 3]; 2];
    m.advance(&f);
    assert!(m.pending && m.owned());
    assert_eq!(m.snapshot.as_deref(), Some(text.as_str()));
    m.advance(&frame(&c, 122));
    assert!(!m.owned() && !m.pending && m.snapshot.is_none());
    for (boot, expect_release, pending) in [
        (BOOT, true, false),
        ("other", false, false),
        ("", false, true),
    ] {
        let mut m = Model::default();
        let mut f = frame(&c, 123);
        f.worker.boot = boot;
        let a = m.recover(&f, Snapshot::parse(Complete(&text)).unwrap());
        assert_eq!(released(&a), expect_release);
        assert_eq!(m.pending, pending);
    }
    assert!(Snapshot::parse(Complete("dozed=1\n")).is_none());
    assert!(Snapshot::parse(Complete("dozed=1\nboot=x\nboot=y\n")).is_none());
    let snap = Snapshot::parse(Complete(
        "constants=@none\nadded=dev.keep\nadded=dev.tmp\ndozed=0\n",
    ))
    .unwrap();
    assert_eq!(
        m.recover(&f, snap),
        [
            Action::RestoreConstants("@none".into()),
            Action::Remove("dev.tmp".into()),
            Action::Retire
        ]
    );
}

#[test]
fn vendor_wall_clock_annotation_is_not_part_of_epoch() {
    let sample = "nowRTC=1800000000000=2027-01-15 08:00:00.000 nowELAPSED=123456\nNext alarm clock information: none\n";
    let scan = |s: &str| classify(Complete(s), NOW, NOW, NOW);
    assert_eq!(scan(sample), Alarm::Clear);
    assert_eq!(scan(&sample.replace("none", "1800000060000")), Alarm::Soon);
    assert_eq!(scan(&sample.replace("1800000000000", "1800000010001")), Alarm::Unknown);
    assert_eq!(scan(&sample.repeat(2)), Alarm::Unknown);
}

#[test]
fn executor_precommit_and_live_readback_are_ordered() {
    use std::cell::RefCell;
    struct Mock(RefCell<Vec<&'static str>>, &'static str);
    impl Effects for Mock {
        fn persist(&self, s:&str)->bool {
            let owns = s.contains("dozed=1\n");
            self.0.borrow_mut().push(if owns {"intent"} else {"saved"});
            !owns || self.1!="disk"
        }
        fn clear(&self) {self.0.borrow_mut().push("clear");}
        fn release(&self, boot:&str)->bool {
            assert_eq!(boot,BOOT);self.0.borrow_mut().push("release");self.1!="stuck"
        }
        fn preflight(&self,_:Source,_:Readback,_:u64)->bool {
            self.0.borrow_mut().push("preflight");self.1!="changed"
        }
        fn force(&self,_:Source)->(Reply,Readback){
            assert_eq!(self.0.borrow().last(),Some(&"intent"));
            self.0.borrow_mut().push("submit");
            (match self.1 {"timeout"=>Reply::Failure,"revoked"=>Reply::NotSent,_=>Reply::Success},FORCED)
        }
        fn final_sample(&self,_:bool)->(Guard,Readback,u64,u64){
            self.0.borrow_mut().push("readback");
            let mut g=OFF;
            if self.1=="screen" {g.screen=Some(Screen::Lit);}
            (g,FORCED,NOW+if self.1=="late" {76} else {61},987)
        }
        fn publish(&self,lease:&str)->bool {
            assert_eq!(lease,format!("idle-v1 1234 123 {BOOT} 987 1 clear\n"));
            self.0.borrow_mut().push("publish");self.1!="lease"
        }
        fn change_white(&self,_:&str,_:bool)->bool {panic!("unexpected whitelist write")}
        fn whitelist(&self)->Option<Vec<String>> {None}
        fn constants(&self,_:&str)->bool {false}
        fn counters(&self)->Board {Board::default()}
    }
    let c=cfg();
    for fault in ["ok","changed","revoked","disk","timeout","screen","late","lease","stuck"] {
        let io=Mock(RefCell::default(),fault);
        let mut m=prepared(&c);let mut f=frame(&c,60);f.live=Some(&io);
        m.advance(&f);
        assert_eq!(m.idle,matches!(fault,"ok"|"stuck"),"{fault}");
        if matches!(fault,"ok"|"stuck") {
            assert_eq!(*io.0.borrow(),["preflight","intent","submit","readback","publish"]);
            f.event=Event::Exit;m.advance(&f);
            assert!(!m.idle);assert_eq!(m.pending,fault=="stuck");
        }
        let calls=io.0.borrow();
        if matches!(fault,"disk"|"changed") {assert!(!calls.contains(&"submit"));}
        if matches!(fault,"disk"|"changed"|"revoked") {assert!(!calls.contains(&"release"));}
        if matches!(fault,"timeout"|"late"|"screen"|"ok"|"stuck") {
            assert!(calls.iter().position(|s|*s=="clear").unwrap()<calls.iter().position(|s|*s=="release").unwrap());
        }
    }
}
