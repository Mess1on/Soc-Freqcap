// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0
use crate::source::{Source, Stamp};
use std::collections::HashSet;

pub(crate) fn package(s: &str) -> bool {
    s.len() <= 160 && s.contains('.') && s.split('.').all(|part| {
        part.as_bytes().first().is_some_and(u8::is_ascii_alphabetic)
            && part.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
    })
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Mode {
    #[default]
    Off,
    Smart,
    Observe,
}

impl Mode {
    pub fn parse(text: &str) -> Self {
        if text.len() > 256 * 1024 || text.contains('\0') { return Self::Off; }
        let keys = ["STRATEGY", "FAS_ENABLED", "FAS_OBSERVE"];
        let mut values = [None; 3];
        for line in text.split('\n') {
            let line = line.trim_start_matches(|c: char| c.is_ascii_whitespace() || c == '\x0b');
            for (i, key) in keys.iter().enumerate() {
                let Some(tail) = line.strip_prefix(*key) else { continue };
                if tail.starts_with(|c: char| c.is_ascii_alphanumeric() || c == '_') { continue; }
                let Some(v) = tail.strip_prefix('=') else { return Self::Off };
                if values[i].replace(v).is_some() { return Self::Off; }
            }
        }
        if values[1] != Some("1") || !matches!(values[2], None | Some("0" | "1")) { return Self::Off; }
        match values[0] {
            Some("cap") => Self::Observe,
            Some("smart") => Self::Smart,
            _ => Self::Off,
        }
    }
}

pub(super) fn excluded(text: &str, pkg: &str) -> Option<bool> {
    if !text.is_empty() && !text.ends_with('\n') { return None; }
    let mut names = HashSet::new();
    for name in text.split_terminator('\n') {
        if names.len() == 512 || !package(name) || !names.insert(name) { return None; }
    }
    Some(names.contains(pkg))
}

fn protected(text: &str, pkg: &str) -> bool {
    let mut full = false;
    for line in text.lines() {
        let Some((name, v)) = line.split('#').next().and_then(|l| l.split_once('=')) else { continue };
        if name.trim() != pkg { continue; }
        let v = v.trim();
        match v {
            "full" | "FULL" => full = true,
            "keep" | "KEEP" | "soff" | "SOFF" => full = false,
            _ => {
                let pct = |s: &str| {
                    let s = s.trim();
                    s.bytes().all(|b| b.is_ascii_digit()) && matches!(s.parse::<u8>(), Ok(1..=100))
                };
                let (cpu, gpu) = v.split_once(':').unwrap_or((v, ""));
                let cpu = cpu.trim();
                if (gpu.trim().is_empty() || pct(gpu)) && ((cpu.is_empty() && pct(gpu))
                    || pct(cpu) || cpu.split_once('/').is_some_and(|(a,b)| pct(a) && pct(b))) {
                    full = false;
                }
            }
        }
    }
    full
}

#[derive(PartialEq, Eq)]
pub(crate) struct Gate([Option<Stamp>; 4]);

// `game` is the caller's current, eligible, foreground game. Recheck its
// membership and config on Android. Dump-only mirrors may omit these files.
pub(crate) fn gate(src: &Source, config: &str, pkg: &str) -> Result<Gate, &'static str> {
    for path in ["data/adb/soc_freqcap/pause", "data/adb/soc_freqcap/safemode",
        "data/adb/modules/soc_freqcap/disable", "data/adb/modules/soc_freqcap/remove"] {
        if !src.clear(path) { return Err("not_game"); }
    }
    let read = |name: &str, max, private| src.optional(&format!("data/adb/soc_freqcap/{name}"), max, private)
        .map_err(|_| "config");
    let mut stamps = [None; 4];
    if let Some((text, stamp)) = read("app_modes.conf", 2 * 1024 * 1024, false)? {
        if protected(&text, pkg) { return Err("protected"); }
        stamps[0] = Some(stamp);
    }
    if let Some((text, stamp)) = read("fas_excluded.txt", 512 * 161, true)? {
        if excluded(&text, pkg).ok_or("config")? { return Err("excluded"); }
        stamps[1] = Some(stamp);
    }
    if let Some((text, stamp)) = read("games.txt", 2 * 1024 * 1024, false)? {
        if !text.lines().any(|l| l.trim() == pkg) { return Err("not_game"); }
        stamps[2] = Some(stamp);
    } else if src.live { return Err("config"); }
    if let Some((text, stamp)) = read("socfreq.conf", 256 * 1024, false)? {
        if text != config { return Err("config"); }
        stamps[3] = Some(stamp);
    } else if src.live { return Err("config"); }
    Ok(Gate(stamps))
}
