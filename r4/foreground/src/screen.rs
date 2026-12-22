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

fn power(root: &Root) -> Option<bool> {
    let mut state = None;
    let success = Query::Power.run(root, |s| {
        if state.is_none() { state = wakefulness(s); }
    });
    state.filter(|_| success)
}

#[derive(Default)]
pub(crate) struct Screen {
    selected: Option<String>,
    mismatch: u8,
    checked: Option<i64>,
    ticks: u8,
    last_raw: Option<bool>,
    pub on: Option<bool>,
}

impl Screen {
    pub fn invalidate(&mut self) {
        self.checked = None;
        self.selected = None;
        self.on = None;
    }

    fn signal(&mut self, root: &Root) -> Option<bool> {
        if self.mismatch >= 3 { return None; }
        if let Some(path) = &self.selected {
            if let Some(lit) = read(root, path) { return Some(lit); }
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
            None => self.signal(root),
        };
        self.update(root, now, false, raw) == Some(false)
    }

    pub fn sample(&mut self, root: &Root, now: i64, force: bool) -> Option<bool> {
        let raw = self.signal(root);
        self.update(root, now, force, raw)
    }

    fn update(&mut self, root: &Root, now: i64, force: bool, raw: Option<bool>) -> Option<bool> {
        self.ticks = self.ticks.saturating_add(1);
        let (period, max_ticks) = match (raw, self.on) {
            (Some(true), Some(true)) => (60_000, 60),
            (Some(false), Some(false)) => (10_000, 6),
            // When a source disappears, query immediately once. Repeated
            // ticks lacking a panel must not start a power RPC per tick.
            (None, _) => (1_000, 6),
            _ => (1_000, 1),
        };
        let due = !self.checked.is_some_and(|at| (0..period).contains(&now.saturating_sub(at)));
        if force || due || raw != self.last_raw || self.ticks >= max_ticks {
            self.checked = Some(now);
            self.ticks = 0;
            let answer = power(root);
            // A transition while the service was answering cannot certify
            // darkness. Let the next sample re-read both sources.
            if self.selected.as_ref().is_some_and(|path| read(root, path) != raw) {
                self.invalidate();
                return None;
            }
            if let (Some(panel), Some(system)) = (raw, answer) {
                if panel == system { self.mismatch = 0; }
                else { self.mismatch += 1; }
            }
            if self.mismatch >= 3 { self.selected = None; }
            // A positive panel alone can establish wake. A zero panel, bad
            // signal or failed RPC alone must never grant an off-screen cap.
            self.on = answer.or(raw.filter(|lit| *lit));
        }
        self.last_raw = raw;
        self.on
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
