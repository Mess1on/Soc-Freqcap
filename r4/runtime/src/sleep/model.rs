// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0
//! Shared transition rules. Replay supplies recorded results without effects;
//! the independent worker resolves command-dependent samples at their boundary.
use super::{
    alarm::{valid, Alarm},
    probes::{Deep, Media, Screen},
    records::{package, Board, Config, Snapshot, Wakes},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Event {
    Timer,
    Recheck,
    Exit,
    Stop,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Reply {
    Success,
    Failure,
    NotSent,
    Unsupported,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Source {
    Cmd,
    Dumpsys,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Phase {
    Waiting,
    Prepare,
    Alarm,
    Observe,
    External,
    Unavailable,
    Maintenance,
    System,
    Busy,
    Disabled,
    Idle,
}
impl Phase {
    pub(super) fn label(self) -> &'static str {
        match self {
            Self::Waiting => "waiting",
            Self::Prepare => "prepare",
            Self::Alarm => "alarm",
            Self::Observe => "observe",
            Self::External => "external",
            Self::Unavailable => "unavailable",
            Self::Maintenance => "maintenance",
            Self::System => "system",
            Self::Busy => "busy",
            Self::Disabled => "disabled",
            Self::Idle => "idle",
        }
    }
}
#[derive(Clone, Copy, Debug)]
pub(super) struct Guard {
    pub screen: Option<Screen>,
    pub charging: Option<bool>,
    pub game: Option<bool>,
}
impl Guard {
    fn dark(self) -> bool {
        self.charging == Some(false) && matches!(self.screen, Some(Screen::Dark | Screen::Busy))
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Readback {
    pub deep: Option<Deep>,
    pub force: Option<bool>,
}
#[derive(Clone, Copy, Debug)]
pub(super) struct Attempt {
    pub at: u64,
    pub guard: Guard,
    pub permitted: bool,
    pub before: Readback,
    pub reply: Reply,
    pub observed: Readback,
}
#[derive(Clone, Copy, Debug)]
pub(super) struct Identity<'a> {
    pub boot: &'a str,
    pub pid: u32,
    pub start: u64,
    pub uptime: u64,
}
// Only these operations need synchronous results. A plan's action list is
// a receipt, never a script to run a second time after an uncertain write.
pub(super) trait Effects {
    fn persist(&self, snapshot: &str) -> bool;
    fn clear(&self);
    fn release(&self, boot: &str) -> bool;
    fn preflight(&self, src: Source, before: Readback, checked: u64) -> bool;
    fn force(&self, src: Source) -> (Reply, Readback);
    fn final_sample(&self, requested: bool) -> (Guard, Readback, u64, u64);
    fn publish(&self, lease: &str) -> bool;
    fn change_white(&self, pkg: &str, add: bool) -> bool;
    fn whitelist(&self) -> Option<Vec<String>>;
    fn constants(&self, old: &str) -> bool;
    fn counters(&self) -> Board;
}
pub(super) struct Frame<'a> {
    pub live: Option<&'a dyn Effects>,
    pub now: u64,
    pub end: u64,
    pub event: Event,
    pub worker: Identity<'a>,
    pub config: &'a Config,
    pub paused: bool,
    pub no_active: bool,
    pub alarm: Alarm,
    pub guard: Guard,
    pub verify: Guard,
    pub after: Guard,
    pub first: Readback,
    pub last: Readback,
    pub enabled: [Option<bool>; 2],
    pub attempts: [Attempt; 2],
    // Each unforce has its own initial probe, then cmd and dumpsys readbacks.
    pub release: [[Option<bool>; 3]; 2],
    pub media: Media,
    pub sharing: Option<bool>,
    pub white: Option<Vec<String>>,
    pub white_after: Option<Vec<String>>,
    pub sms: Option<&'a str>,
    pub counters: Board,
    pub fail_snapshot: Option<usize>,
    pub fail_idle: bool,
    pub fifo: bool,
}
#[derive(Debug, PartialEq, Eq)]
pub(super) enum Action {
    Snapshot(String),
    Retire,
    Force(Source),
    Unforce(Source),
    ClearIdle,
    Publish(String),
    BeginEvents,
    EndEvents,
    Add(String),
    Remove(String),
    Missing(Vec<String>),
    RestoreConstants(String),
    RestoreWakeOps,
    ThawLegacy,
    RestoreAppOps,
    SaveWakes(String),
    SaveStats(String),
    SaveState(String),
}
#[derive(Debug, PartialEq, Eq)]
pub(super) enum Wake {
    Quit,
    Poll(u64),
    Events(u64),
    Fallback(u64),
}
#[derive(Debug)]
pub(super) struct Plan {
    pub actions: Vec<Action>,
    pub wake: Wake,
}

#[derive(Debug)]
pub(super) struct Model {
    pub phase: Phase,
    pub active: bool,
    pub idle: bool,
    pub pending: bool,
    pub alarm: Alarm,
    pub step: usize,
    pub next: u64,
    pub off: u64,
    pub checked: u64,
    pub doze_checked: u64,
    pub quit: bool,
    pub snapshot: Option<String>,
    pub wakes: Wakes,
    pub stats: String,
    pub state: String,
    alarm_wait: bool,
    plugged: Option<bool>,
    snap: Snapshot,
    seen: Vec<String>,
    last_media: u64,
    last_wake: u64,
    actions: Vec<Action>,
    writes: usize,
    unforces: usize,
}
impl Default for Model {
    fn default() -> Self {
        Self {
            phase: Phase::Waiting,
            active: false,
            idle: false,
            pending: false,
            alarm: Alarm::Unknown,
            step: 0,
            next: 0,
            off: 0,
            checked: 0,
            doze_checked: 0,
            quit: false,
            snapshot: None,
            wakes: Wakes::default(),
            stats: String::new(),
            state: String::new(),
            alarm_wait: false,
            plugged: None,
            snap: Snapshot::default(),
            seen: Vec::new(),
            last_media: 0,
            last_wake: 0,
            actions: Vec::new(),
            writes: 0,
            unforces: 0,
        }
    }
}
impl Model {
    pub(super) fn alarm_due(&self, now: u64) -> bool {
        if self.pending || self.off == 0 || now < self.off || now < self.checked {
            return false;
        }
        if self.active {
            self.owned() || now - self.off >= 60
        } else {
            now - self.off >= 20 && (!self.alarm_wait || now - self.checked >= 60)
        }
    }
    pub(super) fn white_due(&self, cfg: &Config, now: u64) -> bool {
        self.active
            && (now.saturating_sub(self.last_media) >= 300
                || cfg.white.iter().any(|pkg| !self.seen.contains(pkg)))
    }
    pub(super) fn counters_due(&self, now: u64, charging: Option<bool>) -> bool {
        (self.plugged == Some(true) && charging == Some(false))
            || (self.active && now.saturating_sub(self.last_wake) >= 900)
    }
    pub(super) fn owned(&self) -> bool {
        self.snap.owner.is_some()
    }
    fn clear(&mut self) {
        if self.idle {
            self.actions.push(Action::ClearIdle);
        }
        self.idle = false;
    }
    fn save(&mut self, f: &Frame<'_>) -> bool {
        self.writes += 1;
        let text = self.snap.render();
        self.actions.push(Action::Snapshot(text.clone()));
        if f.fail_snapshot == Some(self.writes) || f.live.is_some_and(|io| !io.persist(&text)) {
            return false;
        }
        self.snapshot = Some(text);
        true
    }
    fn unforce(&mut self, f: &Frame<'_>) {
        self.clear();
        if let Some(io) = f.live {
            io.clear();
        }
        let Some(boot) = self.snap.owner.as_deref() else {
            return;
        };
        let current = f.worker.boot;
        if current.is_empty() || boot.is_empty() {
            self.pending = true;
            return;
        }
        let mut state = Some(false);
        if let Some(io) = f.live {
            self.pending = !io.release(boot);
            if !self.pending {
                self.snap.owner = None;
            }
            return;
        }
        if current == boot {
            let probes = f.release[self.unforces.min(1)];
            self.unforces += 1;
            state = probes[0];
            for (src, observed) in [(Source::Cmd, probes[1]), (Source::Dumpsys, probes[2])] {
                if state != Some(true) {
                    break;
                }
                self.actions.push(Action::Unforce(src));
                state = observed;
            }
        }
        self.pending = state != Some(false);
        if !self.pending {
            self.snap.owner = None;
        }
    }
    fn remove_added(&mut self, f: &Frame<'_>) {
        let cfg = f.config;
        for p in std::mem::take(&mut self.snap.added) {
            if !cfg.white.contains(&p) {
                if f.live.is_some_and(|io| !io.change_white(&p, false)) {
                    self.snap.added.push(p);
                    continue;
                }
                self.actions.push(Action::Remove(p));
            }
        }
    }
    fn finish(&mut self, f: &Frame<'_>) {
        if self.pending || !self.snap.added.is_empty() || self.snap.constants.is_some() {
            self.pending = true;
            self.save(f);
        } else {
            self.actions.push(Action::Retire);
            self.snapshot = None;
        }
    }
    pub(super) fn recover(&mut self, f: &Frame<'_>, snap: Snapshot) -> Vec<Action> {
        self.clear();
        self.writes = 0;
        self.unforces = 0;
        self.snap = snap;
        self.snapshot = Some(self.snap.render());
        self.pending = false;
        self.unforce(f);
        if let Some(v) = self.snap.constants.take() {
            if f.live.is_some_and(|io| !io.constants(&v)) {
                self.snap.constants = Some(v);
            } else {
                self.actions.push(Action::RestoreConstants(v));
            }
        }
        self.remove_added(f);
        self.finish(f);
        std::mem::take(&mut self.actions)
    }
    fn add(&mut self, f: &Frame<'_>, pkg: &str) {
        if !package(pkg) || f.white.as_ref().is_none_or(|w| w.iter().any(|p| p == pkg)) {
            return;
        }
        let new = !self.snap.added.iter().any(|p| p == pkg);
        if new {
            self.snap.added.push(pkg.to_string());
        }
        if let Some(io) = f.live {
            if new && !self.save(f) {
                self.snap.added.pop();
                return;
            }
            if !io.change_white(pkg, true) {
                return;
            }
        }
        self.actions.push(Action::Add(pkg.to_string()));
    }
    fn wakes_save(&mut self, f: &Frame<'_>) {
        self.actions
            .push(Action::SaveWakes(self.wakes.render(f.worker.boot)));
    }
    fn wakes_update(&mut self, f: &Frame<'_>) {
        if self.wakes.update(f.counters.clone()) {
            self.wakes_save(f);
        }
    }
    fn enter(&mut self, f: &Frame<'_>) {
        self.snap = Snapshot::default();
        self.seen.clear();
        for p in f.config.white.iter().take(167) {
            self.seen.push(p.clone());
            self.add(f, p);
        }
        for p in &f.config.push {
            if !self.snap.added.contains(p) {
                self.add(f, p);
            }
        }
        if let Some(p) = f.sms.filter(|p| !f.config.white.iter().any(|w| w == p)) {
            self.add(f, p);
        }
        for p in &f.media.packages {
            if !self.snap.added.contains(p) {
                self.add(f, p);
            }
        }
        let after;
        let verified = if self.snap.added.is_empty() {
            &f.white
        } else if let Some(io) = f.live {
            after = io.whitelist();
            &after
        } else {
            &f.white_after
        };
        let missing: Vec<_> = self
            .seen
            .iter()
            .chain(&f.config.push)
            .chain(&self.snap.added)
            .filter(|p| verified.as_ref().is_none_or(|w| !w.contains(p)))
            .cloned()
            .collect();
        if !missing.is_empty() {
            self.actions.push(Action::Missing(missing));
        }
        self.save(f);
        self.doze_checked = 0;
        self.step = 0;
        self.next = 0;
        self.alarm_wait = false;
        self.actions.push(Action::BeginEvents);
        self.last_media = f.now;
        self.last_wake = f.now;
        self.wakes.run = Board::default();
        self.wakes.base = f.counters.clone();
        self.wakes_save(f);
        self.active = true;
        self.phase = Phase::Prepare;
    }
    fn maintain(&mut self, f: &Frame<'_>) {
        for p in &f.config.white {
            if !self.seen.contains(p) {
                self.seen.push(p.clone());
                self.add(f, p);
                self.save(f);
            }
        }
        if f.now.saturating_sub(self.last_media) >= 300 {
            self.last_media = f.now;
            for p in f.config.white.iter().chain(&f.config.push) {
                if f.white.as_ref().is_none_or(|w| !w.contains(p)) {
                    self.add(f, p);
                    self.save(f);
                }
            }
            for p in &f.media.packages {
                if !self.snap.added.contains(p) {
                    self.add(f, p);
                    self.save(f);
                }
            }
        }
        if f.now.saturating_sub(self.last_wake) >= 900 {
            self.last_wake = f.now;
            self.wakes_update(f);
        }
    }
    fn exit(&mut self, f: &Frame<'_>) {
        self.clear();
        self.actions.push(Action::EndEvents);
        self.unforce(f);
        self.actions.extend([
            Action::RestoreWakeOps,
            Action::ThawLegacy,
            Action::RestoreAppOps,
        ]);
        self.remove_added(f);
        // Do not delay handback for the final statistics dump.
        if let Some(io) = f.live {
            if self.wakes.update(io.counters()) {
                self.wakes_save(f);
            }
        } else {
            self.wakes_update(f);
        }
        let stats = self.wakes.stats();
        if !stats.is_empty() {
            self.stats = stats.clone();
            self.actions.push(Action::SaveStats(stats));
        }
        self.finish(f);
        self.active = false;
        self.phase = Phase::Waiting;
        self.doze_checked = 0;
        self.step = 0;
        self.next = 0;
        self.alarm_wait = false;
    }
    fn reset(&mut self, f: &Frame<'_>) {
        if self.active {
            self.exit(f);
        }
        self.alarm = Alarm::Unknown;
        self.off = 0;
        self.checked = 0;
        self.alarm_wait = false;
    }
    fn yield_alarm(&mut self, f: &Frame<'_>) {
        self.clear();
        if self.active {
            self.exit(f);
        }
        self.alarm_wait = true;
        self.phase = Phase::Alarm;
        self.checked = f.now;
    }
    fn defer(&mut self, f: &Frame<'_>, phase: Phase) -> bool {
        self.clear();
        if let Some(io) = f.live {
            io.clear();
        }
        if self.owned() {
            self.unforce(f);
            if self.pending || !self.save(f) {
                self.exit(f);
                return false;
            }
        }
        self.phase = phase;
        self.step = 0;
        self.next = self.doze_checked + 60;
        true
    }
    fn fresh(&self, at: u64) -> bool {
        valid(at) && (self.checked..=self.checked + 15).contains(&at)
    }
    fn request(&mut self, f: &Frame<'_>) -> bool {
        self.phase = Phase::System;
        let (src, enabled) = match f.enabled {
            [Some(v), _] => (Source::Cmd, v),
            [None, Some(v)] => (Source::Dumpsys, v),
            _ => return false,
        };
        if !enabled {
            self.phase = Phase::Disabled;
            return false;
        }
        if f.worker.boot.is_empty() {
            return false;
        }
        for (source, attempt) in [
            (Source::Cmd, f.attempts[0]),
            (Source::Dumpsys, f.attempts[1]),
        ] {
            if source == Source::Cmd && src == Source::Dumpsys {
                continue;
            }
            if let Some(io) = f.live {
                if !io.preflight(source, f.first, self.checked) {
                    return false;
                }
            } else if attempt.before != f.first
                || attempt.before.force != Some(false)
                || !attempt.guard.dark()
                || attempt.guard.screen != Some(Screen::Dark)
                || attempt.guard.game != Some(false)
                || !attempt.permitted
                || !self.fresh(attempt.at)
            {
                return false;
            }
            // Precommit recovery before the first request and again on fallback.
            self.snap.owner = Some(f.worker.boot.into());
            if !self.save(f) {
                self.snap.owner = None;
                return false;
            }
            self.actions.push(Action::Force(source));
            // A rejected pre-submit is not an attempted force. Never release
            // another owner's newly appeared force on that path.
            let (reply, observed) = f
                .live
                .map_or((attempt.reply, attempt.observed), |io| io.force(source));
            if reply == Reply::NotSent {
                self.snap.owner = None;
                self.save(f);
                return false;
            }
            if source == Source::Cmd && reply == Reply::Unsupported && observed.force == Some(false)
            {
                self.snap.owner = None;
                if !self.save(f) {
                    return false;
                }
                continue;
            }
            return reply == Reply::Success
                && observed.deep == Some(Deep::Idle)
                && observed.force == Some(true);
        }
        false
    }
    fn check(&mut self, f: &Frame<'_>) -> bool {
        self.doze_checked = f.now;
        self.checked = f.now;
        self.alarm = f.alarm;
        match self.alarm {
            Alarm::Ordinary | Alarm::Reminder => return self.defer(f, Phase::Observe),
            Alarm::Soon | Alarm::Unknown => {
                self.yield_alarm(f);
                return false;
            }
            Alarm::Clear | Alarm::Future => (),
        }
        let due = f.now >= self.next;
        let (Some(force), Some(st)) = (f.first.force, f.first.deep) else {
            return self.defer(f, Phase::Unavailable);
        };
        if force && !self.owned() {
            return self.defer(f, Phase::External);
        }
        if !force && self.owned() {
            self.snap.owner = None;
            if !self.save(f) {
                self.exit(f);
                return false;
            }
        }
        match st {
            Deep::Maintenance => return self.defer(f, Phase::Maintenance),
            Deep::Active => return self.defer(f, Phase::System),
            Deep::Idle => (),
            _ if !due => return self.defer(f, Phase::System),
            _ => (),
        }
        if f.media.playing != Some(false)
            || f.verify.game != Some(false)
            || f.sharing != Some(false)
        {
            return self.defer(f, Phase::Busy);
        }
        if !f.verify.dark() {
            self.exit(f);
            self.off = 0;
            return false;
        }
        if f.verify.screen == Some(Screen::Busy) {
            return self.defer(f, Phase::Busy);
        }
        if st != Deep::Idle {
            if self.owned() {
                return self.defer(f, Phase::System);
            }
            if !self.request(f) {
                return self.defer(f, self.phase);
            }
        }
        let (after, last, end, uptime) = f
            .live
            .map_or((f.after, f.last, f.end, f.worker.uptime), |io| {
                io.final_sample(st != Deep::Idle)
            });
        if st != Deep::Idle || f.live.is_some() {
            if !after.dark() {
                self.exit(f);
                self.off = 0;
                return false;
            }
            if after.screen == Some(Screen::Busy) || after.game != Some(false) {
                return self.defer(f, Phase::Busy);
            }
        }
        if last.force != Some(self.owned()) || last.deep != Some(Deep::Idle) || !self.fresh(end) {
            return self.defer(f, Phase::Unavailable);
        }
        if due {
            self.next = end + [60, 300, 1800, 3600][self.step];
            self.step = (self.step + 1).min(3);
        }
        self.phase = Phase::Idle;
        let Identity {
            pid, start, boot, ..
        } = f.worker;
        if start == 0 || pid <= 1 || boot.is_empty() {
            self.clear();
            return true;
        }
        let lease = format!(
            "idle-v1 {pid} {start} {boot} {uptime} {} {}\n",
            u8::from(self.owned()),
            self.alarm.label()
        );
        let failed = f.fail_idle || f.live.is_some_and(|io| !io.publish(&lease));
        self.actions.push(Action::Publish(lease));
        if failed {
            // No valid publication: do not hold a forced request until the
            // next maintenance window. Persist any unconfirmed release.
            return self.defer(f, Phase::Unavailable);
        } else {
            self.idle = true;
        }
        true
    }
    fn tick(&mut self, f: &Frame<'_>) {
        if !self.active {
            self.clear();
            self.phase = Phase::Waiting;
        }
        if f.event == Event::Stop || (self.active && f.event == Event::Exit) {
            self.reset(f);
            self.quit = f.event == Event::Stop;
            return;
        }
        if f.event == Event::Recheck {
            self.clear();
        }
        if self.pending {
            self.unforce(f);
            if let Some(io) = f.live {
                self.remove_added(f);
                if let Some(v) = &self.snap.constants {
                    if io.constants(v) {
                        self.snap.constants = None;
                    }
                }
                self.pending = self.owned();
                self.finish(f);
                return;
            }
            if self.pending {
                return;
            }
            self.finish(f);
        }
        if !valid(f.now) || f.now < self.checked || f.now < self.off {
            self.reset(f);
            return;
        }
        if self.plugged == Some(true) && f.guard.charging == Some(false) && f.config.enabled {
            self.wakes.total = Board::default();
            self.wakes.since = f.now;
            self.wakes.base = f.counters.clone();
            self.wakes_save(f);
        }
        self.plugged = f.guard.charging;
        if !f.config.enabled || f.paused || f.no_active {
            self.reset(f);
            self.quit = true;
            return;
        }
        if !f.guard.dark() {
            self.reset(f);
            return;
        }
        if !self.active {
            if self.off == 0 {
                self.off = f.now;
            }
            if f.now - self.off < 20 || f.guard.game != Some(false) {
                return;
            }
            if self.alarm_wait && f.now - self.checked < 60 {
                self.phase = Phase::Alarm;
                return;
            }
            self.checked = f.now;
            self.alarm = f.alarm;
            if matches!(self.alarm, Alarm::Unknown | Alarm::Soon) {
                self.yield_alarm(f);
            } else {
                self.enter(f);
            }
            return;
        }
        if (self.owned() || f.now - self.off >= 60) && !self.check(f) {
            return;
        }
        self.maintain(f);
    }
    pub(super) fn wake(&self, end: u64, fifo: bool) -> Wake {
        if self.quit {
            return Wake::Quit;
        }
        if !self.active {
            return Wake::Poll(10);
        }
        let due = if self.doze_checked == 0 {
            self.off + 60
        } else if self.next > 0 {
            self.next.min(self.doze_checked + 300)
        } else {
            self.doze_checked + 300
        };
        let wait = due.saturating_sub(end).clamp(1, 300);
        if fifo {
            Wake::Events(wait)
        } else {
            Wake::Fallback(wait.min(30))
        }
    }
    pub(super) fn advance(&mut self, f: &Frame<'_>) -> Plan {
        self.writes = 0;
        self.unforces = 0;
        self.tick(f);
        let state = self.wakes.state(
            f.config,
            self.phase.label(),
            self.active,
            self.idle,
            self.alarm,
            self.owned(),
        );
        if self.state != state {
            self.actions.push(Action::SaveState(state.clone()));
            self.state = state;
        }
        Plan {
            actions: std::mem::take(&mut self.actions),
            wake: self.wake(f.end, f.fifo),
        }
    }
}
