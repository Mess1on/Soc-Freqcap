// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0
use crate::{package, root::Root};
use std::io::{self, Read};
use std::os::unix::fs::MetadataExt;
use std::time::{SystemTime, UNIX_EPOCH};

const PROCS: &str = "dev/cpuset/top-app/cgroup.procs";
const UNIFIED: &str = "sys/fs/cgroup/top-app/cgroup.procs";
const TASKS: &str = "dev/cpuset/top-app/tasks";
const PUSH: &str = "data/user/0/com.mess1on.socfreqcap/files/fg_acc";

fn ids(raw: &str) -> Option<Vec<u32>> {
    let mut out = Vec::new();
    for token in raw.split_ascii_whitespace() {
        if out.len() >= 63 || !token.bytes().all(|b| b.is_ascii_digit()) { return None; }
        let pid = token.parse().ok()?;
        if !(1..=4_194_304).contains(&pid) { return None; }
        out.push(pid);
    }
    out.sort_unstable();
    out.dedup();
    Some(out)
}

fn cpus(mask: &str) -> bool {
    mask.trim().split(',').all(|range| {
        let (lo, hi) = range.split_once('-').unwrap_or((range, range));
        [lo, hi].iter().all(|v| v.bytes().all(|b| b.is_ascii_digit()))
            && matches!((lo.parse::<u16>(), hi.parse::<u16>()), (Ok(a), Ok(b)) if a <= b)
    })
}

fn group(root: &Root) -> Option<(&'static str, Vec<u32>)> {
    let mut source = PROCS;
    let mut text = root.text(source, 4094);
    if matches!(&text, Err(e) if e.kind() == io::ErrorKind::NotFound)
        && root.text("sys/fs/cgroup/top-app/cpuset.cpus.effective", 256).is_ok_and(|s| cpus(&s))
    {
        source = UNIFIED;
        text = root.text(source, 4094);
    }
    match text {
        Ok(s) if !s.trim().is_empty() => Some((source, ids(&s)?)),
        Err(e) if e.kind() == io::ErrorKind::InvalidData => None,
        _ => Some((TASKS, ids(&root.text(TASKS, 4094).ok()?)?)),
    }
}

#[derive(Debug, PartialEq, Eq)]
struct Identity {
    start: Option<u64>,
    argv0: String,
}

fn identity(root: &Root, pid: u32) -> Option<Identity> {
    let start = match root.text(&format!("proc/{pid}/stat"), 4096) {
        Ok(s) => {
            let (id, stat) = s.split_once(" (")?;
            if id.parse::<u32>().ok()? != pid { return None; }
            let (_, tail) = stat.rsplit_once(") ")?;
            // Field 22 relative to field 3; comm itself may contain ') '.
            let mut fields = tail.split_ascii_whitespace();
            if matches!(fields.next()?, "Z" | "X" | "x") { return None; }
            Some(fields.nth(18)?.parse().ok()?)
        }
        Err(e) if !root.live && e.kind() == io::ErrorKind::NotFound => None,
        Err(_) => return None,
    };
    let mut command = Vec::with_capacity(256);
    root.file(&format!("proc/{pid}/cmdline")).ok()?.take(256).read_to_end(&mut command).ok()?;
    let end = command.iter().position(|&c| c == 0).unwrap_or(command.len());
    if end == 0 || end >= 256 { return None; }
    let name = std::str::from_utf8(&command[..end]).ok()?;
    // Keep neither arguments nor non-package command lines in the observer.
    // A web renderer is not another candidate; an unclassified pid is unknown.
    let argv0 = if package::base(name).is_some() {
        name.to_owned()
    } else {
        let (pkg, suffix) = name.split_once(':')?;
        let renderer = suffix.starts_with("sandboxed_process") || suffix.starts_with("privileged_process");
        if !package::valid(pkg) || !renderer { return None; }
        String::new()
    };
    Some(Identity { start, argv0 })
}

#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct Top {
    source: Option<&'static str>,
    entries: Vec<(u32, Option<Identity>)>,
    pub mixed: bool,
    ambiguous: bool,
    best: Option<String>,
}

impl Top {
    fn scan(root: &Root) -> Self {
        let Some((source, list)) = group(root) else { return Self::default() };
        let mut top = Self { source: Some(source), entries: Vec::with_capacity(list.len()), ..Self::default() };
        for pid in list {
            let entry = identity(root, pid);
            if let Some(name) = entry.as_ref().and_then(|p| package::base(&p.argv0)) {
                if package::auxiliary(name) {
                    top.mixed = true;
                } else if let Some(best) = &top.best {
                    if best != name { top.ambiguous = true; }
                } else {
                    top.best = Some(name.to_owned());
                }
            }
            top.entries.push((pid, entry));
        }
        top
    }

    pub fn empty(&self) -> bool { self.entries.is_empty() }

    pub fn contains_game(&self, game: &impl Fn(&str) -> bool) -> bool {
        self.entries.iter().filter_map(|(_, p)| p.as_ref())
            .filter_map(|p| package::base(&p.argv0)).any(game)
    }

    pub fn complete(&self) -> bool {
        self.source != Some(TASKS) && !self.entries.is_empty()
            && self.entries.iter().all(|(_, p)| p.is_some())
    }

    pub fn candidate(&self) -> Option<&str> {
        self.best.as_deref().filter(|_| !self.ambiguous && self.entries.iter().all(|(_, p)| p.is_some()))
    }

    pub fn clean(&self) -> Option<&str> {
        self.candidate().filter(|_| self.complete() && !self.mixed)
    }
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Hint {
    pub package: String,
    pub verified: bool,
}

fn parse_push(raw: &str, mtime: i64, now: i64) -> Option<Hint> {
    let (name, rest) = raw.split_once('\n').unwrap_or((raw, ""));
    let verified = match rest {
        "window\n" | "window\r\n" => true,
        "" => false,
        _ => return None,
    };
    let name = name.strip_suffix('\r').unwrap_or(name);
    let ttl = if verified { 6 } else { 1 };
    if mtime <= 0 || !(0..=ttl).contains(&now.checked_sub(mtime)?)
        || !package::valid(name) || package::auxiliary(name)
    {
        return None;
    }
    Some(Hint { package: name.into(), verified })
}

fn push(root: &Root) -> Option<Hint> {
    // Older Android releases alias /data/user/0 to /data/data. Allow only
    // that exact system mapping; never resolve the app-controlled subtree.
    let file = root.file(PUSH).or_else(|e| {
        if root.live && std::fs::canonicalize("/data/user/0")
            .is_ok_and(|p| p == std::path::Path::new("/data/data"))
        {
            root.file("data/data/com.mess1on.socfreqcap/files/fg_acc")
        } else {
            Err(e)
        }
    }).ok()?;
    let before = file.metadata().ok()?;
    if before.nlink() != 1 || !(1..272).contains(&before.len()) { return None; }
    let mut text = String::new();
    (&file).take(272).read_to_string(&mut text).ok()?;
    let after = file.metadata().ok()?;
    if before.len() != text.len() as u64 || after.len() != before.len() || after.nlink() != 1
        || before.mtime() != after.mtime() || before.mtime_nsec() != after.mtime_nsec()
    {
        return None;
    }
    // now_ms is a monotonic scheduling clock, not a Unix timestamp.
    let wall = SystemTime::now().duration_since(UNIX_EPOCH).ok()?.as_secs();
    parse_push(&text, after.mtime(), i64::try_from(wall).ok()?)
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Snapshot {
    pub top: Top,
    pub hint: Option<Hint>,
}

impl Snapshot {
    pub fn read(root: &Root, acc: bool) -> Self {
        let top = Top::scan(root);
        let hint = if acc { push(root) } else { None };
        Self { top, hint }
    }

    pub fn agreed(&self) -> Option<&str> {
        let app = self.top.clean()?;
        self.hint.as_ref().filter(|h| h.verified && h.package == app).map(|_| app)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn bounded_pid_grammar() {
        assert_eq!(ids(" 33 99\t10\r\n33"), Some(vec![10, 33, 99]));
        for bad in ["33 garbage", "0", "19 +22", "-11", "4294967296"] {
            assert!(ids(bad).is_none());
        }
        assert!(ids(&"12 ".repeat(64)).is_none());
        assert!(cpus("0-3,5,7\n") && !cpus("2-1") && !cpus(""));
    }

    #[test]
    fn verified_windows_and_one_line_switches_have_separate_expiry() {
        let window = "com.test.app\r\nwindow\r\n";
        assert!(parse_push(window, 94, 100).unwrap().verified);
        assert!(parse_push(window, 93, 100).is_none());
        assert!(parse_push(window, 101, 100).is_none());
        assert!(!parse_push("com.test.app\n", 99, 100).unwrap().verified);
        assert!(parse_push("com.test.app\n", 98, 100).is_none());
        for bad in ["com.test.app\nwindow", "com.test.app\nwindow\nextra", "com.test\0", "bad..pkg", "com.oplus.games", "com.test:remote"] {
            assert!(parse_push(bad, 100, 100).is_none());
        }
    }
}
