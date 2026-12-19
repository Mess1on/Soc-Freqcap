// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0
// R3 fas_window.h: do not guess when two records could own the same surface.
use super::package;

#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Focus {
    pkg: String,
    class: String,
    window: String,
    activity: String,
    task: String,
    fullscreen: bool,
}

// The key includes '='. Distinguish absent (optional) from ambiguous (invalid).
fn field<'a>(text: &'a str, key: &str) -> Option<&'a str> {
    let mut found = text.match_indices(key).filter(|(i, _)| {
        *i == 0 || text.as_bytes()[*i - 1].is_ascii_whitespace()
    });
    let (pos, _) = found.next()?;
    Some(if found.next().is_some() { "" } else { &text[pos + key.len()..] })
}

fn word(s: &str) -> &str {
    s.split(|c: char| c.is_ascii_whitespace()).next().unwrap_or_default()
}

fn value<'a>(s: &'a str, key: &str) -> Option<&'a str> {
    field(s, key).map(word)
}

fn optional(s: &str, key: &str, expected: &str) -> bool {
    value(s, key).unwrap_or(expected) == expected
}

fn blocks<'a>(text: &'a str, prefix: &'static str) -> impl Iterator<Item = &'a str> {
    let mut pos = 0;
    let mut offsets = text.split_inclusive('\n').filter_map(move |line| {
        let start = pos;
        pos += line.len();
        line.trim_start_matches([' ', '\t']).starts_with(prefix).then_some(start)
    }).peekable();
    std::iter::from_fn(move || {
        let start = offsets.next()?;
        let end = offsets.peek().copied().unwrap_or(text.len());
        Some(text[start..end].trim_start_matches([' ', '\t']))
    })
}

fn number(s: &str) -> Option<i32> {
    if s.len() > 10 || (s.len() > 1 && s.starts_with('0')) || !s.bytes().all(|c| c.is_ascii_digit()) {
        return None;
    }
    s.parse().ok()
}

fn hex(s: &str) -> bool {
    (1..=16).contains(&s.len()) && s.bytes().all(|c| c.is_ascii_hexdigit())
}

fn class<'a>(name: &'a str, pkg: &str) -> Option<&'a str> {
    let cls = name.strip_prefix(pkg)?.strip_prefix('/')?;
    if cls.is_empty() || cls.ends_with('.') || cls.contains("..")
        || !cls.bytes().all(|b| b.is_ascii_alphanumeric() || b"_.$".contains(&b))
        || cls.len() + if cls.starts_with('.') { pkg.len() } else { 0 } >= 512
    {
        return None;
    }
    Some(cls)
}

fn matches_class(cls: &str, pkg: &str, full: &str) -> bool {
    if cls.starts_with('.') { full.strip_prefix(pkg) == Some(cls) } else { full == cls }
}

struct Record<'a> {
    id: &'a str,
    cls: &'a str,
    task: &'a str,
    tail: &'a str,
}

fn record<'a>(s: &'a str, pkg: &str, app: bool) -> Option<Record<'a>> {
    let prefix = if app { "ActivityRecord{" } else { "Window{" };
    let (body, tail) = s.strip_prefix(prefix)?.split_once('}')?;
    let (id, name) = body.split_once(" u0 ")?;
    if !hex(id) { return None; }
    let (name, task) = if app {
        let (name, task) = name.split_once(" t")?;
        if !(1..=10).contains(&task.len()) || !task.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        (name, task)
    } else {
        (name, "")
    };
    Some(Record { id, cls: class(name, pkg)?, task, tail })
}

impl Focus {
    fn matches(&self, s: &str, app: bool, suffix: &str) -> bool {
        let Some(r) = record(s, &self.pkg, app) else { return false };
        (if suffix.is_empty() { word(r.tail).is_empty() } else { r.tail.starts_with(suffix) })
            && matches_class(r.cls, &self.pkg, &self.class)
            && if app { r.id == self.activity && r.task == self.task } else { r.id == self.window }
    }

    fn name(&self, name: &str) -> bool {
        class(name, &self.pkg).is_some_and(|c| matches_class(c, &self.pkg, &self.class))
    }
}

pub(crate) fn focus(displays: &str, pkg: &str) -> Option<Focus> {
    if !package(pkg) || !optional(displays, "mTopFocusedDisplayId=", "0") { return None; }
    let mut primary = blocks(displays, "Display:").filter(|d| {
        word(d[8..].trim_start_matches([' ', '\t'])) == "mDisplayId=0"
    });
    let d = primary.next()?;
    if primary.next().is_some() || value(d, "mAwake=")? != "true"
        || value(d, "mScreenOnFully=")? != "true"
        || !optional(d, "mScreenOnEarly=", "true")
        || !optional(d, "mShowingDream=", "false")
        || !optional(d, "mDreamingLockscreen=", "false")
        || !optional(d, "mFixedRotationLaunchingApp=", "null")
        || !optional(d, "mKeyguardShowing=", "false")
        || !optional(d, "isKeyguardShowing=", "false")
        || (field(d, "isKeyguardShowing=").is_none() && field(d, "mKeyguardShowing=").is_none())
    {
        return None;
    }
    let w = record(field(d, "mCurrentFocus=")?, pkg, false)?;
    let a = record(field(d, "mFocusedApp=")?, pkg, true)?;
    let class = if w.cls.starts_with('.') { format!("{pkg}{}", w.cls) } else { w.cls.to_owned() };
    if !word(w.tail).is_empty() || !word(a.tail).is_empty() || !matches_class(a.cls, pkg, &class) {
        return None;
    }
    let mut f = Focus {
        pkg: pkg.into(), class, window: w.id.into(), activity: a.id.into(), task: a.task.into(),
        fullscreen: false,
    };
    for key in ["mObscuringWindow=", "mTopFullscreenOpaqueWindowState="] {
        if let Some(s) = field(d, key) {
            if word(s) == "null" { continue; }
            if !f.matches(s, false, "") { return None; }
            if key == "mTopFullscreenOpaqueWindowState=" { f.fullscreen = true; }
        }
    }
    Some(f)
}
