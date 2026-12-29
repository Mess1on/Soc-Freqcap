// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0
//! Observation-only FAS. No control paths, permission changes, or file writes.
//! Use one observer per daemon. Only the exact root `/` on Android is live.
//! Offline absolute mirrors use dev/soc_freqcap/{window_displays,window_visible,
//! surface_list,surface_latency}, plus optional Android-layout policy/proc files.
#![deny(unsafe_op_in_unsafe_fn)]

mod config;
mod frames;
mod source;
mod window;

use config::{gate, package, Gate, Mode};
use frames::{Frames, Stats};
use source::{Dump, Source};
use std::path::{Path, PathBuf};
use window::{Focus, Owner};

/// Same grammar and capacity as the reader; no second authorization path.
pub fn valid_exclusions(text: &str) -> bool {
    config::excluded(text, "").is_some()
}

/// One immutable raw configuration snapshot. Only mode parsing is reused;
/// foreground, game-list, file stamps and session checks are still live.
#[derive(Clone, Debug, Default)]
pub struct Prepared {
    raw: Box<str>,
    mode: Mode,
}

impl Prepared {
    pub fn new(raw: String) -> Self {
        Self { mode: Mode::parse(&raw), raw: raw.into_boxed_str() }
    }

    pub fn raw(&self) -> &str { &self.raw }

    /// Read-only status check. Reuse the observer's file, exclusion and package
    /// rules without polling windows, starting a session or authorizing a write.
    pub fn permits_report(&self, root: &Path, pkg: &str) -> bool {
        self.mode == Mode::Observe && package(pkg) && !pkg.starts_with("com.android.")
            && Source::new(root).is_some_and(|src| gate(&src, self.raw(), pkg).is_ok())
    }
}

/// Typed evidence; only the presentation clock and verified owner can drive the loop.
#[derive(Clone, Copy)]
pub struct Evidence<'a> {
    pub pid: i32,
    pub birth: u64,
    pub at_ms: i64,
    pub period_ns: i64,
    pub fps: i32,
    pub intervals: &'a [i64],
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Report {
    /// R3 API v2 status fragment. Append verbatim, without another newline.
    pub status: String,
    /// Last-window observation, returned at most once when leaving a game.
    pub history: Option<String>,
    /// Rounded current average, or 0 if unavailable (status uses `-`).
    pub fps_milli: i32,
    /// Estimated long intervals in the current reported window, not a control signal.
    pub jank: i32,
    pub observing: bool,
}

struct Summary {
    pkg: String,
    reason: &'static str,
    fps: i32,
    period: i64,
    stats: Stats,
    applied: bool,
}

struct Session {
    config: String,
    gate: Gate,
    leader: Option<(Owner, u64)>,
    owner: Option<Owner>,
    focus: Option<Focus>,
    layer: String,
    frames: Frames,
    at: i64,
    checked: Option<i64>,
    applied: bool,
}

impl Session {
    fn new(config: &str, gate: Gate) -> Self {
        Self {
            config: config.to_owned(), gate, leader: None, owner: None, focus: None,
            layer: String::new(), frames: Frames::default(), at: 0, checked: None, applied: false,
        }
    }

    fn sample(&mut self, source: &Source, pkg: &str, now: i64) -> Result<(), &'static str> {
        let before = source.identity(pkg).ok_or("identity")?;
        if let Some(prev) = self.checked {
            if self.leader != before { return Err("identity"); }
            let (_, boot) = source.times(now).ok_or("timeout")?;
            if now < prev || now - prev > 1000 || boot < self.at || boot - self.at > 1000 {
                return Err("timeout");
            }
        }
        self.leader = before;
        let read_focus = || {
            let text = source.dump(Dump::Displays).ok_or("timeout")?;
            window::focus(&text, pkg).ok_or("foreground")
        };
        if self.focus.is_none() { self.focus = Some(read_focus()?); }
        let initial = self.focus.as_ref().ok_or("foreground")?;
        let list = source.dump(Dump::List).ok_or("timeout")?;
        let name = window::layer(&list, initial).ok_or("layer")?;
        if !self.layer.is_empty() && name != self.layer { return Err("layer"); }
        if self.layer.is_empty() { self.layer.push_str(name); }
        let raw = source.dump(Dump::Latency(name)).ok_or("timeout")?;
        if &read_focus()? != initial { return Err("foreground"); }
        let visible = source.dump(Dump::Visible).ok_or("overlay")?;
        let owner = window::visible(&visible, initial).ok_or("overlay")?;
        if before.is_some_and(|(who, _)| who != owner) { return Err("overlay"); }
        if self.owner.is_some_and(|who| who != owner) || source.identity(pkg) != Some(before) {
            return Err("identity");
        }
        self.owner = Some(owner);
        if gate(source, &self.config, pkg).ok().as_ref() != Some(&self.gate) {
            return Err("external");
        }
        let (ns, boot) = source.times(now).ok_or("timeout")?;
        self.frames.sample(&raw, ns)?;
        self.at = boot;
        self.checked = Some(now);
        Ok(())
    }
}

#[derive(Default)]
pub struct Observer {
    root: PathBuf,
    game: Option<String>,
    session: Option<Session>,
    retry: Option<(i64, &'static str)>,
    last: Option<Summary>,
    pending_history: bool,
}

fn rate(fps: f64) -> String {
    if fps > 0.0 && fps <= 1000.0 { format!("{fps:.2}") } else { "-".into() }
}

impl Observer {
    pub fn cadence(&self) -> Option<(i64, i32)> {
        self.session.as_ref().map(|s| (s.at, s.frames.fps()))
    }

    pub fn interval_ms(&self) -> Option<i32> {
        let period = self.session.as_ref()?.frames.period();
        // Leave room for window queries before the presentation ring wraps.
        Some((period * 68 / 1_000_000).clamp(250, 410) as i32)
    }

    pub fn confirm_applied(&mut self) {
        if let Some(session) = &mut self.session { session.applied = true; }
    }

    /// Revalidate at the actual write boundary, not only when the frame was collected.
    pub fn valid_owner(&self) -> bool {
        let (Some(s), Some(game), Some(src)) = (&self.session, &self.game, Source::new(&self.root)) else { return false; };
        s.leader.is_some() && src.identity(game) == Some(s.leader)
            && gate(&src, &s.config, game).ok().as_ref() == Some(&s.gate)
            && src.times(s.at).is_some_and(|(ns, boot)| s.frames.fresh(ns) && (0..=500).contains(&(boot - s.at)))
    }

    pub fn evidence(&self) -> Option<Evidence<'_>> {
        let s = self.session.as_ref()?;
        let (leader, birth) = s.leader?;
        if s.frames.fps() == 0 {return None;}
        let source = Source::new(&self.root)?;
        let dump = source.dump(Dump::Thermal)?;
        for (key,value) in [("IsStatusOverride:","false"),("Thermal Status:","0"),("HAL Ready:","true")] {
            let mut lines=dump.lines().filter_map(|l|l.trim().strip_prefix(key));
            if lines.next()?.trim()!=value || lines.next().is_some(){return None;}
        }
        let game=self.game.as_deref()?;
        if source.identity(game)? != s.leader || gate(&source,&s.config,game).ok()? != s.gate {return None;}
        if !s.frames.fresh(source.times(s.at)?.0) { return None; }
        Some(Evidence { pid: leader.pid, birth, at_ms: s.at, fps: s.frames.fps(),
            period_ns: s.frames.period(), intervals: &s.frames.batch })
    }

    fn finish(&mut self, reason: &'static str) {
        let Some(s) = self.session.take() else { return };
        if s.owner.is_none() && s.leader.is_none() { return; }
        if let Some(pkg) = &self.game {
            self.last = Some(Summary {
                pkg: pkg.clone(), reason, fps: s.frames.fps(), period: s.frames.period(),
                stats: s.frames.stats(), applied: s.applied,
            });
            self.pending_history = true;
        }
    }

    fn history(&mut self) -> Option<String> {
        if !std::mem::take(&mut self.pending_history) { return None; }
        let s = self.last.as_ref()?;
        let (jank, lost) = if s.fps > 0 {
            (s.stats.jank.to_string(), s.stats.lost.to_string())
        } else { ("-".into(), "-".into()) };
        Some(format!(
            "fas_last_pkg={} fas_last_reason={} fas_last_fps={} fas_last_frames={} fas_last_avg={} fas_last_low={} fas_last_applied={} period_ns={} jank_est={jank} lost_est={lost}\n",
            s.pkg, s.reason, s.fps, s.stats.count, rate(s.stats.avg), rate(s.stats.low), u8::from(s.applied), s.period,
        ))
    }

    fn report(&self, mode: Mode, state: &str, reason: &str, history: Option<String>) -> Report {
        let (fps, at, stats) = self.session.as_ref().map(|s| {
            (s.frames.fps(), s.at, s.frames.stats())
        }).unwrap_or_default();
        let (pkg, last_reason, last_fps, prev) = self.last.as_ref().map(|s| {
            (s.pkg.as_str(), s.reason, s.fps, s.stats)
        }).unwrap_or(("-", "off", 0, Stats::default()));
        let enabled = i32::from(mode != Mode::Off);
        let status = format!(
            "fas_api=2\nfas_tune_api=2\nfas_fps={fps}\nfas_last_fps={last_fps}\n\
             fas_mode={enabled}\nfas_state={state}\nfas_reason={reason}\nfas_at={at}\n\
             fas_frames={}\nfas_avg={}\nfas_low={}\nfas_policy=-\nfas_base=0\nfas_target=0\nfas_actual=0\n\
             fas_effective=0\nfas_pending=0\nfas_exclusive=0\nfas_last_pkg={pkg}\nfas_last_avg={}\n\
             fas_last_low={}\nfas_last_frames={}\nfas_last_reason={last_reason}\nfas_last_applied={}\n",
            stats.count, rate(stats.avg), rate(stats.low), rate(prev.avg), rate(prev.low), prev.count,
            u8::from(self.last.as_ref().is_some_and(|s| s.applied)),
        );
        Report { status, history, fps_milli: (stats.avg * 1000.0).round() as i32, jank: stats.jank as i32, observing: state == "observe" }
    }

    fn poll(&mut self, pkg: &str, config: &str, now: i64) -> (&'static str, &'static str) {
        let Some(src) = Source::new(&self.root) else {
            self.retry = None;
            self.finish("config");
            return ("waiting", "config");
        };
        let current = match gate(&src, config, pkg) {
            Ok(current) => current,
            Err(reason) => {
                self.retry = None;
                self.finish(reason);
                return ("waiting", reason);
            }
        };
        if let Some((until, why)) = self.retry {
            if now < until { return ("cooldown", why); }
            self.retry = None;
        }
        if self.session.as_ref().is_some_and(|s| s.gate != current || s.config != config) {
            self.finish("config");
        }
        let interval = if src.live { i64::from(self.interval_ms().unwrap_or(410)) } else { 1 };
        let s = self.session.get_or_insert_with(|| Session::new(config, current));
        if s.checked.is_some_and(|prev| now >= prev && now - prev < interval) {
            return ("observe", "observe");
        }
        if let Err(why) = s.sample(&src, pkg, now) {
            self.finish(why);
            let wait = if why == "external" { 30_000 } else { 6000 };
            self.retry = Some((now.saturating_add(wait), why));
            return ("cooldown", why);
        }
        ("observe", "observe")
    }

    /// Pass the full raw configuration snapshot, not a normalized key map.
    /// `game` must be the currently eligible foreground game; pass None when
    /// not in game, suspended, handing back control or shutting down. `now_ms`
    /// is monotonic; for mirrors it also sets the presentation clock in ms.
    pub fn step(&mut self, root: &Path, config: &str, game: Option<&str>, now_ms: i64) -> Report {
        self.advance(root, config, Mode::parse(config), game, now_ms)
    }

    /// Same contract as `step`, without reparsing an unchanged snapshot.
    pub fn step_prepared(&mut self, root: &Path, config: &Prepared, game: Option<&str>, now_ms: i64) -> Report {
        self.advance(root, config.raw(), config.mode, game, now_ms)
    }

    fn advance(&mut self, root: &Path, config: &str, mode: Mode, game: Option<&str>, now_ms: i64) -> Report {
        if self.root.as_os_str() != root.as_os_str() {
            *self = Self { root: root.into(), ..Self::default() };
        }
        let game = game.filter(|p| package(p) && !p.starts_with("com.android."));
        let mut history = None;
        if self.game.as_deref() != game {
            self.finish("foreground");
            history = self.history();
            self.game = game.map(str::to_owned);
            self.retry = None;
        }
        let (state, reason) = match (mode, game) {
            (Mode::Off, _) => ("off", "off"),
            (Mode::Smart, _) => ("smart", "smart"),
            (_, None) => ("waiting", "not_game"),
            (_, Some(_)) if now_ms < 0 => ("waiting", "timeout"),
            (_, Some(pkg)) => self.poll(pkg, config, now_ms),
        };
        if mode != Mode::Observe || now_ms < 0 {
            self.finish("config");
            self.retry = None;
        }
        self.report(mode, state, reason, history)
    }
}
