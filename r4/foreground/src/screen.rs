// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0
use crate::{query::Query, root::Root};

const PANELS: [&str; 6] = [
    "sys/class/backlight/panel0-backlight/brightness",
    "sys/class/backlight/panel0-backlight/actual_brightness",
    "sys/class/leds/lcd-backlight/brightness",
    "sys/class/backlight/panel/brightness",
    "sys/class/backlight/panel/actual_brightness",
    "sys/class/graphics/fb0/blank",
];

fn read(root: &Root, path: &str) -> Option<bool> {
    let text = root.text(path, 32).ok()?;
    let digits = text.trim();
    if !digits.bytes().all(|b| b.is_ascii_digit()) { return None; }
    let level: u32 = digits.parse().ok()?;
    if path.ends_with("/blank") { (level <= 4).then_some(level == 0) }
    else { Some(level > 0) }
}

fn wakefulness(s: &str) -> Option<bool> {
    let body = s.strip_prefix("mWakefulness")?.trim_start().strip_prefix([':', '='])?.trim_start();
    let value = body.split([',', ';', ' ', '\t']).next()?;
    match value.to_ascii_lowercase().as_str() {
        "awake" | "dreaming" | "1" | "2" => Some(true),
        "asleep" | "dozing" | "0" | "3" => Some(false),
        _ => None,
    }
}

fn power(root: &Root, panel: Option<&DarkPanel>) -> (Option<bool>, bool) {
    let (mut state, mut idle, mut veto) = (None, false, false);
    let success = Query::Power.guarded(root, |s| {
        if let Some(lit) = wakefulness(s) { state = Some(lit || state == Some(true)); }
        if let Some((key, val)) = s.split_once(['=', ':']) {
            match (key.trim(), val.trim()) {
                ("mDeviceIdleMode", "true" | "1") => idle = true,
                ("mDeviceIdleMode", "false" | "0") => veto = true,
                ("mDeviceIdleMode", _) => veto = true,
                ("mIsPowered" | "mProximityPositive" | "mInteractive", "false" | "0") => {},
                ("mIsPowered" | "mProximityPositive" | "mInteractive", _) => veto = true,
                _ => {}
            }
        }
        if s.starts_with("PROXIMITY_SCREEN_OFF_WAKE_LOCK") { veto = true; }
        if s.starts_with("PARTIAL_WAKE_LOCK") {
            let lock = s.to_ascii_lowercase();
            veto |= ["telecom", "incall", "voip", "navigat", "gnss", "gpsprovider", "tether", "hotspot",
                     "mediaprojection", "wifidisplay", "miracast", "screencast"].iter().any(|tag| lock.contains(tag));
        }
    }, || panel.is_none_or(DarkPanel::dark));
    (state.filter(|_| success), success && idle && !veto && state == Some(false))
}

#[derive(Default)]
pub(crate) struct Screen {
    selected: Option<String>,
    mismatch: u8,
    // A bad backlight is not a permanent ban. Re-probe after a cooldown,
    // then require two *independent* power RPCs agreeing with the same path.
    retry: i64,
    candidate: Option<(String,bool,i64)>,
    checked: Option<i64>,
    confirmed_awake: bool,
    ticks: u8,
    last_raw: Option<bool>,
    pub on: Option<bool>,
    pub deep: bool,
}

impl Screen {
    pub fn invalidate(&mut self) {
        self.candidate = None;
        self.checked = None;
        self.confirmed_awake = false;
        self.selected = None;
        self.on = None;
        self.deep = false;
    }

    fn signal(&mut self, root: &Root, now:i64) -> Option<bool> {
        if self.mismatch >= 3 && now < self.retry { return None; }
        if let Some(path) = &self.selected {
            if let Some(lit) = read(root, path) { return Some(lit); }
            self.candidate=None;self.checked=None;self.deep=false;
        }
        self.selected = None;
        for path in PANELS {
            if let Some(value) = read(root, path) {
                self.selected = Some(path.into());
                return Some(value);
            }
        }
        for name in root.panels() {
            let path = format!("sys/class/backlight/{name}/brightness");
            if let Some(value) = read(root, &path) {
                self.selected = Some(path);
                return Some(value);
            }
        }
        None
    }

    pub fn dark_panel(&self, root: &Root) -> Option<DarkPanel> {
        if self.on != Some(false) || self.last_raw != Some(false) || self.mismatch != 0 { return None; }
        let path = self.selected.as_deref()?;
        let panel = DarkPanel { file: root.file(path).ok()?, blank: path.ends_with("/blank") };
        panel.dark().then_some(panel)
    }

    /// Read-only dark veto used by `Observer::idle_dark_hint`. Only the
    /// already selected fast panel is re-read; any missing/changed/mismatched
    /// state denies. It never runs a power RPC and never mutates the state.
    pub(crate) fn trusted_dark(&self, root: &Root) -> bool {
        if self.on != Some(false) || self.last_raw != Some(false) || self.mismatch != 0 { return false; }
        let Some(path) = self.selected.as_deref() else { return false };
        read(root, path) == Some(false)
    }

    pub fn deep_idle(&self) -> bool { self.deep && self.on == Some(false) }

    pub fn stable_lit(&self) -> bool {
        self.on==Some(true) && self.last_raw==Some(true) && self.selected.is_some() && self.mismatch==0
    }

    pub fn pace_lit(&self,now:i64)->bool {
        self.stable_lit() && self.confirmed_awake && self.ticks<59
            && self.checked.is_some_and(|t|(0..21_000).contains(&now.saturating_sub(t)))
    }
    pub fn recent_awake(&self,now:i64)->bool {
        self.stable_lit() && self.confirmed_awake
            && self.checked.is_some_and(|t|(0..1000).contains(&now.saturating_sub(t)))
    }

    pub fn changed(&self, root: &Root) -> bool {
        self.selected.as_ref().is_some_and(|path| read(root, path) != self.last_raw)
    }

    pub fn still_dark(&mut self, root: &Root, now: i64) -> bool {
        // A transition or loss of a known panel must trigger full observation.
        // Reuse the fresh signal only within this call, never across a power RPC.
        let raw = match &self.selected {
            Some(path) => {
                let value = read(root, path);
                if value.is_none() || value != self.last_raw { return false; }
                value
            }
            None => self.signal(root,now),
        };
        self.update(root, now, false, raw) == Some(false)
    }

    pub fn sample(&mut self, root: &Root, now: i64, force: bool) -> Option<bool> {
        let raw = self.signal(root,now);
        self.update(root, now, force, raw)
    }

    fn update(&mut self, root: &Root, now: i64, force: bool, raw: Option<bool>) -> Option<bool> {
        self.ticks = self.ticks.saturating_add(1);
        let (period, max_ticks) = match (raw, self.on) {
            (Some(true), Some(true)) => (23_000, 60),
            (Some(false), Some(false)) => (10_000, 6),
            (None, _) => (1_000, 6),
            _ => (1_000, 1),
        };
        let due = !self.checked.is_some_and(|at| (0..period).contains(&now.saturating_sub(at)));
        if force || due || raw != self.last_raw || self.ticks >= max_ticks {
            self.checked = Some(now);
            self.ticks = 0;
            let panel = self.dark_panel(root);
            let (answer, deep) = power(root, panel.as_ref());
            self.deep = deep;
            self.confirmed_awake = answer==Some(true) && raw==Some(true);
            // A transition while the service was answering cannot certify
            // darkness. Let the next sample re-read both sources.
            if self.selected.as_ref().is_some_and(|path| read(root, path) != raw) {
                self.invalidate();
                return None;
            }
            if self.mismatch>=3 {
                if let (Some(path),Some(value),Some(system))=(&self.selected,raw,answer) {
                    if value==system {
                        match &self.candidate {
                            Some((prev,lit,at)) if prev==path && *lit==value && (500..=5000).contains(&now.saturating_sub(*at)) => {
                                self.mismatch=0;
                                self.candidate=None;
                            }
                            Some((prev,lit,at)) if prev==path && *lit==value && (0..500).contains(&now.saturating_sub(*at)) => (),
                            _ => self.candidate=Some((path.clone(),value,now)),
                        }
                    } else {self.candidate=None;self.retry=now.saturating_add(10_000);}
                } else {self.candidate=None;}
                if self.mismatch>=3 {
                    self.selected=None; self.last_raw=None; self.deep=false;
                    self.on=answer;
                    return self.on;
                }
            } else if let (Some(panel), Some(system)) = (raw, answer) {
                if panel==system {self.mismatch=0;}
                else {
                    self.mismatch+=1;
                    if self.mismatch>=3 {self.selected=None;self.retry=now.saturating_add(10_000);}
                }
            }
            // Do not reuse a trusted fast path after contradictory observations.
            // A positive panel alone can establish wake. A zero panel, bad
            // signal or failed RPC alone must never grant an off-screen cap.
            self.on = answer.or(raw.filter(|lit| *lit && self.mismatch==0));
        }
        self.last_raw = raw;
        self.on
    }
}

/// A verified, already-open panel. Wake hints can only revoke a lease. On
/// kernels without sysfs_notify, pread is the bounded, RPC-free fallback.
pub struct DarkPanel { file: std::fs::File, blank: bool }
impl DarkPanel {
    pub fn dark(&self) -> bool {
        use std::os::unix::fs::FileExt;
        let mut bytes = [0; 32];
        let Ok(n) = self.file.read_at(&mut bytes, 0) else { return false };
        let Ok(s) = std::str::from_utf8(&bytes[..n]) else { return false };
        if self.blank { matches!(s.trim(), "1" | "2" | "3" | "4") } else { s.trim() == "0" }
    }

    pub fn wait_dark(&self, delay: i32) -> bool {
        use std::os::fd::AsRawFd;
        let mut fd = libc::pollfd { fd: self.file.as_raw_fd(), events: libc::POLLPRI, revents: 0 };
        let mut left = delay.max(0);
        while left > 0 {
            let part = left.min(120);
            // SAFETY: fd is initialized and the panel file remains open throughout poll.
            if unsafe { libc::poll(&mut fd, 1, part) } != 0 || !self.dark() { return false; }
            left -= part;
        }
        self.dark()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn no_substring_or_unlock_as_power_evidence() {
        for s in ["mWakefulness=Dozing", "mWakefulness : 0,", "mWakefulness=ASLEEP; a", "mWakefulness=3"] {
            assert_eq!(wakefulness(s), Some(false));
        }
        for s in ["mWakefulness=Awake", "mWakefulness : Dreaming", "mWakefulness=1"] {
            assert_eq!(wakefulness(s), Some(true));
        }
        for s in ["was mWakefulness=Asleep", "mWakefulnessChanging=true", "mWakefulness=00", "mWakefulness=asleepX", "screen_toggled: 2"] {
            assert_eq!(wakefulness(s), None);
        }
    }
}
