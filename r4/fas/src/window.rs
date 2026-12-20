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
    let prefix = if cls.starts_with('.') { pkg.len() } else { 0 };
    if cls.is_empty() || cls.ends_with('.') || cls.contains("..")
        || !cls.bytes().all(|b| b.is_ascii_alphanumeric() || b"_.$".contains(&b))
        || cls.len() + prefix >= 512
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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Owner {
    pub pid: i32,
    pub uid: i32,
}

fn owner(s: &str) -> Option<Owner> {
    let uid = number(value(s, "mOwnerUid=")?)?;
    if !(10_000..20_000).contains(&uid) { return None; }
    let raw = field(s, "mSession=")?.strip_prefix("Session{")?;
    let (id, rest) = raw.split_once(' ')?;
    if !hex(id) { return None; }
    let (pid, user) = word(rest).strip_suffix('}')?.split_once(':')?;
    let pid = number(pid)?;
    let app = user.strip_prefix("u0a");
    let u = number(app.unwrap_or(user))?;
    if !(2..=4_194_304).contains(&pid) || (u != uid && (app.is_none() || u != uid - 10_000)) {
        return None;
    }
    Some(Owner { pid, uid })
}

fn geometry(s: &str) -> Option<()> {
    let mut frames = s.lines().map(str::trim_start).filter(|x| x.starts_with("Frames:"));
    let line = frames.next()?;
    let rect = value(line, "frame=")?;
    let (x, y) = rect.strip_prefix("[0,0][")?.strip_suffix(']')?.split_once(',')?;
    (frames.next().is_none() && number(x)? > 0 && number(y)? > 0
        && value(line, "parent=")? == rect && value(line, "display=")? == rect).then_some(())
}

pub(crate) fn visible(text: &str, f: &Focus) -> Option<Owner> {
    if !f.fullscreen { return None; }
    for (key, app) in [("mCurrentFocus=", false), ("mFocusedApp=", true)] {
        if field(text, key).is_some_and(|s| !f.matches(s, app, "")) { return None; }
    }
    let mut seen = None;
    for block in blocks(text, "Window #") {
        let (head, s) = block.split_once('\n')?;
        let (index, record) = head[8..].split_once(' ')?;
        number(index)?;
        if !record.starts_with("Window{") { return None; }
        let screen = number(value(s, "mDisplayId=")?)?;
        if !f.matches(record, false, ":") {
            if seen.is_none() && screen == 0 &&
                (value(s, "isVisible=")? != "false" || value(s, "isOnScreen=")? != "false") {
                return None;
            }
            continue;
        }
        if seen.is_some() || screen != 0 || value(s, "package=")? != f.pkg
            || !f.matches(field(s, "mActivityRecord=")?, true, "")
            || !matches!(value(s, "ty=")?, "APPLICATION" | "BASE_APPLICATION")
            || value(s, "isVisible=")? != "true" || value(s, "isOnScreen=")? != "true"
            || value(s, "mObscured=")? != "false" || !optional(s, "mViewVisibility=", "0x0")
            || !optional(s, "mHaveFrame=", "true") || !optional(s, "mHasSurface=", "true")
            || !optional(s, "mInMultiWindowMode=", "false")
        {
            return None;
        }
        geometry(s)?;
        seen = Some(owner(s)?);
    }
    seen
}

const REQUEST: &str = "RequestedLayerState{";

// Return the exact prefix (including any hex token), plus the unparsed suffix.
fn surface<'a>(s: &'a str, f: &Focus) -> Option<(&'a str, &'a str)> {
    let base = match s.split_once(' ') {
        Some((id, rest)) if hex(id) => rest,
        _ => s,
    };
    let (name, tail, size) = if let Some(body) = base.strip_prefix("SurfaceView[") {
        let (name, tail) = body.split_once(']')?;
        (name, tail, body.len())
    } else {
        let body = base.strip_prefix("SurfaceView - ")?;
        let end = body.find(|c: char| !(c.is_ascii_alphanumeric() || "_.$/".contains(c)))
            .unwrap_or(body.len());
        (&body[..end], &body[end..], body.len())
    };
    f.name(name).then_some((&s[..s.len() - size], tail))
}

fn numeric_prefix(s: &str) -> Option<(i32, &str)> {
    let digits = s.bytes().take_while(u8::is_ascii_digit).count();
    Some((number(&s[..digits])?, &s[digits..]))
}

struct Node<'a> {
    raw: &'a str,
    name: &'a str,
    parent: i32,
    relative: Option<i32>,
}

// Six bounded scans, independent of the ordering and size of the tree.
fn node(list: &str, id: i32, allow_relative: bool) -> Option<Node<'_>> {
    let mut found = None;
    for line in list.lines() {
        let Some(raw) = line.strip_prefix(REQUEST) else { continue };
        let Some((name, tail)) = raw.rsplit_once('#') else { continue };
        let Some((n, tail)) = numeric_prefix(tail) else { continue };
        if n != id { continue; }
        if found.is_some() || name.contains('#') { return None; }
        let (parent, mut tail) = numeric_prefix(tail.strip_prefix(" parentId=")?)?;
        if parent == id { return None; }
        let mut relative = None;
        if let Some(s) = tail.strip_prefix(" relativeParentId=") {
            if !allow_relative { return None; }
            let (r, rest) = numeric_prefix(s)?;
            relative = Some(r);
            tail = rest;
        }
        if let Some(s) = tail.strip_prefix(" z=") {
            let z = s.strip_prefix('-').unwrap_or(s).strip_suffix('}')?;
            if !(1..=10).contains(&z.len()) || !z.bytes().all(|b| b.is_ascii_digit()) { return None; }
        } else if tail != "}" { return None; }
        found = Some(Node { raw: line, name, parent, relative });
    }
    found
}

fn chain(list: &str, f: &Focus, id: i32, leaf: &str, container: &str) -> Option<()> {
    let child = node(list, id, false)?;
    let wrap = node(list, child.parent, true)?;
    let bounds = node(list, wrap.parent, false)?;
    let vri = node(list, bounds.parent, false)?;
    let window = node(list, vri.parent, false)?;
    let activity = node(list, window.parent, false)?;
    let name = window.name.strip_prefix(&f.window)?.strip_prefix(' ')?;
    (child.raw == leaf && wrap.raw == container
        && f.name(bounds.name.strip_prefix("Bounds for - ")?)
        && wrap.relative.unwrap_or(bounds.parent) == bounds.parent
        && f.name(vri.name.strip_prefix("VRI-")?) && f.name(name)
        && f.matches(&activity.raw[REQUEST.len()..], true, "#")).then_some(())
}

pub(crate) fn layer<'a>(list: &'a str, f: &Focus) -> Option<&'a str> {
    let (mut base, mut container, mut blast) = (None, None, None);
    for line in list.lines() {
        let req = line.strip_prefix(REQUEST);
        let Some((prefix, suffix)) = surface(req.unwrap_or(line), f) else { continue };
        let key = (req.is_some(), prefix);
        if base.replace(key).is_some_and(|prev| prev != key) { return None; }
        let child = suffix.strip_prefix("(BLAST)").or_else(|| suffix.strip_prefix(" (BLAST)"));
        let tail = child.unwrap_or(suffix);
        let id = match tail.strip_prefix('#') {
            Some(s) if req.is_some() => numeric_prefix(s)?.0,
            Some(s) => number(s)?,
            None if req.is_none() && tail.is_empty() => -1,
            None => return None,
        };
        if child.is_some() {
            if blast.replace((id, line)).is_some() { return None; }
        } else if container.replace(line).is_some() { return None; }
    }
    let name = if base?.0 {
        let (id, leaf) = blast?;
        chain(list, f, id, leaf, container?)?;
        leaf
    } else {
        blast.map(|(_, s)| s).or(container)?
    };
    (name.len() < 1024 && !name.bytes().any(|c| c.is_ascii_control())).then_some(name)
}

#[cfg(test)]
mod tests {
    use super::*;

    const TREE: &str = "RequestedLayerState{cc SurfaceView[dev.arc/.Draw]#41 parentId=31 relativeParentId=21 z=-2}
RequestedLayerState{VRI-dev.arc/.Draw#21 parentId=11}
RequestedLayerState{Bounds for - dev.arc/.Draw#31 parentId=21}
RequestedLayerState{a3 dev.arc/dev.arc.Draw#11 parentId=9}
RequestedLayerState{ActivityRecord{b2 u0 dev.arc/.Draw t71}#9 parentId=3}
";
    const LEAF: &str = "RequestedLayerState{cc SurfaceView[dev.arc/dev.arc.Draw](BLAST)#44 parentId=41}";

    #[test]
    fn exact_surface_and_parent_chain() {
        let f = Focus {
            pkg: "dev.arc".into(), class: "dev.arc.Draw".into(), window: "a3".into(),
            activity: "b2".into(), task: "71".into(), fullscreen: true,
        };
        assert_eq!(layer("SurfaceView - dev.arc/.Draw#0\r\n", &f), Some("SurfaceView - dev.arc/.Draw#0"));
        let pair = "SurfaceView[dev.arc/.Draw]#5\nSurfaceView[dev.arc/dev.arc.Draw](BLAST)#6";
        assert_eq!(layer(pair, &f), Some("SurfaceView[dev.arc/dev.arc.Draw](BLAST)#6"));
        let list = format!("{TREE}{LEAF}");
        assert_eq!(layer(&list, &f), Some(LEAF));
        assert_eq!(layer(LEAF, &f), None);
        for bad in [
            list.replace("relativeParentId=21", "relativeParentId=20"),
            list.replace("parentId=9", "parentId=11"),
            list.replace("t71", "t72"),
            list.replace("#44", "#044"),
            format!("{list}\nRequestedLayerState{{x#21 parentId=11}}"),
            pair.replace("#6", "#999999999999"),
            pair.replace("(BLAST)", ""),
            pair.replace("#6", "#6;echo"),
            "SurfaceView[dev.arc.plus/.Draw]#1\nSurfaceView[dev.arc/.Drawing]#2\n--SurfaceView[dev.arc/.Draw]".into(),
        ] { assert_eq!(layer(&bad, &f), None, "{bad}"); }
    }
}
