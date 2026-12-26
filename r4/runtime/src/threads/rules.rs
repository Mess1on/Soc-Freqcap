// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0
//! 包名精确匹配。规则只改变已验证前台会话的线程亲和性，不授予调度权。
use super::{cpulist, text, Mask, Paths, Plan, Role, Stat, Threads};
use std::{collections::BTreeMap, fs, io, os::unix::fs::MetadataExt};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Target {
    System,
    Low,
    NonPeak,
    Middle,
    High,
    Peak,
    Cpus(Mask),
}
impl Target {
    fn parse(s: &str) -> Option<Self> {
        Some(match s {
            "system" => Self::System,
            "low" => Self::Low,
            "nonpeak" => Self::NonPeak,
            "middle" => Self::Middle,
            "high" => Self::High,
            "peak" => Self::Peak,
            _ => {
                if s.len() > 384
                    || s.split([',', '-']).any(|v| {
                        v.is_empty()
                            || v.len() > 2
                            || (v.len() > 1 && v.starts_with('0'))
                            || !v.bytes().all(|c| c.is_ascii_digit())
                    })
                {
                    return None;
                }
                Self::Cpus(cpulist(s.as_bytes())?)
            }
        })
    }
}
#[derive(Default)]
struct App {
    default: Option<Target>,
    exact: BTreeMap<String, Target>,
    prefixes: BTreeMap<String, Target>,
}
fn name(hex: &str) -> Option<String> {
    if !(2..=30).contains(&hex.len())
        || !hex.len().is_multiple_of(2)
        || !hex
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
    {
        return None;
    }
    let bytes = (0..hex.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&hex[i..i + 2], 16))
        .collect::<Result<Vec<_>, _>>()
        .ok()?;
    let s = String::from_utf8(bytes).ok()?;
    (!s.trim().is_empty() && !s.chars().any(char::is_control)).then_some(s)
}
#[derive(Default)]
pub(super) struct Rules {
    apps: BTreeMap<String, App>,
    pub count: usize,
}
impl Rules {
    pub(super) fn parse(raw: &[u8]) -> Option<Self> {
        let mut rules = Self::default();
        if !raw.is_empty() && !raw.ends_with(b"\n") {
            return None;
        }
        for row in std::str::from_utf8(raw).ok()?.split_terminator('\n') {
            let (pkg, tail) = row.split_once('|')?;
            let (selector, dest) = tail.split_once('|')?;
            if pkg.len() > 160
                || !pkg.contains('.')
                || !pkg.split('.').all(|s| {
                    s.as_bytes().first().is_some_and(u8::is_ascii_alphabetic)
                        && s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
                })
            {
                return None;
            }
            let app = rules.apps.entry(pkg.to_string()).or_default();
            let value = Target::parse(dest)?;
            let old = if selector == "all" {
                app.default.replace(value)
            } else if let Some(v) = selector.strip_prefix("e:") {
                app.exact.insert(name(v)?, value)
            } else {
                let v = selector.strip_prefix("p:")?;
                app.prefixes.insert(name(v)?, value)
            };
            rules.count += 1;
            if old.is_some() || rules.count > 128 {
                return None;
            }
        }
        Some(rules)
    }
    pub fn has(&self, pkg: &str) -> bool {
        self.apps.contains_key(pkg)
    }
    pub fn lookup(&self, pkg: &str, thread: &str) -> Option<Target> {
        let app = self.apps.get(pkg)?;
        app.exact
            .get(thread)
            .copied()
            .or_else(|| {
                app.prefixes
                    .iter()
                    .filter(|(prefix, _)| thread.starts_with(prefix.as_str()))
                    .max_by_key(|(prefix, _)| prefix.len())
                    .map(|(_, v)| *v)
            })
            .or(app.default)
    }
    pub fn classify(&self, pkg: &str, st: &Stat, main: bool, game: bool) -> Option<Role> {
        let n = st.name();
        if let Some(target) = self.lookup(pkg, n) {
            // 显式让回系统的规则也屏蔽自动匹配。禁止调整实时、提权和关键系统服务线程。
            if target == Target::System
                || !matches!(st.policy, 0 | 3)
                || st.nice < 0
                || n.is_empty()
                || n.chars().any(char::is_control)
                || [
                    "binder:",
                    "Binder:",
                    "HwBinder:",
                    "hwbinder:",
                    "Audio",
                    "AAudio",
                    "FastMixer",
                    "Signal Catcher",
                    "FinalizerWatchd",
                ]
                .iter()
                .any(|prefix| n.starts_with(prefix))
            {
                return None;
            }
            return Some(Role::Custom);
        }
        if main {
            None
        } else {
            super::role(n, game, st.nice, st.policy)
        }
    }
    pub fn target(
        &self,
        pkg: &str,
        thread: &str,
        plan: Plan,
        before: Mask,
        live: Mask,
    ) -> Option<Mask> {
        if before != live || live & !plan.online != 0 {
            return None;
        }
        let wanted = plan.resolve(self.lookup(pkg, thread)?)?;
        let mask = wanted & live;
        (mask != 0 && mask != before).then_some(mask)
    }
}

// 单独跟踪规则文件，避免触发频控和学习配置的重载。
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) struct Version(u64, u64, i64, i64, u64);
pub(super) fn version(p: &Paths) -> Option<Version> {
    let path = p.data.join("thread_rules.conf");
    match fs::symlink_metadata(path) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => Some(Version(0, 0, 0, 0, 0)),
        Ok(m)
            if m.is_file()
                && m.nlink() == 1
                && m.len() <= 98304
                && m.mode() & 0o077 == 0
                && m.uid() == p.data.metadata().ok()?.uid() =>
        {
            Some(Version(
                m.dev(),
                m.ino(),
                m.mtime(),
                m.mtime_nsec(),
                m.len(),
            ))
        }
        _ => None,
    }
}
impl Threads {
    pub(crate) fn refresh_rules(&mut self, p: &Paths) -> io::Result<()> {
        let id = version(p);
        if self.rule_version == id && (id.is_some() || self.invalid_rules) {
            return Ok(());
        }
        self.yield_tasks(p)?;
        let next = id.and_then(|v| {
            if v.1 == 0 {
                return Some(Rules::default());
            }
            let bytes = text(&p.data.join("thread_rules.conf"), 98304).ok()?;
            if bytes.len() as u64 != v.4 || version(p) != id {
                return None;
            }
            Rules::parse(&bytes)
        });
        self.invalid_rules = next.is_none();
        self.rules = next.unwrap_or_default();
        self.rule_version = id;
        Ok(())
    }
}

fn cpu_text(mask: Mask) -> String {
    if mask == 0 {
        return "-".into();
    }
    let mut parts = Vec::new();
    let mut bits = mask;
    while bits != 0 {
        let start = bits.trailing_zeros();
        let len = (bits >> start).trailing_ones();
        let end = start + len - 1;
        parts.push(if start == end {
            start.to_string()
        } else {
            format!("{start}-{end}")
        });
        bits = if end == 63 {
            0
        } else {
            bits & (Mask::MAX << (end + 1))
        };
    }
    parts.join(",")
}

// 命令行与执行器共用同一套解析及分区，调用者只经标准输入送入待验证的快照。
pub(crate) fn inspect(p: &Paths, raw: &[u8]) -> Option<String> {
    use std::fmt::Write;
    let rules = Rules::parse(raw)?;
    let online = super::online_mask(p)?;
    let present = cpulist(&text(&p.cpus().join("present"), 512).ok()?)?;
    if online & !present != 0 {
        return None;
    }
    for app in rules.apps.values() {
        for t in app
            .default
            .iter()
            .chain(app.exact.values())
            .chain(app.prefixes.values())
        {
            if matches!(t,Target::Cpus(m) if m & !present != 0) {
                return None;
            }
        }
    }
    let plan = super::topology(p)
        .filter(|x| x.online == online)
        .unwrap_or_else(|| Plan::physical(online));
    let mut out = format!(
        "api=1\npresent={}\nonline={}\n",
        cpu_text(present),
        cpu_text(online)
    );
    for (key, zone) in [
        ("low", Target::Low),
        ("nonpeak", Target::NonPeak),
        ("middle", Target::Middle),
        ("high", Target::High),
        ("peak", Target::Peak),
    ] {
        writeln!(
            out,
            "{key}={}",
            cpu_text(plan.resolve(zone).unwrap_or_default())
        )
        .ok()?;
    }
    for line in std::str::from_utf8(raw).ok()?.lines() {
        writeln!(out, "rule={line}").ok()?;
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn name_priority_and_package_isolation() {
        let r=Rules::parse(b"dev.a|p:4a|low\ndev.a|all|nonpeak\ndev.a|p:4a6f62|high\ndev.a|e:4a6f6231|system\ndev.b|all|0,2-3\n").unwrap();
        assert_eq!(r.lookup("dev.a", "Job1"), Some(Target::System));
        assert_eq!(r.lookup("dev.a", "Job2"), Some(Target::High));
        assert_eq!(r.lookup("dev.a", "Jit"), Some(Target::Low));
        assert_eq!(r.lookup("dev.a", "task"), Some(Target::NonPeak));
        assert_eq!(r.lookup("dev.b", "Job1"), Some(Target::Cpus(13)));
        assert_eq!(r.lookup("dev.a:service", "Job1"), None);
        assert_eq!(name("e6b58be8af95").as_deref(), Some("测试"));
    }
    #[test]
    fn invalid_rule_rejects_entire_snapshot() {
        for row in [
            "dev.a|all|0-2,1",
            "dev.a|all|64",
            "dev.a|all|01",
            "dev.a|all|7-2",
            "dev.a|p:|2",
            "dev.a|e:00|2",
            "dev.a|p:ff|high",
            "dev.a|all|peak\ndev.a|all|2",
            "dev..a|all|1",
            "dev.a|all|all",
            "*|all|0-4",
        ] {
            assert!(
                Rules::parse(format!("dev.ok|all|low\n{row}\n").as_bytes()).is_none(),
                "{row}"
            );
        }
        assert!(Rules::parse(b"dev.a|all|0").is_none());
        let raw = (0..129)
            .map(|i| format!("dev.app{i}|all|low\n"))
            .collect::<String>();
        assert!(Rules::parse(raw.as_bytes()).is_none());
    }
}
