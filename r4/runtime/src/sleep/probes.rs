// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0
//! Capture boundary: completed empty replies differ from failed or truncated
//! captures. No polling, path lookups, subprocesses or clock access here.
#[derive(Clone, Copy, Debug)]
pub(super) enum Probe<'a> {
    Complete(&'a str),
    Truncated,
    Timeout,
}
impl<'a> Probe<'a> {
    pub(super) fn text(self) -> Option<&'a str> {
        let Self::Complete(raw) = self else {
            return None;
        };
        let s = raw.to_ascii_lowercase();
        if [
            "\0",
            "permission denial",
            "securityexception",
            "dump timeout",
            "timed out",
            "exception occurred",
            "error dumping",
            "unknown command",
            "__ds_",
        ]
        .iter()
        .any(|v| s.contains(v))
            || (s.contains("dump of service ") && s.contains(" failed"))
        {
            None
        } else {
            Some(raw)
        }
    }
}
fn compact(s: &str) -> String {
    s.split_ascii_whitespace()
        .collect::<String>()
        .to_ascii_lowercase()
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Screen {
    Lit,
    Dark,
    Busy,
}
pub(super) fn screen(input: Probe<'_>) -> Option<Screen> {
    let mut dark = false;
    let mut busy = false;
    let mut bad = false;
    for line in input.text()?.lines() {
        let s = compact(line);
        busy |= matches!(
            s.as_str(),
            "mproximitypositive=true" | "mproximitypositive:true"
        ) || s.starts_with("proximity_screen_off_wake_lock")
            || (s.starts_with("partial_wake_lock")
                && [
                    "telecom",
                    "incall",
                    "voip",
                    "navigat",
                    "gnss",
                    "gpsprovider",
                    "tether",
                    "hotspot",
                    "mediaprojection",
                    "wifidisplay",
                    "miracast",
                    "screencast",
                ]
                .iter()
                .any(|t| s.contains(t)));
        let Some((key, value)) = s
            .strip_prefix("displaypower:")
            .unwrap_or(&s)
            .split_once(['=', ':'])
        else {
            continue;
        };
        if !matches!(
            key,
            "mwakefulness" | "minteractive" | "mscreenon" | "mscreenstate"
        ) && !(s.starts_with("displaypower:") && key == "state")
        {
            continue;
        }
        match value.split([',', ';']).next()? {
            "awake" | "dreaming" | "on" | "on_suspend" | "true" => return Some(Screen::Lit),
            "1" | "2" if key == "mwakefulness" => return Some(Screen::Lit),
            "asleep" | "dozing" | "off" | "doze" | "doze_suspend" | "false" => dark = true,
            "0" | "3" if key == "mwakefulness" => dark = true,
            _ => bad = true,
        }
    }
    (dark && !bad).then_some(if busy { Screen::Busy } else { Screen::Dark })
}
pub(super) fn panel(blank: &str, brightness: &[&str]) -> Option<Screen> {
    let mut dark = matches!(blank, "1" | "2" | "3" | "4");
    if blank == "0" {
        return Some(Screen::Lit);
    }
    for v in brightness {
        if !v.is_empty() && v.bytes().all(|c| c.is_ascii_digit()) {
            if v.parse::<u64>().ok()? > 0 {
                return Some(Screen::Lit);
            }
            dark = true;
        }
    }
    dark.then_some(Screen::Dark)
}
#[derive(Default)]
pub(super) struct PanelHistory {
    strikes: u8,
    hold: u64,
    checked: u64,
    busy: bool,
}
impl PanelHistory {
    pub(super) fn needs_system(&self, now: u64, node: Option<Screen>, verify: bool, fresh: bool) -> bool {
        if self.strikes >= 3 || node.is_none() { return true; }
        if node == Some(Screen::Lit) || now < self.hold { return false; }
        self.checked == 0 || now < self.checked || if verify {
            !fresh || now - self.checked > 2
        } else { now - self.checked >= 60 }
    }
    pub(super) fn invalidate(&mut self) { self.checked = 0; }
    pub(super) fn observe(
        &mut self,
        now: u64,
        node: Option<Screen>,
        system: Option<Screen>,
        verify: bool,
        fresh: bool,
    ) -> Option<Screen> {
        if self.strikes >= 3 || node.is_none() {
            return system;
        }
        if node == Some(Screen::Lit) {
            self.strikes = 0;
            return node;
        }
        if now < self.hold {
            return Some(Screen::Lit);
        }
        let age = now.checked_sub(self.checked)?;
        if self.checked != 0 && ((!verify && age < 60) || (verify && fresh && age <= 2)) {
            return Some(if self.busy {
                Screen::Busy
            } else {
                Screen::Dark
            });
        }
        self.checked = now;
        self.busy = system == Some(Screen::Busy);
        match system {
            Some(Screen::Lit) => {
                self.strikes += 1;
                self.hold = now.saturating_add(60);
            }
            None => self.checked = 0,
            _ => self.strikes = 0,
        }
        system
    }
}
#[derive(Debug)]
pub(super) struct Supply<'a> {
    pub name: &'a str,
    pub kind: &'a str,
    pub online: &'a str,
    pub status: &'a str,
}
pub(super) fn charging(nodes: &[Supply<'_>], services: &[Probe<'_>]) -> Option<bool> {
    let mut off = false;
    for n in nodes {
        if n.kind != "Battery" && n.online == "1" {
            return Some(true);
        }
        match n.status.trim_end_matches('\r') {
            "Charging" | "charging" | "Full" | "full" | "Not charging" | "Not Charging" => {
                return Some(true)
            }
            "Discharging" | "discharging"
                if n.kind == "Battery" || matches!(n.name, "battery" | "Battery") =>
            {
                off = true
            }
            _ => (),
        }
    }
    if off {
        return Some(false);
    }
    for raw in services.iter().filter_map(|p| p.text()) {
        let mut bad = false;
        let mut absent = 0;
        off = false;
        for line in raw.lines() {
            let s = compact(line);
            let Some((key, value)) = s.split_once(['=', ':']) else {
                continue;
            };
            let mask = match key {
                "acpowered" => 1,
                "usbpowered" => 2,
                "wirelesspowered" => 4,
                "dockpowered" => 8,
                "mispowered" | "mplugtype" => 0,
                "status" => {
                    match value {
                        "2" | "4" | "5" | "charging" | "full" | "notcharging" => return Some(true),
                        "3" | "discharging" => off = true,
                        _ => (),
                    }
                    continue;
                }
                _ => continue,
            };
            match value {
                "true" => return Some(true),
                "false" | "0" => {
                    off |= mask == 0;
                    absent |= mask;
                }
                v if !v.starts_with('0') && v.parse::<u64>().is_ok_and(|n| n > 0) => {
                    return Some(true)
                }
                _ => bad = true,
            }
        }
        if !bad && (off || absent & 7 == 7) {
            return Some(false);
        }
    }
    None
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Deep {
    Active,
    Inactive,
    Pending,
    Sensing,
    Locating,
    Quick,
    Idle,
    Maintenance,
}
impl Deep {
    pub(super) fn parse(s: &str) -> Option<Self> {
        Some(match s {
            "ACTIVE" => Self::Active,
            "INACTIVE" => Self::Inactive,
            "IDLE_PENDING" => Self::Pending,
            "SENSING" => Self::Sensing,
            "LOCATING" => Self::Locating,
            "QUICK_DOZE_DELAY" => Self::Quick,
            "IDLE" => Self::Idle,
            "IDLE_MAINTENANCE" | "MAINTENANCE" => Self::Maintenance,
            _ => return None,
        })
    }
}
fn idle_value(input: Probe<'_>, dump: bool, force: bool) -> Option<String> {
    let mut value = None;
    for line in input
        .text()?
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
    {
        let mut s = line.to_ascii_uppercase().replace(':', "=");
        if s.contains('=') {
            s = s.split('=').map(str::trim).collect::<Vec<_>>().join("=");
        }
        for token in s.split([',', ' ', '\t']).filter(|t| !t.is_empty()) {
            let v = match token.split_once('=') {
                Some(("MFORCEIDLE", v)) if force => v,
                Some(("MSTATE" | "MDEEPSTATE", v)) if !force => v,
                None if !dump && token == s => token,
                _ if dump => continue,
                _ => return None,
            };
            let v = if force {
                match v {
                    "TRUE" | "1" => "true",
                    "FALSE" | "0" => "false",
                    _ => return None,
                }
            } else {
                Deep::parse(v)?;
                v
            };
            if value.as_deref().is_some_and(|last| last != v) {
                return None;
            }
            value = Some(v.to_string());
        }
    }
    value
}
pub(super) fn idle(inputs: &[(Probe<'_>, bool)]) -> (Option<Deep>, Option<bool>) {
    let deep = inputs
        .iter()
        .find_map(|&(p, dump)| Deep::parse(&idle_value(p, dump, false)?));
    let force = inputs
        .iter()
        .find_map(|&(p, dump)| idle_value(p, dump, true)?.parse().ok());
    (deep, force)
}

pub(super) fn game(input: Probe<'_>) -> Option<bool> {
    let mut fg = None;
    let mut gp = None;
    let mut off = None;
    for (k, v) in input.text()?.lines().filter_map(|l| l.split_once('=')) {
        match k {
            "soff_game" if v == "1" => return Some(true),
            "soff_game" if v == "0" && off.is_none() => off = Some(false),
            "fg" if fg.is_none() => fg = Some(v),
            "game_pkg" if gp.is_none() => gp = Some(v),
            "fg" | "game_pkg" | "soff_game" => return None,
            _ => (),
        }
    }
    match (gp, fg) {
        (Some(p), Some(f)) => Some(!matches!(p, "" | "-") && p == f),
        _ => off,
    }
}

#[derive(Debug, Default, PartialEq, Eq)]
pub(super) struct Media {
    pub playing: Option<bool>,
    pub packages: Vec<String>,
}
fn session_count(s: &str) -> Option<u64> {
    if let Some(("mediasessions" | "sessions" | "sessioncount", n)) = s.split_once([':', '=']) {
        return n.parse().ok();
    }
    let s = s.strip_prefix("media").unwrap_or(s);
    let s = s
        .strip_prefix("sessionsstack-")
        .or_else(|| s.strip_prefix("sessionstack-"))
        .unwrap_or(s);
    let s = s.strip_prefix("have").unwrap_or(s).trim_end_matches(':');
    s.strip_suffix("sessions")
        .or_else(|| s.strip_suffix("session"))?
        .parse()
        .ok()
}
fn playback(session: &str, audio: Probe<'_>) -> Option<bool> {
    let mut count = None;
    let mut seen = 0;
    let mut started = false;
    let mut done = false;
    for line in session.lines() {
        let s = compact(line);
        if let Some(n) = session_count(&s) {
            count = Some(count.unwrap_or(0u64).checked_add(n)?);
        }
        match s.split_once([':', '=']) {
            Some(("state" | "playbackstate", "null")) if count.is_some() => seen += 1,
            Some(("state" | "playbackstate", v)) if v.starts_with("playing") => return Some(true),
            _ => (),
        }
        if let Some((_, rest)) = s.split_once("playbackstate{") {
            seen += 1;
            if rest.contains("playbackstate{") {
                return None;
            }
            match rest.strip_prefix("state=")?.split([',', '}']).next()? {
                "0" | "1" | "2" | "none" | "none(0)" | "stopped" | "stopped(1)" | "paused"
                | "paused(2)" => (),
                "3" | "playing" | "playing(3)" => return Some(true),
                _ => return None,
            }
        }
    }
    if count.map_or(seen == 0, |n| n != seen) {
        return None;
    }
    for line in audio.text()?.lines().map(str::trim) {
        let s = compact(line);
        if let Some(("actualmode" | "requestedmode" | "mmode", v)) =
            s.trim_start_matches('-').split_once(['=', ':'])
        {
            if matches!(
                v,
                "1" | "2"
                    | "3"
                    | "4"
                    | "5"
                    | "6"
                    | "mode_in_call"
                    | "mode_in_communication"
                    | "mode_ringtone"
                    | "mode_call_screening"
                    | "mode_communication_redirect"
                    | "mode_call_redirect"
            ) {
                return Some(true);
            }
        }
        if line == "players:" {
            if started {
                return None;
            }
            started = true;
            continue;
        }
        if started && !done && !line.is_empty() {
            if line.contains("ducked players piids:") {
                done = true;
                continue;
            }
            if !line.contains("AudioPlaybackConfiguration piid:") {
                return None;
            }
            match line
                .split_once(" state:")?
                .1
                .split_ascii_whitespace()
                .next()?
            {
                "idle" | "stopped" | "paused" | "released" => (),
                "started" => return Some(true),
                _ => return None,
            }
        }
    }
    done.then_some(false)
}
pub(super) fn media(sessions: Probe<'_>, audio: Probe<'_>) -> Media {
    let Some(raw) = sessions.text() else {
        return Media::default();
    };
    let packages = raw
        .lines()
        .filter(|l| l.contains("PlaybackState") && l.contains("{state=3"))
        .filter_map(|line| {
            let p = line
                .split_once("package=")?
                .1
                .split(|c: char| !c.is_ascii_alphanumeric() && !matches!(c, '.' | '_'))
                .next()?;
            (!p.is_empty()).then(|| p.to_string())
        })
        .collect();
    Media {
        playing: playback(raw, audio),
        packages,
    }
}
pub(super) fn sharing(tether: Probe<'_>, cast: Probe<'_>) -> Option<bool> {
    let mut reading = false;
    let mut done = false;
    for s in tether
        .text()?
        .lines()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        if s.starts_with("Tether state:") {
            reading = true;
            continue;
        }
        if reading {
            if s == "Upstream wanted: false" {
                reading = false;
                done = true;
                continue;
            }
            if s == "Upstream wanted: true" || s.contains(" - TetheredState - ") {
                return Some(true);
            }
            if !s.contains(" - AvailableState - ") && !s.contains(" - UnavailableState - ") {
                return None;
            }
        }
    }
    if !done || reading {
        return None;
    }
    let mut pending = false;
    let mut seen = false;
    for line in cast.text()?.lines() {
        let s = compact(line);
        let mut value = s.as_str();
        if let Some(("mediaprojection", v)) = s.split_once([':', '=']) {
            pending = true;
            value = v;
        }
        if pending && !value.is_empty() {
            if !matches!(value, "null" | "none") {
                return Some(true);
            }
            seen = true;
            pending = false;
        }
    }
    (seen && !pending).then_some(false)
}
