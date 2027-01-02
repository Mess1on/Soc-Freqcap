// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0
//! 逐包、逐线程持续应用规则。只修改应用线程允许的核心，不写分组、频率或调度优先级。
use crate::{
    config::{Config, Mode},
    daemon::Input,
    lifecycle, Paths,
};
use std::collections::{BTreeMap, BTreeSet, VecDeque};
mod journal;
mod profile;
mod registry;
mod rules;
pub(crate) use rules::inspect;
pub(crate) fn profile_inspect(raw: &[u8]) -> Option<String> {
    profile::Profile::inspect(raw)
}
mod topology;
pub(crate) mod pressure;
use journal::Restore;
use std::{fmt::Write as FmtWrite, fs, io, path::Path, time::Instant};
use topology::{cpulist, online_mask, topology, Mask, Plan};

const MAX_TASKS: usize = 16;
const MAX_CUSTOM: usize = 8192;
pub(crate) const MAX_OWNED: usize = MAX_TASKS + MAX_CUSTOM;
const RETRY_BATCH: usize = 128;
#[cfg(not(test))]
const CPU_BYTES: usize = 128;
const APP_UID_LOW: u32 = 10_000;
const APP_UID_HIGH: u32 = 19_999;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Role {
    Maint,
    Io,
    Render,
    Work,
    Custom,
}
impl Role {
    fn n(self) -> usize {
        match self {
            Self::Maint => 0,
            Self::Io => 1,
            Self::Render => 2,
            Self::Work => 3,
            Self::Custom => 4,
        }
    }
}

#[derive(Clone, Copy)]
struct Stat {
    name: [u8; 32],
    len: usize,
    start: u64,
    nice: i64,
    policy: u64,
}
impl Stat {
    fn name(&self) -> &str {
        std::str::from_utf8(&self.name[..self.len]).unwrap_or("")
    }
}
#[derive(Clone, Debug, PartialEq, Eq)]
struct Session {
    pid: i32,
    uid: u32,
    start: u64,
    package: String,
}
#[derive(Clone)]
struct Owned {
    pid: i32,
    tid: i32,
    uid: u32,
    process_start: u64,
    task_start: u64,
    before: Mask,
    applied: Mask,
    role: Role,
    pending: bool,
}

#[derive(Default)]
pub(crate) struct Threads {
    rules: rules::Rules,
    rule_version: Option<rules::Version>,
    invalid_rules: bool,
    profile: profile::Profile,
    profile_version: Option<rules::Version>,
    invalid_profile: bool,
    loaded: bool,
    dirty: bool,
    owned: BTreeMap<i32, Owned>,
    candidates: usize,
    pass: Pass,
    focus: Option<String>,
    starts: BTreeMap<(i32, u64), i64>,
    next_scan: i64,
    plan: Option<Plan>,
    generation: Option<[u64; 9]>,
    scene: &'static str,
    state: &'static str,
    why: &'static str,
    enabled: bool,
    reserved_game: Option<String>,
    game_clear: bool,
    retry_cursor: i32,
}

fn err(s: &'static str) -> io::Error {
    io::Error::other(s)
}
fn text(path: &Path, limit: usize) -> io::Result<Vec<u8>> {
    use std::io::Read;
    // Avoid the small, growing reads of an empty Vec on hot procfs paths.
    // Still consume through EOF and reject overflow, including short reads.
    if limit > 4096 {
        return crate::read_small(path, limit);
    }
    let mut buf = Vec::with_capacity(limit + 1);
    crate::open_read(path)?.take((limit + 1) as u64).read_to_end(&mut buf)?;
    if buf.len() > limit {
        return Err(io::ErrorKind::InvalidData.into());
    }
    Ok(buf)
}
fn parse_num(s: &[u8]) -> Option<u64> {
    if s.is_empty() || !s.iter().all(u8::is_ascii_digit) {
        return None;
    }
    std::str::from_utf8(s).ok()?.parse().ok()
}
fn app_uid(uid: u32) -> bool {
    let n = uid;
    (APP_UID_LOW..=APP_UID_HIGH).contains(&n)
}
fn valid_mask(m: Mask) -> bool {
    m != 0
}
fn count(m: Mask) -> usize {
    m.count_ones() as usize
}

fn proc_stat(raw: &[u8], wanted: i32) -> Option<Stat> {
    // comm 可能在 UTF-8 多字节字符中间被内核截断。仅解析两端数字；
    // 非法编码的线程仍能核对出生时间，但不会匹配任何调度角色。
    let open = raw.iter().position(|&b| b == b'(')?;
    let close = raw.iter().rposition(|&b| b == b')')?;
    let tid: i32 = std::str::from_utf8(&raw[..open])
        .ok()?
        .trim()
        .parse()
        .ok()?;
    if tid != wanted || close <= open || close + 2 >= raw.len() {
        return None;
    }
    let name = &raw[open + 1..close];
    if name.len() >= 32 {
        return None;
    }
    let mut rest = std::str::from_utf8(&raw[close + 1..])
        .ok()?
        .split_whitespace();
    // Fields after the closing ')' begin at field 3.
    let nice = rest.nth(16)?.parse::<i64>().ok()?;
    let start = rest.nth(2)?.parse::<u64>().ok()?;
    let policy = rest.nth(18)?.parse::<u64>().ok()?;
    if start == 0 {
        return None;
    }
    let mut copied = [0u8; 32];
    copied[..name.len()].copy_from_slice(name);
    Some(Stat {
        name: copied,
        len: name.len(),
        start,
        nice,
        policy,
    })
}

fn uid_status(raw: &[u8], pid: i32) -> Option<u32> {
    let s = std::str::from_utf8(raw).ok()?;
    let tgid = s
        .lines()
        .find_map(|l| l.strip_prefix("Tgid:")?.trim().parse::<i32>().ok())?;
    if tgid != pid {
        return None;
    }
    let line = s.lines().find(|l| l.starts_with("Uid:"))?;
    let mut values = line.split_whitespace().skip(1);
    let uid = values.next()?.parse::<u32>().ok()?;
    for _ in 0..3 {
        if values.next()?.parse::<u32>().ok()? != uid {
            return None;
        }
    }
    (values.next().is_none() && app_uid(uid)).then_some(uid)
}

fn task_gone(e: &io::Error) -> bool {
    e.kind() == io::ErrorKind::NotFound || e.raw_os_error() == Some(libc::ESRCH)
}

fn read_stat(p: &Paths, pid: i32, tid: i32) -> io::Result<Option<Stat>> {
    let path = if pid == tid {
        p.root.join(format!("proc/{pid}/stat"))
    } else {
        p.root.join(format!("proc/{pid}/task/{tid}/stat"))
    };
    match text(&path, 2048) {
        Ok(v) => proc_stat(&v, tid)
            .map(Some)
            .ok_or_else(|| err("invalid task stat")),
        Err(e) if task_gone(&e) => Ok(None),
        Err(e) => Err(e),
    }
}
fn read_uid(p: &Paths, pid: i32, tid: i32) -> io::Result<Option<u32>> {
    let path = if pid == tid {
        p.root.join(format!("proc/{pid}/status"))
    } else {
        p.root.join(format!("proc/{pid}/task/{tid}/status"))
    };
    match text(&path, 4096) {
        Ok(v) => uid_status(&v, pid)
            .map(Some)
            .ok_or_else(|| err("invalid task status")),
        Err(e) if task_gone(&e) => Ok(None),
        Err(e) => Err(e),
    }
}
fn read_cmdline(p: &Paths, pid: i32) -> io::Result<Option<String>> {
    let path = p.root.join(format!("proc/{pid}/cmdline"));
    let v = match text(&path, 4096) {
        Ok(v) => v,
        Err(e) if task_gone(&e) => return Ok(None),
        Err(e) => return Err(e),
    };
    let first = v.split(|b| *b == 0).next().unwrap_or(&[]);
    Ok(std::str::from_utf8(first)
        .ok()
        .filter(|s| !s.is_empty())
        .map(str::to_owned))
}

fn foreground_group(group: &str, foreground: bool) -> bool {
    if !group.starts_with('/')
        || group == "/"
        || group.contains("..")
        || group.contains("//")
        || group.ends_with('/')
    {
        return false;
    }
    !foreground
        || group == "/top-app"
        || group == "/foreground"
        || group.starts_with("/top-app/")
        || group.starts_with("/foreground/")
}
fn cpuset_group(p: &Paths, pid: i32, tid: i32, foreground: bool) -> io::Result<Option<String>> {
    let path = p.root.join(format!("proc/{pid}/task/{tid}/cpuset"));
    let v = match text(&path, 256) {
        Ok(v) => v,
        Err(e) if task_gone(&e) => return Ok(None),
        Err(e) => return Err(e),
    };
    let g = std::str::from_utf8(&v)
        .ok()
        .map(str::trim)
        .unwrap_or("")
        .to_owned();
    Ok(foreground_group(&g, foreground).then_some(g))
}
fn effective_cpuset(p: &Paths, group: &str) -> io::Result<Option<Mask>> {
    let rel = group.trim_start_matches('/');
    let bases = [
        p.root.join("dev/cpuset").join(rel),
        p.root.join("sys/fs/cgroup").join(rel),
    ];
    let names = [
        "effective_cpus",
        "cpuset.cpus.effective",
        "cpus",
        "cpuset.cpus",
    ];
    for base in bases {
        for name in names {
            let path = base.join(name);
            match text(&path, 512) {
                Ok(v) => return Ok(cpulist(&v)),
                Err(e) if e.kind() == io::ErrorKind::NotFound => {}
                Err(e) => return Err(e),
            }
        }
    }
    Ok(None)
}
fn allowed(p: &Paths, pid: i32, tid: i32, foreground: bool) -> io::Result<Option<Mask>> {
    let Some(group) = cpuset_group(p, pid, tid, foreground)? else {
        return Ok(None);
    };
    let Some(online) = online_mask(p) else {
        return Ok(None);
    };
    Ok(effective_cpuset(p, &group)?
        .map(|m| m & online)
        .filter(|m| valid_mask(*m)))
}

#[cfg(test)]
mod fixtures;
#[cfg(test)]
use fixtures::{affinity_get, affinity_set};

#[cfg(not(test))]
fn affinity_get(tid: i32) -> io::Result<Option<Mask>> {
    let mut words = [0u64; CPU_BYTES / 8];
    // SAFETY: the buffer is valid for the exact size passed to the libc call.
    let rc = unsafe {
        libc::sched_getaffinity(tid, CPU_BYTES, words.as_mut_ptr() as *mut libc::cpu_set_t)
    };
    if rc != 0 {
        return Ok(None);
    }
    Ok(kernel_mask(&words))
}
fn kernel_mask(words: &[u64]) -> Option<Mask> {
    let (&first, rest) = words.split_first()?;
    (first != 0 && rest.iter().all(|&v| v == 0)).then_some(first)
}
#[cfg(not(test))]
fn affinity_set(tid: i32, mask: Mask) -> io::Result<bool> {
    if !valid_mask(mask) {
        return Ok(false);
    }
    let mut words = [0u64; CPU_BYTES / 8];
    words[0] = mask;
    // SAFETY: the buffer is a zeroed Linux cpu mask and the size is explicit.
    let rc = unsafe {
        libc::sched_setaffinity(tid, CPU_BYTES, words.as_ptr() as *const libc::cpu_set_t)
    };
    Ok(rc == 0)
}

fn config_num(cfg: &Config, key: &str, default: i32, low: i32, high: i32) -> i32 {
    cfg.fields
        .get(key)
        .and_then(|s| {
            (!s.is_empty() && s.bytes().all(|b| b.is_ascii_digit()))
                .then(|| s.parse().ok())
                .flatten()
        })
        .filter(|n| (*n >= low) && (*n <= high))
        .unwrap_or(default)
}
#[derive(Default)]
struct Pass {
    queue: VecDeque<Session>,
    registry: Option<registry::Registry>,
    tasks: Option<fs::ReadDir>,
    seen: BTreeSet<i32>,
    matches: usize,
    limited: bool,
}

struct Request {
    row: Owned,
    name: Stat,
    expected: Mask,
    package: String,
    previous: Option<Owned>,
}

// Positive leader identity is only a first-pass hint within a single return
// batch. No failed lookup, cpuset or affinity is reused to retire a lease.
#[derive(Default)]
struct LeaderHint(Option<(i32, u64, u32)>);

impl LeaderHint {
    fn matches(&mut self, p: &Paths, r: &Owned) -> io::Result<bool> {
        let key = (r.pid, r.process_start, r.uid);
        if r.pid != r.tid && self.0 == Some(key) {
            return Ok(true);
        }
        if read_stat(p, r.pid, r.pid)?.map(|s| s.start) != Some(r.process_start)
            || read_uid(p, r.pid, r.pid)? != Some(r.uid)
        {
            return Ok(false);
        }
        self.0 = Some(key);
        Ok(true)
    }
}

// A procfs owner may be root even for an app. Only skip a positively
// identified *different* regular app. No metadata match authorizes a write.
fn unrelated_uid(uid:u32, targets:&BTreeSet<u32>)->bool {
    app_uid(uid) && !targets.contains(&uid)
}
impl Threads {
    fn discover(&mut self, p: &Paths, cfg: &Config, plan: Plan, input: &Input) -> io::Result<()> {
        let delay = i64::from(config_num(cfg, "THREAD_DELAY_SEC", 0, 0, 10)) * 1000;
        let packages = self
            .profile
            .packages(plan)
            .chain(self.rules.packages())
            .filter(|pkg| {
                let key = if cfg.is_game(pkg) {
                    "THREAD_ALLOC_GAME"
                } else {
                    "THREAD_ALLOC"
                };
                // Preserve an existing first-seen clock across a reservation.
                (delay != 0 || self.reserved_game.as_deref() != Some(crate::config::package(pkg)))
                    && cfg.enabled(key) && cfg.mode(pkg) != Mode::Full
            })
            .collect::<BTreeSet<_>>();
        if packages.is_empty() {
            self.starts.clear();
            self.pass = Pass::default();
            return Ok(());
        }
        let ids = registry::Registry::read(p, &packages)?;
        // A rule list may describe hundreds of packages that are not installed.
        // No match is possible. Let the ordinary empty-pass path restore stale
        // leases; do not turn absence into a successful binding.
        if !ids.any_registered() {
            self.starts.clear();self.pass=Pass::default();return Ok(());
        }
        let mut sessions = Vec::new();
        use std::io::Read;
        let mut command=Vec::with_capacity(4097);
        let registered=ids.target_uids();
        for entry in fs::read_dir(p.root.join("proc"))?.flatten() {
            let Some(pid) = entry
                .file_name()
                .to_str()
                .and_then(|s| s.parse::<i32>().ok())
                .filter(|v| *v > 1)
            else {
                continue;
            };
            // Borrow argv0 for negative matches. Keep the same length, UTF-8,
            // freshness and no-follow rules as read_cmdline. Never use a UID
            // or command cache to grant affinity or a game exemption.
            command.clear();
            let path=entry.path();
            if p.root==Path::new("/") {
                use std::os::unix::fs::MetadataExt;
                if entry.metadata().is_ok_and(|m|m.is_dir() && unrelated_uid(m.uid(),&registered)) {continue;}
            }
            let path=path.join("cmdline");
            if crate::open_read(&path).and_then(|f|f.take(4097).read_to_end(&mut command)).is_err() || command.len()>4096 {continue;}
            let Ok(package)=std::str::from_utf8(command.split(|b|*b==0).next().unwrap_or_default()) else {continue;};
            if package.is_empty() || !packages.contains(package) {continue;}
            let Some(uid) = ids.lookup(package) else {
                continue;
            };
            if read_uid(p, pid, pid).ok().flatten() != Some(uid) {
                continue;
            }
            let Some(st) = read_stat(p, pid, pid).ok().flatten() else {
                continue;
            };
            sessions.push(Session {
                pid,
                uid,
                start: st.start,
                package:package.to_owned(),
            });
        }
        sessions.sort_by_key(|s| (input.package.as_ref() != Some(&s.package), s.pid));
        self.starts
            .retain(|k, _| sessions.iter().any(|s| *k == (s.pid, s.start)));
        self.pass = Pass::default();
        self.pass.registry = Some(ids);
        for app in sessions {
            if self.reserved_game.as_deref() == Some(crate::config::package(&app.package)) {
                continue;
            }
            let start = *self.starts.entry((app.pid, app.start)).or_insert(input.now);
            if input.now.saturating_sub(start) >= delay {
                self.pass.queue.push_back(app);
            } else {
                self.next_scan = self.next_scan.min(start + delay);
            }
        }
        Ok(())
    }
    fn task_request(
        &self, p: &Paths, app: &Session, tid: i32, plan: Plan,
        last_group: &mut Option<(String, Mask)>,
    ) -> Option<Request> {
        let st = read_stat(p, app.pid, tid).ok()??;
        if (tid == app.pid && st.start != app.start) || !rules::safe_custom(&st) {return None;}
        // Do not read affinity, per-thread UIDs or cpusets for selectors
        // that cannot bind anything. Stale leases are still drained below.
        let requested=if let Some(t)=self.rules.lookup(&app.package,st.name()) {
            plan.resolve(t).filter(|m|*m!=0)?
        } else {
            self.profile.app_target(&app.package,plan,st.name(),plan.online,plan.online)?
        };
        if read_uid(p,app.pid,tid).ok()?? != app.uid {return None;}
        let mask = affinity_get(tid).ok()??;
        // Proposal only. The batch checks online again and verified() rereads
        // both cpuset and online around every individual write.
        let group = cpuset_group(p, app.pid, tid, false).ok()??;
        let live = match last_group {
            Some((name, m)) if *name == group => *m,
            _ => {
                let m = effective_cpuset(p, &group).ok()?? & plan.online;
                *last_group = Some((group, m));
                m
            }
        };
        if live == 0 {
            return None;
        }
        let target=requested & live;
        if target==0 {return None;}
        let previous = self
            .owned
            .get(&tid)
            .filter(|r| {
                r.pid == app.pid
                    && r.uid == app.uid
                    && r.process_start == app.start
                    && r.task_start == st.start
            })
            .cloned();
        // 纠正偏离不能覆盖首次接管前的范围，否则关闭时无法准确归还。
        let before = previous.as_ref().map_or(mask, |r| r.before);
        Some(Request {
            row: Owned {
                pid: app.pid,
                tid,
                uid: app.uid,
                process_start: app.start,
                task_start: st.start,
                before,
                applied: target,
                role: Role::Custom,
                pending: true,
            },
            name: st,
            expected: mask,
            package: app.package.clone(),
            previous,
        })
    }
    fn verified(p: &Paths, q: &Request, mask: Mask) -> bool {
        let r = &q.row;
        read_stat(p, r.pid, r.pid)
            .ok()
            .flatten()
            .is_some_and(|s| s.start == r.process_start)
            && read_uid(p, r.pid, r.pid).ok().flatten() == Some(r.uid)
            && read_cmdline(p, r.pid).ok().flatten().as_ref() == Some(&q.package)
            && read_stat(p, r.pid, r.tid).ok().flatten().is_some_and(|s| {
                s.start == r.task_start && s.name() == q.name.name() && rules::safe_custom(&s)
            })
            && read_uid(p, r.pid, r.tid).ok().flatten() == Some(r.uid)
            && allowed(p, r.pid, r.tid, false)
                .ok()
                .flatten()
                .is_some_and(|v| r.applied & !v == 0)
            && affinity_get(r.tid).ok().flatten() == Some(mask)
    }

    // 先一次性持久化整批意图，再逐项检查线程身份、配置版本、授权及回读。
    fn apply_batch(
        &mut self,
        p: &Paths,
        requests: Vec<Request>,
        permit: &impl Fn() -> bool,
    ) -> io::Result<()> {
        if requests.is_empty() {
            return self.flush_if_dirty(p);
        }
        for q in &requests {
            self.owned.insert(q.row.tid, q.row.clone());
        }
        if let Err(e) = self.save(p) {
            for q in requests {
                self.undo_intent(q);
            }
            return Err(e);
        }
        for q in requests {
            let tid = q.row.tid;
            if !Self::verified(p, &q, q.expected)
                || !permit()
                || !affinity_set(tid, q.row.applied).unwrap_or(false)
            {
                self.undo_intent(q);
                continue;
            }
            if Self::verified(p, &q, q.row.applied) {
                if q.row.before == q.row.applied {
                    self.owned.remove(&tid);
                } else if let Some(r) = self.owned.get_mut(&tid) {
                    r.pending = false;
                }
            } else {
                self.restore_one(p, tid, &mut LeaderHint::default())?;
            }
        }
        self.dirty = true;
        self.flush_if_dirty(p)
    }
    fn undo_intent(&mut self, q: Request) {
        if let Some(old) = q.previous {
            self.owned.insert(old.tid, old);
        } else {
            self.owned.remove(&q.row.tid);
        }
        self.dirty = true;
    }
    fn restore_many(&mut self, p: &Paths, tids: &[i32]) -> io::Result<()> {
        let mut hint = LeaderHint::default();
        for &tid in tids {
            self.restore_one(p, tid, &mut hint)?;
        }
        self.flush_if_dirty(p)
    }
    fn restore_one(&mut self, p: &Paths, tid: i32, hint: &mut LeaderHint) -> io::Result<()> {
        let Some(r) = self.owned.get_mut(&tid) else {
            return Ok(());
        };
        // A failed retry with identical pending bytes needs no new journal.
        // Keep any earlier dirty bit (including a failed atomic publication).
        self.dirty |= !r.pending;
        r.pending = true;
        let check = |leader: &mut LeaderHint| -> io::Result<Restore> {
            if !leader.matches(p, r)?
                || (r.pid != tid && (read_stat(p, r.pid, tid)?.map(|s| s.start) != Some(r.task_start)
                    || read_uid(p, r.pid, tid)? != Some(r.uid)))
            {
                return Ok(Restore::Done);
            }
            let Some(live) = allowed(p, r.pid, tid, false)? else {
                return Ok(Restore::Pending);
            };
            let Some(cur) = affinity_get(tid)? else {
                return Ok(Restore::Pending);
            };
            // 退出时仅恢复本模块仍持有的范围。后台组可能不允许完整的原始掩码。
            if cur == r.before || cur == (r.before & live) {
                return Ok(Restore::Done);
            }
            if cur == r.applied || cur == (r.applied & live) {
                return Ok(if r.before & live != 0 {
                    Restore::Write(r.before & live)
                } else {
                    Restore::Pending
                });
            }
            Ok(Restore::Done)
        };
        match check(hint).unwrap_or(Restore::Pending) {
            Restore::Pending => return Ok(()),
            Restore::Write(mask) => {
                // The write guard must reread the leader even on a hint hit.
                if check(&mut LeaderHint::default()).ok() != Some(Restore::Write(mask))
                    || !affinity_set(tid, mask).unwrap_or(false)
                {
                    return Ok(());
                }
                let Some(live) = allowed(p, r.pid, tid, false).ok().flatten() else {
                    return Ok(());
                };
                if affinity_get(tid).ok().flatten() != Some(r.before & live) {
                    return Ok(());
                }
            }
            Restore::Done => {}
        }
        self.owned.remove(&tid);
        self.dirty = true;
        Ok(())
    }
    pub(crate) fn has_pending(&self) -> bool {
        self.owned.values().any(|r| r.pending)
    }
    fn unrelated(p: &Paths, row: &Owned, name: &str) -> bool {
        read_cmdline(p, row.pid).ok().flatten().is_some_and(|cmd| {
            profile::valid_package(&cmd) && crate::config::package(&cmd) != name
        }) && read_stat(p, row.pid, row.pid).ok().flatten().is_some_and(|s| s.start == row.process_start)
            && read_uid(p, row.pid, row.pid).ok().flatten() == Some(row.uid)
    }

    /// Ordinary affinity sync can add pending returns after game admission.
    /// Verify the final set before advertising a handoff; never retry a write here.
    pub(crate) fn confirm_game_clear(&mut self, p: &Paths, name: &str) -> bool {
        if !self.game_clear || self.reserved_game.as_deref() != Some(name) || self.dirty {
            return false;
        }
        let mut verified = BTreeSet::new();
        self.game_clear = self.owned.values().filter(|r| r.pending).all(|r| {
            !verified.insert((r.pid, r.process_start, r.uid)) || Self::unrelated(p, r, name)
        });
        self.game_clear
    }

    /// Stop only the selected package's affinity writes. Invalidate partially
    /// scanned batches on both edges; other applications retain their leases.
    pub(crate) fn reserve_game(&mut self, p: &Paths, game: Option<&str>) -> io::Result<bool> {
        if game.is_some() {
            self.load(p)?;
        }
        let changed = self.reserved_game.as_deref() != game;
        if changed {
            self.pass = Pass::default();
            self.next_scan = 0;
            self.reserved_game = game.map(str::to_owned);
            self.game_clear = false;
        }
        let Some(name) = game else { return Ok(true) };
        if self.game_clear && !self.has_pending() && !self.dirty {
            return Ok(true);
        }
        // No new game requests can enter while reserved. Recheck outstanding
        // returns by process identity, not UID alone (shared UIDs are valid).
        let rescan = !self.game_clear;
        self.game_clear = false;
        let mut owners = BTreeMap::new();
        let mut release = Vec::new();
        for row in self.owned.values().filter(|r| rescan || r.pending) {
            let key = (row.pid, row.process_start, row.uid);
            let unrelated = owners.entry(key).or_insert_with(|| Self::unrelated(p, row, name));
            if !*unrelated {
                release.push(row.tid);
            }
        }
        self.restore_many(p, &release)?;
        self.game_clear = release.iter().all(|tid| !self.owned.contains_key(tid));
        Ok(self.game_clear)
    }

    pub(crate) fn yield_tasks(&mut self, p: &Paths) -> io::Result<()> {
        self.load(p)?;
        self.pass = Pass::default();
        self.starts.clear();
        self.next_scan = 0;
        self.plan = None;
        self.enabled = false;
        self.candidates = 0;
        self.scene = "";
        self.focus = None;
        self.retry_cursor = 0;
        let all: Vec<_> = self.owned.keys().copied().collect();
        self.restore_many(p, &all)?;
        self.state = if self.has_pending() { "pending" } else { "off" };
        self.why = if self.has_pending() { "restore" } else { "off" };
        Ok(())
    }
    pub(crate) fn release(&mut self, p: &Paths) -> io::Result<()> {
        self.yield_tasks(p)?;
        if self.has_pending() {
            return Err(err("affinity restore pending"));
        }
        Ok(())
    }
    fn stop_reason(&mut self, p: &Paths, why: &'static str) -> io::Result<()> {
        self.yield_tasks(p)?;
        if !self.has_pending() && why != "off" {
            self.state = "wait";
            self.why = why;
        }
        Ok(())
    }
    pub(crate) fn step(
        &mut self,
        p: &Paths,
        cfg: &Config,
        input: &Input,
        generation: [u64; 9],
        permit: impl Fn() -> bool,
    ) -> io::Result<()> {
        if p.root != Path::new("/") && !cfg!(test) {
            return Ok(());
        }
        self.load(p)?;
        if self.generation != Some(generation) {
            self.yield_tasks(p)?;
            self.generation = Some(generation);
        }
        let daily = cfg.enabled("THREAD_ALLOC");
        let game = cfg.enabled("THREAD_ALLOC_GAME");
        if cfg.smart || !(daily || game) {
            return self.stop_reason(p, "off");
        }
        if self.invalid_rules {
            return self.stop_reason(p, "rules");
        }
        if self.invalid_profile {
            return self.stop_reason(p, "profile");
        }
        let (revision, profile) = (self.rule_version, self.profile_version);
        let authorized = || {
            permit()
                && !lifecycle::paused(p)
                && !lifecycle::blocked(p)
                && !lifecycle::stopping()
                && rules::version(p) == revision
                && rules::profile_version(p) == profile
        };
        if !authorized() {
            return self.stop_reason(p, "handoff");
        }
        let now = input.now;
        let started = Instant::now();
        let Some(online) = online_mask(p) else {
            return self.stop_reason(p, "topology");
        };
        if self.plan.is_some_and(|a| a.online != online) {
            self.yield_tasks(p)?;
        }
        // Do not wait for a full ordinary sweep to retry outstanding returns.
        // A blocked task cannot be reclaimed, but other apps can still run.
        if self.has_pending() {
            // Only background retries are sliced. Explicit release and game
            // handoff always drain their full set. Wrap past blocked low TIDs.
            use std::ops::Bound::{Excluded, Unbounded};
            let pending: Vec<_> = self.owned.range((Excluded(self.retry_cursor), Unbounded))
                .chain(self.owned.range(..=self.retry_cursor))
                .filter_map(|(&tid, r)| r.pending.then_some(tid))
                .take(RETRY_BATCH)
                .collect();
            self.retry_cursor = pending.last().copied().unwrap_or_default();
            self.restore_many(p, &pending)?;
            self.state = if self.has_pending() {
                "pending"
            } else if self.owned.is_empty() {
                "wait"
            } else {
                "active"
            };
            self.why = if self.has_pending() { "restore" } else { "-" };
        }
        self.scene = match (daily, game) {
            (true, true) => "both",
            (true, false) => "daily",
            _ => "game",
        };
        self.enabled = true;
        // 焦点只用于新应用的优先发现，不再作为持续绑核的条件。
        if let Some(name) = input
            .package
            .as_ref()
            .filter(|name| input.confirmed && self.focus.as_ref() != Some(*name))
        {
            // Foreground is a discovery hint, not a reason to walk every
            // process on *each unrelated* switch. If we have any requests,
            // keep the immediate sweep for cpuset clipping and restoration.
            let urgent=!self.owned.is_empty() || self.dirty || self.plan.is_none_or(|plan| {
                let matches=|target:&str|crate::config::package(target)==name;
                self.rules.packages().any(matches) || self.profile.packages(plan).any(matches)
            });
            self.focus = Some(name.clone());
            if urgent {self.next_scan = 0;}
        }
        if self.pass.queue.is_empty() {
            if now < self.next_scan {
                return Ok(());
            }
            let plan = topology(p).unwrap_or_else(|| Plan::physical(online));
            if plan.online != online {
                return self.stop_reason(p, "topology");
            }
            self.plan = Some(plan);
            self.next_scan =
                now.saturating_add(i64::from(config_num(cfg, "THREAD_SCAN_SEC", 8, 2, 30)) * 1000);
            if self.discover(p, cfg, plan, input).is_err() {
                return self.stop_reason(p, "identity");
            }
        }
        let plan = self.plan.ok_or_else(|| err("missing CPU topology"))?;
        let registration = self.pass.registry.as_ref().map(|ids| ids.version);
        let authorized = || authorized() && registration.is_none_or(|v| v.current(p));
        // Yield once at the existing scan deadline. A pass already overdue
        // (or expedited by a focus change) must still make normal progress.
        let remaining = self.next_scan.saturating_sub(now);
        let mut batch = Vec::new();
        let mut last_group = None;
        // 逐批推进，避免超多线程进程长时间阻塞同一守护的其他工作。
        for index in 0..512 {
            if index > 0 && remaining > 0 && started.elapsed().as_millis() >= remaining as u128 {
                break;
            }
            let Some(app) = self.pass.queue.front() else {
                break;
            };
            if self.pass.tasks.is_none() {
                self.pass.tasks = fs::read_dir(p.root.join(format!("proc/{}/task", app.pid))).ok();
            }
            let Some(entry) = self.pass.tasks.as_mut().and_then(Iterator::next) else {
                self.pass.queue.pop_front();
                self.pass.tasks = None;
                continue;
            };
            let Some(tid) = entry
                .ok()
                .and_then(|e| e.file_name().to_str()?.parse::<i32>().ok())
                .filter(|t| *t > 1)
            else {
                continue;
            };
            if self.pass.seen.contains(&tid) || self.owned.get(&tid).is_some_and(|r| r.pending) {
                continue;
            }
            let Some(q) = self.task_request(p, app, tid, plan, &mut last_group) else {
                continue;
            };
            self.pass.matches += 1;
            if q.row.applied == q.expected {
                if q.previous
                    .as_ref()
                    .is_some_and(|r| r.applied == q.row.applied && !r.pending)
                {
                    self.pass.seen.insert(tid);
                }
                continue;
            }
            if self.owned.len() + batch.len() >= MAX_CUSTOM && q.previous.is_none() {
                self.pass.limited = true;
                continue;
            }
            self.pass.seen.insert(tid);
            batch.push(q);
        }
        if !authorized() || online_mask(p) != Some(online) {
            return self.stop_reason(p, "handoff");
        }
        if !batch.is_empty() && !self.pass.registry.as_ref().is_some_and(|ids| ids.confirm(p)) {
            return self.stop_reason(p, "identity");
        }
        self.apply_batch(p, batch, &authorized)?;
        if !authorized() {
            return self.stop_reason(p, "handoff");
        }
        if self.pass.queue.is_empty() {
            let stale = self
                .owned
                .values()
                .filter(|r| !r.pending && !self.pass.seen.contains(&r.tid))
                .map(|r| r.tid)
                .collect::<Vec<_>>();
            self.restore_many(p, &stale)?;
            self.candidates = self.pass.matches;
        } else {
            self.candidates = self.pass.matches.max(self.owned.len());
        }
        let active = self.owned.values().any(|r| !r.pending);
        self.state = if self.has_pending() {
            "pending"
        } else if active {
            "active"
        } else {
            "wait"
        };
        self.why = if self.has_pending() {
            "restore"
        } else if self.pass.limited {
            "limit"
        } else if active {
            "-"
        } else if self.candidates > 0 {
            "matched"
        } else {
            "idle"
        };
        Ok(())
    }
    pub(crate) fn status(&self, out: &mut String) {
        let pending = self.owned.values().filter(|r| r.pending).count();
        let active = self.owned.len() - pending;
        let _=writeln!(out,"ta_bind_api=1\nta_rules_api=1\nta_profile_api=1\nta_custom={active}\nta_rules_count={}",self.rules.count);
        let _=writeln!(out,"ta_tune_api=1\nta_scene={}\nta_state={}\nta_why={}\nta_enabled={}\nta_candidates={}\nta_pending={pending}\nta_active={active}\nta_maint=0\nta_io=0\nta_render=0\nta_work=0",self.scene,self.state,self.why,u8::from(self.enabled),self.candidates);
        if pending != 0 && self.game_clear && !self.dirty {
            if let Some(name) = self.reserved_game.as_deref().filter(|s| crate::config::valid_package(s)) {
                let _ = writeln!(out, "ta_game_clear={name}");
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn truncated_utf8_never_authorizes_a_task() {
        let mut raw = b"900 (worker)\xe4\xb8) S".to_vec();
        for field in 4..=44 {
            raw.extend_from_slice(if field == 22 { b" 123" } else { b" 0" });
        }
        let st = proc_stat(&raw, 900).unwrap();
        assert_eq!(st.start, 123);
        assert!(!rules::safe_custom(&st));
        assert!(proc_stat(&raw, 901).is_none());
        assert!(task_gone(&io::Error::from_raw_os_error(libc::ESRCH)));
        assert!(!task_gone(&io::Error::from_raw_os_error(libc::EACCES)));
    }
    #[test]
    fn masks_are_strict() {
        assert_eq!(cpulist(b"0-1,3"), Some(0b1011));
        assert_eq!(cpulist(b"1,1"), None);
        assert_eq!(cpulist(b"0-64"), None);
        assert_eq!(cpulist(b"0-63"), Some(u64::MAX));
        assert_eq!(cpulist(b"1,33,63"), Some(2 | (1 << 33) | (1 << 63)));
        assert_eq!(kernel_mask(&[1 << 40, 0]), Some(1 << 40));
        assert_eq!(kernel_mask(&[3, 1]), None);
        assert_eq!(cpulist(b"0-16"), Some(0x1ffff));
        assert_eq!(count(0b11), 2);
    }
}
