// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0
//! Shared worker and replay wire formats. Rendering never publishes files.
use super::{alarm::Alarm, probes::Probe};
use std::fmt::Write;

pub(super) fn package(p: &str) -> bool {
    !p.is_empty() && p.len() <= 255
        && p.bytes()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'.' | b'_'))
}
pub(super) fn whitelist(input: Probe<'_>) -> Option<Vec<String>> {
    Some(
        input
            .text()?
            .lines()
            .filter_map(|line| {
                line.split(|c: char| c == ',' || c.is_ascii_whitespace())
                    .filter(|p| !p.is_empty())
                    .take(2)
                    .find(|p| {
                        package(p) && p.as_bytes()[0].is_ascii_alphanumeric() && p.contains('.')
                    })
                    .map(str::to_string)
            })
            .collect(),
    )
}
#[derive(Default, Debug)]
pub(super) struct Config {
    pub enabled: bool,
    pub white: Vec<String>,
    pub push: Vec<String>,
    pub nice: Vec<String>,
}
impl Config {
    pub(super) fn parse(raw: &str) -> Self {
        let mut config = Self::default();
        let mut enabled = None;
        for line in raw.lines() {
            let Some((key, value)) = line.split('#').next().and_then(|s| s.split_once('=')) else {
                continue;
            };
            let value = value.split_ascii_whitespace().collect::<String>();
            match key.trim() {
                "enable" => enabled = Some(enabled.is_none() && value == "1"),
                "white" | "push" | "nice" => {
                    for pkg in value.split(',') {
                        let name = pkg.split(':').next().unwrap_or("");
                        if !package(name) {
                            continue;
                        }
                        match key.trim() {
                            "push" => config.push.push(name.into()),
                            "white" if name == pkg => config.white.push(pkg.into()),
                            "nice" => config.nice.push(pkg.into()),
                            _ => (),
                        }
                    }
                }
                // sleep_caps remains exclusively the existing daemon's policy.
                _ => (),
            }
        }
        config.enabled = enabled == Some(true);
        config.push.sort();
        config.push.dedup();
        config
    }
}
#[derive(Clone, Default, Debug, PartialEq, Eq)]
pub(super) struct Snapshot {
    pub added: Vec<String>,
    pub owner: Option<String>,
    pub constants: Option<String>,
}
impl Snapshot {
    pub(super) fn parse(input: Probe<'_>) -> Option<Self> {
        let mut snap = Self::default();
        let mut dozed = None;
        let mut boot = None;
        for line in input.text()?.lines() {
            let (k, v) = line.split_once('=')?;
            match k {
                "added" if package(v) => snap.added.push(v.into()),
                "dozed" if dozed.is_none() && matches!(v, "0" | "1") => dozed = Some(v == "1"),
                "boot" if boot.is_none() && !v.is_empty() && !v.contains(char::is_whitespace) => {
                    boot = Some(v.to_string())
                }
                "constants" if snap.constants.is_none() => snap.constants = Some(v.to_string()),
                _ => return None,
            }
        }
        if dozed == Some(true) {
            snap.owner = Some(boot?);
        } else if boot.is_some() || (dozed.is_none() && snap.constants.is_none()) {
            return None;
        }
        Some(snap)
    }
    pub(super) fn render(&self) -> String {
        let mut text = String::new();
        if let Some(value) = &self.constants {
            writeln!(text, "constants={value}").unwrap();
        }
        for pkg in &self.added {
            writeln!(text, "added={pkg}").unwrap();
        }
        if let Some(boot) = &self.owner {
            writeln!(text, "dozed=1\nboot={boot}").unwrap();
        } else {
            text.push_str("dozed=0\n");
        }
        text
    }
}

#[derive(Clone, Default, Debug, PartialEq, Eq)]
pub(super) struct Board(Vec<(String, u64)>);
impl Board {
    fn add(&mut self, pkg: &str, n: u64) {
        if let Some((_, old)) = self.0.iter_mut().find(|(p, _)| p == pkg) {
            *old = old.saturating_add(n);
        } else if self.0.len() < 63 {
            self.0.push((pkg.into(), n));
        }
    }
    pub(super) fn collect(input: Probe<'_>) -> Self {
        let mut board = Self::default();
        let mut top = false;
        for line in input.text().unwrap_or("").lines().map(str::trim_start) {
            if line.starts_with("Top Alarms:") {
                top = true;
                continue;
            }
            if !top {
                continue;
            }
            if line.starts_with("Alarm Stats") {
                break;
            }
            let Some((left, right)) = line.split_once(" wakeups") else {
                continue;
            };
            let Some(n) = left
                .rsplit(|c: char| !c.is_ascii_digit() && c != ',')
                .next()
                .and_then(|n| n.replace(',', "").parse::<u64>().ok())
            else {
                continue;
            };
            let rest = right
                .split_once("alarms:")
                .map_or(right, |(_, r)| r)
                .trim_start();
            let rest = rest
                .split_once(':')
                .filter(|(uid, _)| uid.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'_'))
                .map_or(rest, |(_, r)| r);
            let Some(raw) = rest.split_ascii_whitespace().next() else {
                continue;
            };
            let p: String = raw
                .chars()
                .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_'))
                .collect();
            if n > 0 && p.contains('.') {
                board.add(&p, n);
            }
        }
        board
    }
    fn render(&self, prefix: &str) -> String {
        let mut text = String::new();
        for (p, n) in &self.0 {
            writeln!(text, "{prefix} {p}={n}").unwrap();
        }
        text
    }
    fn top(&self, white: &[String]) -> String {
        let mut entries = self.0.clone();
        entries.sort_by(|(a, n), (b, m)| m.cmp(n).then_with(|| b.cmp(a)));
        entries
            .into_iter()
            .take(12)
            .map(|(p, n)| format!("{p}:{n}:{}", u8::from(white.contains(&p))))
            .collect::<Vec<_>>()
            .join(",")
    }
}
#[derive(Default, Debug)]
pub(super) struct Wakes {
    pub since: u64,
    pub run: Board,
    pub total: Board,
    pub base: Board,
}
impl Wakes {
    pub(super) fn load(raw: &str, boot: &str, now: u64) -> Self {
        let mut wakes = Self {
            since: now,
            ..Self::default()
        };
        for (k, v) in raw.lines().filter_map(|l| l.split_once('=')) {
            match k {
                "boot" if !boot.is_empty() && !v.is_empty() && boot != v => return Self::default(),
                "since" => wakes.since = v.parse().unwrap_or(now),
                _ => {
                    if let (Some(p), Ok(n)) =
                        (k.strip_prefix("S ").filter(|p| package(p)), v.parse())
                    {
                        wakes.total.add(p, n);
                    }
                }
            }
        }
        wakes
    }
    pub(super) fn update(&mut self, cur: Board) -> bool {
        let mut changed = false;
        if !self.base.0.is_empty() {
            for (p, n) in &cur.0 {
                let previous = self
                    .base
                    .0
                    .iter()
                    .find(|(pkg, _)| p == pkg)
                    .map_or(0, |(_, n)| *n);
                if let Some(d) = n.checked_sub(previous).filter(|d| *d > 0) {
                    self.run.add(p, d);
                    self.total.add(p, d);
                    changed = true;
                }
            }
        }
        self.base = cur;
        changed
    }
    pub(super) fn stats(&self) -> String {
        self.run.render("A")
    }
    pub(super) fn render(&self, boot: &str) -> String {
        format!(
            "boot={boot}\nsince={}\n{}{}",
            self.since,
            self.stats(),
            self.total.render("S")
        )
    }
    pub(super) fn state(
        &self,
        cfg: &Config,
        phase: &str,
        active: bool,
        idle: bool,
        alarm: Alarm,
        owned: bool,
    ) -> String {
        format!("enable={}\ndsactive={}\ndsidle={}\ndsalarm={}\ndsphase={phase}\ndsforce={}\nwcsince={}\ndsw={}\ndswc={}\n",u8::from(cfg.enabled),u8::from(active),u8::from(idle),alarm.label(),u8::from(owned),self.since,self.run.top(&cfg.white),self.total.top(&cfg.white))
    }
}
