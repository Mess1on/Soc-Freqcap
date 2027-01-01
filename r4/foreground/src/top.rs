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
    native: bool,
}

fn identity(dir:&std::fs::File, live:bool, pid: u32, raw:&mut String, command:&mut Vec<u8>) -> Option<Identity> {
    // Bind stat and argv0 to the same task directory even across PID reuse.
    let task=Root::process(dir,pid).ok()?;
    let start = match Root::process_file(&task,"stat") {
        Ok(file) => {
            raw.clear();
            file.take(4097).read_to_string(raw).ok()?;
            if raw.len()>4096 || raw.contains('\0'){return None;}
            let (id, stat) = raw.split_once(" (")?;
            if id.parse::<u32>().ok()? != pid { return None; }
            let (_, tail) = stat.rsplit_once(") ")?;
            // Field 22 relative to field 3; comm itself may contain ') '.
            let mut fields = tail.split_ascii_whitespace();
            if matches!(fields.next()?, "Z" | "X" | "x") { return None; }
            Some(fields.nth(18)?.parse().ok()?)
        }
        Err(e) if !live && e.kind() == io::ErrorKind::NotFound => None,
        Err(_) => return None,
    };
    command.clear();
    Root::process_file(&task,"cmdline").ok()?.take(256).read_to_end(command).ok()?;
    let end = command.iter().position(|&c| c == 0).unwrap_or(command.len());
    if end == 0 || end >= 256 { return None; }
    let name = std::str::from_utf8(&command[..end]).ok()?;
    // Keep neither arguments nor non-package command lines in the observer.
    // A web renderer is not another candidate; an unclassified pid is unknown.
    // Only keep a negative identity (PID + start). Never grant a package
    // or make a previously incomplete snapshot eligible for a direct pick.
    if name=="system_server" || name.starts_with("/system/bin/") || name.starts_with("/vendor/bin/") {
        return Some(Identity{start,argv0:String::new(),native:true});
    }
    let argv0 = if package::base(name).is_some() {
        name.to_owned()
    } else {
        let (pkg, suffix) = name.split_once(':')?;
        let renderer = suffix.starts_with("sandboxed_process") || suffix.starts_with("privileged_process");
        if !package::valid(pkg) || !renderer { return None; }
        String::new()
    };
    Some(Identity { start, argv0, native:false })
}

#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct Top {
    source: Option<&'static str>,
    entries: Vec<(u32, Option<Identity>)>,
    pub mixed: bool,
    ambiguous: bool,
    has_main: bool,
    best: Option<String>,
}

impl Top {
    fn scan(root: &Root) -> Self {
        let Some((source, list)) = group(root) else { return Self::default() };
        let mut top = Self { source: Some(source), entries: Vec::with_capacity(list.len()), ..Self::default() };
        let dir=root.proc_dir().ok();
        // Reusing two bounded scratch buffers keeps the per-PID snapshot walk
        // from allocating on every entry. Values are cleared before each use,
        // so no bytes from a previous PID can survive into the next identity.
        let mut raw=String::with_capacity(512);
        let mut command=Vec::with_capacity(256);
        for pid in list {
            let entry = match dir.as_ref() {
                Some(base) => identity(base,root.live,pid,&mut raw,&mut command),
                None => None,
            };
            if let Some(name) = entry.as_ref().and_then(|p| package::base(&p.argv0)) {
                if package::auxiliary(name) {
                    top.mixed = true;
                } else if let Some(best) = &top.best {
                    if best != name { top.ambiguous = true; }
                } else {
                    top.best = Some(name.to_owned());
                }
            }
            // A package:service in top-app does not prove a foreground activity.
            if let (Some(id),Some(best))=(&entry,&top.best) {
                top.has_main |= id.argv0 == *best;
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

    pub fn only_window_hint(&self, app:&str, game:&impl Fn(&str)->bool) -> bool {
        // Mixed groups still need a real fresh window for every decision.
        // A stable signature may only defer one unsolicited duplicate event.
        self.source.is_some_and(|s|s!=TASKS) && !self.ambiguous && self.has_main
            && self.best.as_deref()==Some(app) && !package::home(app)
            && !self.contains_game(game) && self.entries.iter().all(|(_,p)|
                p.as_ref().is_some_and(|id|id.start.is_some_and(|v|v>0)))
    }
    fn classified(&self)->bool {
        self.entries.iter().all(|(_,p)|p.as_ref().is_some_and(|id| !id.native))
    }
    pub fn complete(&self) -> bool {
        self.source != Some(TASKS) && !self.entries.is_empty()
            && self.classified()
    }

    pub fn candidate(&self) -> Option<&str> {
        self.best.as_deref().filter(|_| !self.ambiguous && self.classified())
    }

    pub fn clean(&self) -> Option<&str> {
        self.candidate().filter(|_| self.complete() && self.has_main && !self.mixed)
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
