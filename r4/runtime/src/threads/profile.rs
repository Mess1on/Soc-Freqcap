// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0
//! 布局段覆盖同包同模式的通用规则；旧版角色字段仅用于配置校验与回显。
use super::{
    rules::Target,
    topology::{Mask, Plan},
};
use std::{
    collections::{BTreeMap, BTreeSet},
    fmt::Write,
};

const NAMES: [&str; 4] = ["maint", "io", "render", "work"];
const LIMIT: usize = 32768;
const MAX_LINES: usize = 2048;
const MAX_LAYOUTS: usize = 24;
const MAX_APPS: usize = 256;
const MAX_APP_RULES: usize = 64;

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Pattern {
    Exact(String),
    Prefix(String),
    Suffix(String),
    Contains(String),
}

impl Pattern {
    fn parse(raw: &str) -> Option<Self> {
        let name = raw.trim();
        if name.is_empty() || name.len() > 30 || name.chars().any(char::is_control) {
            return None;
        }
        let leading = name.starts_with('*');
        let trailing = name.ends_with('*');
        let body = name.trim_matches('*');
        if body.is_empty() || body.contains('*') {
            return None;
        }
        Some(if leading && trailing {
            Self::Contains(body.to_owned())
        } else if trailing {
            Self::Prefix(body.to_owned())
        } else if leading {
            Self::Suffix(body.to_owned())
        } else {
            Self::Exact(name.to_owned())
        })
    }
    fn matches(&self, name: &str) -> bool {
        // 末尾或开头的排除式字符组只消费一个字符，不展开成宽泛的通配规则。
        match self {
            Self::Exact(s) => name == s,
            Self::Prefix(s) if s.contains("[!") && s.ends_with(']') => {
                let Some((head, excluded)) = s[..s.len() - 1].split_once("[!") else {
                    return false;
                };
                name.strip_prefix(head)
                    .and_then(|t| t.chars().next())
                    .is_some_and(|c| !excluded.contains(c))
            }
            Self::Suffix(s) if s.starts_with("[!") && s.contains(']') => {
                let Some((excluded, tail)) = s[2..].split_once(']') else {
                    return false;
                };
                name.strip_suffix(tail)
                    .and_then(|t| t.chars().next_back())
                    .is_some_and(|c| !excluded.contains(c))
            }
            Self::Prefix(s) => name.starts_with(s.as_str()),
            Self::Suffix(s) => name.ends_with(s.as_str()),
            Self::Contains(s) => name.contains(s.as_str()),
        }
    }
    fn score(&self) -> usize {
        match self {
            Self::Exact(s) => 1000 + s.len(),
            Self::Prefix(s) | Self::Suffix(s) | Self::Contains(s) => s.len(),
        }
    }
    fn text(&self) -> String {
        match self {
            Self::Exact(s) => s.clone(),
            Self::Prefix(s) => format!("{s}*"),
            Self::Suffix(s) => format!("*{s}"),
            Self::Contains(s) => format!("*{s}*"),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct ThreadRule {
    pattern: Pattern,
    target: Target,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct ModeProfile {
    roles: [Vec<Target>; 4],
    threads: Vec<ThreadRule>,
}

impl Default for ModeProfile {
    fn default() -> Self {
        Self {
            roles: [
                vec![Target::Low, Target::NonPeak],
                vec![Target::NonPeak, Target::Low],
                vec![Target::High, Target::Peak],
                vec![Target::NonPeak, Target::Low],
            ],
            threads: Vec::new(),
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct Modes {
    daily: ModeProfile,
    game: ModeProfile,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct AppProfile {
    rules: Vec<ThreadRule>,
    default: Option<Target>,
}

impl AppProfile {
    fn lookup(&self, name: &str) -> Option<Target> {
        let mut best: Option<(usize, Target)> = None;
        for rule in &self.rules {
            if rule.pattern.matches(name) {
                let score = rule.pattern.score();
                if best.is_none_or(|(old, _)| score > old) {
                    best = Some((score, rule.target));
                }
            }
        }
        best.map(|(_, target)| target).or(self.default)
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct ProfileSet {
    modes: Modes,
    apps: BTreeMap<String, AppProfile>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(super) struct Profile {
    base: ProfileSet,
    layouts: BTreeMap<String, ProfileSet>,
}

#[derive(Default)]
struct ModePatch {
    roles: [Option<Vec<Target>>; 4],
    threads: Vec<ThreadRule>,
}

#[derive(Default)]
struct ModesPatch {
    daily: ModePatch,
    game: ModePatch,
}

#[derive(Default)]
struct AppPatch {
    rules: Vec<ThreadRule>,
    default: Option<Target>,
    seen: BTreeSet<String>,
    seen_default: bool,
}

fn target_text(target: Target) -> Option<String> {
    Some(match target {
        Target::System => "system".to_owned(),
        Target::Low => "low".to_owned(),
        Target::NonPeak => "nonpeak".to_owned(),
        Target::Middle => "middle".to_owned(),
        Target::High => "high".to_owned(),
        Target::Peak => "peak".to_owned(),
        Target::Cpus(mask) => {
            let mut out = String::new();
            let mut cpu = 0u8;
            while cpu < 64 {
                if mask & (1u64 << cpu) == 0 {
                    cpu += 1;
                    continue;
                }
                let start = cpu;
                while cpu < 64 && mask & (1u64 << cpu) != 0 {
                    cpu += 1;
                }
                if !out.is_empty() {
                    out.push(',');
                }
                if cpu > start + 1 {
                    out.push_str(&format!("{start}-{}", cpu - 1));
                } else {
                    out.push_str(&start.to_string());
                }
            }
            out
        }
    })
}

fn parse_targets(raw: &str, allow_cpus: bool) -> Option<Vec<Target>> {
    let mut result = Vec::new();
    for part in raw.split(',') {
        let target = Target::parse(part.trim())?;
        if target_text(target).is_none() || result.len() >= 6 {
            return None;
        }
        if matches!(target, Target::Cpus(_)) && !allow_cpus {
            return None;
        }
        if target == Target::System && !result.is_empty() {
            return None;
        }
        result.push(target);
    }
    if result.is_empty() || (result.len() > 1 && result.contains(&Target::System)) {
        return None;
    }
    Some(result)
}

pub(super) fn valid_package(raw: &str) -> bool {
    let (pkg, child) = raw
        .split_once(':')
        .map_or((raw, None), |(p, s)| (p, Some(s)));
    child.is_none_or(|v| {
        !v.is_empty()
            && v.bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'.'))
    }) && raw.len() <= 160
        && pkg.contains('.')
        && pkg.split('.').all(|part| {
            part.as_bytes().first().is_some_and(u8::is_ascii_alphabetic)
                && part.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
        })
}

fn layout_name(raw: &str) -> Option<String> {
    let inner = raw.trim().strip_prefix('[')?.strip_suffix(']')?.trim();
    if inner.is_empty() || inner.len() > 32 {
        return None;
    }
    let mut counts = Vec::new();
    let mut total = 0usize;
    for part in inner.split('+') {
        if part.is_empty() || part.len() > 2 || !part.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        let n: usize = part.parse().ok()?;
        if !(1..=63).contains(&n) {
            return None;
        }
        total += n;
        counts.push(n.to_string());
    }
    if (2..=8).contains(&counts.len()) && total <= 64 {
        Some(counts.join("+"))
    } else {
        None
    }
}

fn app_line(line: &str) -> Option<(&str, Option<&str>, &str)> {
    if let Some(open) = line.find('{') {
        let close = line[open + 1..].find('}')? + open + 1;
        let pkg = line[..open].trim();
        let pattern = line[open + 1..close].trim();
        let value = line[close + 1..].strip_prefix('=')?.trim();
        if !valid_package(pkg) || pattern.is_empty() || value.is_empty() {
            return None;
        }
        Some((pkg, Some(pattern), value))
    } else {
        let (key, value) = line.split_once('=')?;
        let key = key.trim();
        let value = value.trim();
        if valid_package(key)
            && !key.starts_with("daily.")
            && !key.starts_with("game.")
            && !NAMES.contains(&key)
            && !value.is_empty()
        {
            Some((key, None, value))
        } else {
            None
        }
    }
}

#[derive(Default)]
struct Builder {
    patch: ModesPatch,
    roles: [u8; 2],
    threads: [BTreeSet<String>; 2],
    apps: BTreeMap<String, AppPatch>,
}

impl Builder {
    fn key(&mut self, key: &str, values: Vec<Target>) -> Option<()> {
        if let Some(index) = NAMES.iter().position(|name| *name == key) {
            if self.roles[0] & (1 << index) != 0 || self.roles[1] & (1 << index) != 0 {
                return None;
            }
            for mode in 0..2 {
                self.roles[mode] |= 1 << index;
                self.patch(mode).roles[index] = Some(values.clone());
            }
            return Some(());
        }
        let (mode, rest) = if let Some(rest) = key.strip_prefix("daily.") {
            (0usize, rest)
        } else {
            (1usize, key.strip_prefix("game.")?)
        };
        if let Some(name) = rest.strip_prefix("thread.") {
            if values.len() != 1 {
                return None;
            }
            let pattern = Pattern::parse(name)?;
            if !self.threads[mode].insert(pattern.text()) {
                return None;
            }
            self.patch(mode).threads.push(ThreadRule {
                pattern,
                target: values[0],
            });
        } else {
            let index = NAMES.iter().position(|name| *name == rest)?;
            if self.roles[mode] & (1 << index) != 0 {
                return None;
            }
            self.roles[mode] |= 1 << index;
            self.patch(mode).roles[index] = Some(values);
        }
        Some(())
    }
    fn patch(&mut self, mode: usize) -> &mut ModePatch {
        if mode == 0 {
            &mut self.patch.daily
        } else {
            &mut self.patch.game
        }
    }
    fn app(&mut self, pkg: &str, pattern: Option<&str>, target: Target) -> Option<()> {
        if self.apps.len() >= MAX_APPS && !self.apps.contains_key(pkg) {
            return None;
        }
        let app = self.apps.entry(pkg.to_owned()).or_default();
        if let Some(name) = pattern {
            let pattern = Pattern::parse(name)?;
            if app.rules.len() >= MAX_APP_RULES || !app.seen.insert(pattern.text()) {
                return None;
            }
            app.rules.push(ThreadRule { pattern, target });
        } else {
            if app.seen_default {
                return None;
            }
            app.seen_default = true;
            app.default = Some(target);
        }
        Some(())
    }
    fn build(self, base_modes: &Modes, base_apps: &BTreeMap<String, AppProfile>) -> ProfileSet {
        let mut modes = base_modes.clone();
        for (mode, patch) in [(0usize, self.patch.daily), (1usize, self.patch.game)] {
            let target = if mode == 0 {
                &mut modes.daily
            } else {
                &mut modes.game
            };
            for (index, value) in patch.roles.into_iter().enumerate() {
                if let Some(values) = value {
                    target.roles[index] = values;
                }
            }
            for rule in patch.threads {
                if let Some(old) = target
                    .threads
                    .iter_mut()
                    .find(|r| r.pattern == rule.pattern)
                {
                    old.target = rule.target;
                } else {
                    target.threads.push(rule);
                }
            }
        }
        let mut apps = base_apps.clone();
        for (pkg, patch) in self.apps {
            let app = apps.entry(pkg).or_default();
            if let Some(default) = patch.default {
                app.default = Some(default);
            }
            for rule in patch.rules {
                if let Some(old) = app.rules.iter_mut().find(|r| r.pattern == rule.pattern) {
                    old.target = rule.target;
                } else {
                    app.rules.push(rule);
                }
            }
        }
        ProfileSet { modes, apps }
    }
}

impl Profile {
    pub(super) fn parse(raw: &[u8]) -> Option<Self> {
        if raw.len() > LIMIT {
            return None;
        }
        let mut builders = BTreeMap::<String, Builder>::new();
        let mut current: Option<String> = None;
        let mut base = Builder::default();
        let mut lines = 0usize;
        for original in std::str::from_utf8(raw).ok()?.lines() {
            lines += 1;
            if lines > MAX_LINES {
                return None;
            }
            let line = original.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            if line.starts_with('[') {
                let name = layout_name(line)?;
                if builders.contains_key(&name) || builders.len() >= MAX_LAYOUTS {
                    return None;
                }
                builders.insert(name.clone(), Builder::default());
                current = Some(name);
                continue;
            }
            let section = match &current {
                Some(name) => builders.get_mut(name)?,
                None => &mut base,
            };
            if let Some((pkg, pattern, value)) = app_line(line) {
                let values = parse_targets(value, current.is_some())?;
                if values.len() != 1 {
                    return None;
                }
                section.app(pkg, pattern, values[0])?;
                continue;
            }
            let (key, value) = line.split_once('=')?;
            let key = key.trim();
            let values = parse_targets(value.trim(), current.is_some())?;
            section.key(key, values)?;
        }
        let base = base.build(&Modes::default(), &BTreeMap::new());
        let layouts = builders
            .into_iter()
            .map(|(name, builder)| (name, builder.build(&base.modes, &base.apps)))
            .collect();
        Some(Self { base, layouts })
    }

    fn active(&self, plan: Plan) -> &ProfileSet {
        self.layouts.get(&plan.layout_key()).unwrap_or(&self.base)
    }

    pub(super) fn packages(&self, plan: Plan) -> impl Iterator<Item = &str> {
        self.active(plan).apps.keys().map(String::as_str)
    }

    #[cfg(test)]
    pub(super) fn has_app(&self, pkg: &str, plan: Plan) -> bool {
        self.active(plan).apps.contains_key(pkg)
    }
    pub(super) fn app_lookup(&self, pkg: &str, plan: Plan, name: &str) -> Option<Target> {
        self.active(plan).apps.get(pkg)?.lookup(name)
    }

    pub(super) fn app_target(
        &self,
        pkg: &str,
        plan: Plan,
        name: &str,
        _before: Mask,
        live: Mask,
    ) -> Option<Mask> {
        if live & !plan.online != 0 {
            return None;
        }
        let target = self.app_lookup(pkg, plan, name)?;
        if matches!(target, Target::Cpus(mask) if mask & !plan.online != 0) {
            return None;
        }
        // 选中的规则是最终意图。system 或空交集不再降级到包默认或通用段。
        // 现有 affinity 只供执行器判断是否需要写入，不能代替 cpuset 边界。
        let mask = plan.resolve(target)? & live;
        (mask != 0).then_some(mask)
    }

    pub(crate) fn inspect(raw: &[u8]) -> Option<String> {
        let profile = Self::parse(raw)?;
        let mut out = String::from("api=1\n");
        for (section, set) in std::iter::once((None, &profile.base))
            .chain(profile.layouts.iter().map(|(k, v)| (Some(k), v)))
        {
            if let Some(name) = section {
                writeln!(out, "[{name}]").ok()?;
            }
            for (mode, profile) in [("daily", &set.modes.daily), ("game", &set.modes.game)] {
                for (index, name) in NAMES.iter().enumerate() {
                    let values = profile.roles[index]
                        .iter()
                        .map(|t| target_text(*t))
                        .collect::<Option<Vec<_>>>()?;
                    writeln!(out, "{mode}.{name}={}", values.join(",")).ok()?;
                }
                for rule in &profile.threads {
                    writeln!(
                        out,
                        "{mode}.thread.{}={}",
                        rule.pattern.text(),
                        target_text(rule.target)?
                    )
                    .ok()?;
                }
            }
            for (pkg, app) in &set.apps {
                for rule in &app.rules {
                    writeln!(
                        out,
                        "{pkg}{{{}}}={}",
                        rule.pattern.text(),
                        target_text(rule.target)?
                    )
                    .ok()?;
                }
                if let Some(target) = app.default {
                    writeln!(out, "{pkg}={}", target_text(target)?).ok()?;
                }
            }
        }
        Some(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shipped_profile_has_common_rules_and_layout_sections() {
        let raw = include_str!("../../../../scripts/thread_profile.conf");
        let profile = Profile::parse(raw.as_bytes()).expect("shipped profile parses");
        let six = Plan::from_levels(255, &[63, 192]).unwrap();
        let four = Plan::from_levels(255, &[15, 240]).unwrap();
        assert!(profile.has_app("com.ss.android.ugc.aweme", six));
        // 日常应用：RenderThread 走中高算力簇；其它线程在 6+2 用 0-2，在 4+4 回到低算力簇。
        assert_eq!(
            profile.app_lookup("com.ss.android.ugc.aweme", six, "RenderThread"),
            Some(Target::High)
        );
        assert_eq!(
            profile.app_target("com.ss.android.ugc.aweme", six, "RenderThread", 255, 255),
            Some(0xC0)
        );
        assert_eq!(
            profile.app_lookup("com.ss.android.ugc.aweme", six, "Other"),
            Some(Target::Cpus(0x7))
        );
        assert_eq!(
            profile.app_lookup("com.ss.android.ugc.aweme", four, "RenderThread"),
            Some(Target::High)
        );
        // 游戏应用：UnityMain 峰值簇，Job.* 在 6+2 用中核 3-5。
        assert_eq!(
            profile.app_lookup("com.tencent.tmgp.sgame", six, "UnityMain"),
            Some(Target::Peak)
        );
        assert_eq!(
            profile.app_lookup("com.tencent.tmgp.sgame", six, "Job.Worker 1"),
            Some(Target::Cpus(0x38))
        );
        assert!(!profile.has_app("com.example.unlisted", six));
        assert_eq!(
            profile.app_target("com.example.unlisted", six, "Thread-1", 255, 255),
            None
        );
    }

    #[test]
    fn exclusions_and_children_are_scoped() {
        let x = Pattern::parse("Unity[!M]*").unwrap();
        assert!(!x.matches("UnityMain") && x.matches("UnityGfx"));
        let x = Pattern::parse("*[!e!r]Thread").unwrap();
        assert!(!x.matches("RenderThread") && x.matches("JobThread"));
        assert!(valid_package("dev.app:push"));
        for bad in ["dev.app:", "dev.app:a:b", "dev.app:*"] {
            assert!(!valid_package(bad));
        }
    }
    #[test]
    fn app_rules_match_specific_patterns_and_fallback() {
        let raw = b"com.ss.android.ugc.aweme{*Thread}=low\ncom.ss.android.ugc.aweme{HeapTaskDaemon}=middle\ncom.ss.android.ugc.aweme=nonpeak\n";
        let profile = Profile::parse(raw).unwrap();
        let dual = Plan::from_levels(255, &[63, 192]).unwrap();
        assert_eq!(
            profile.app_lookup("com.ss.android.ugc.aweme", dual, "RenderThread"),
            Some(Target::Low)
        );
        assert_eq!(
            profile.app_lookup("com.ss.android.ugc.aweme", dual, "HeapTaskDaemon"),
            Some(Target::Middle)
        );
        assert_eq!(
            profile.app_lookup("com.ss.android.ugc.aweme", dual, "Other"),
            Some(Target::NonPeak)
        );
        assert!(Profile::parse(b"com.ss.android.ugc.aweme{Thread*}=0-2\n").is_none());
        assert!(Profile::parse(b"[6+2]\ncom.ss.android.ugc.aweme{Thread*}=0-2\n").is_some());
        assert!(Profile::parse(
            b"com.ss.android.ugc.aweme{Thread*}=0-2\ncom.ss.android.ugc.aweme{Thread*}=1-3\n"
        )
        .is_none());
    }
}
