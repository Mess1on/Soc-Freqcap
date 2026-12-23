// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0
//! Conservative, single-owner affinity hints for already verified foreground apps.
//! This module never moves a task between cgroups, changes priority, or writes a
//! frequency control.  A journal row is written before every kernel write.
use crate::{
    config::{Config, Mode},
    daemon::Input,
    lifecycle, Paths,
};
use sf_device::Policy;
use std::{fmt::Write as FmtWrite, fs, io, path::Path};

const MAX_TASKS: usize = 16;
const CPU_BYTES: usize = 128;
const APP_UID_LOW: u32 = 10_000;
const APP_UID_HIGH: u32 = 19_999;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Role {
    Maint,
    Io,
    Render,
    Work,
}
impl Role {
    fn n(self) -> usize {
        match self {
            Self::Maint => 0,
            Self::Io => 1,
            Self::Render => 2,
            Self::Work => 3,
        }
    }
}

#[derive(Clone, Copy)]
struct Stat {
    name: [u8; 32],
    len: usize,
    start: u64,
    ticks: u64,
    nice: i64,
    policy: u64,
}
impl Stat {
    fn name(&self) -> &str {
        std::str::from_utf8(&self.name[..self.len]).unwrap_or("")
    }
}
#[derive(Clone, Copy, Default)]
struct Runtime {
    run: u64,
    wait: u64,
    valid: bool,
}
#[derive(Clone, Copy)]
struct Plan {
    online: u32,
    nonpeak: u32,
    low: u32,
    mid: u32,
}
#[derive(Clone)]
struct Session {
    pid: i32,
    uid: u32,
    start: u64,
    package: String,
}
#[derive(Clone)]
struct Candidate {
    tid: i32,
    role: Role,
    stat: Stat,
    before: u32,
    runtime: Runtime,
    last_ticks: u64,
    last_now: i64,
    steady: u8,
    target: u32,
}
#[derive(Clone)]
struct Owned {
    pid: i32,
    tid: i32,
    uid: u32,
    process_start: u64,
    task_start: u64,
    before: u32,
    applied: u32,
    role: Role,
    pending: bool,
}

#[derive(Default)]
pub(crate) struct Threads {
    loaded: bool,
    dirty: bool,
    owned: Vec<Owned>,
    candidates: Vec<Candidate>,
    session: Option<Session>,
    next_scan: i64,
    not_before: i64,
    scene: &'static str,
    state: &'static str,
    why: &'static str,
    enabled: bool,
    maint: usize,
    io: usize,
    render: usize,
    work: usize,
}

fn err(s: &'static str) -> io::Error {
    io::Error::other(s)
}
fn text(path: &Path, limit: usize) -> io::Result<Vec<u8>> {
    crate::read_small(path, limit)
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
fn valid_mask(m: u32) -> bool {
    m != 0 && (m & !0xffff) == 0
}
fn count(m: u32) -> usize {
    m.count_ones() as usize
}

fn cpulist(raw: &[u8]) -> Option<u32> {
    crate::controls::mask(std::str::from_utf8(raw).ok()?)
}

fn online_mask(p: &Paths) -> Option<u32> {
    cpulist(&text(&p.cpus().join("online"), 256).ok()?)
}

fn proc_stat(raw: &[u8], wanted: i32) -> Option<Stat> {
    // comm 可能在 UTF-8 多字节字符中间被内核截断。仅解析两端数字；
    // 非法编码的线程仍能核对出生时间，但不会匹配任何调度角色。
    let open = raw.iter().position(|&b| b == b'(')?;
    let close = raw.iter().rposition(|&b| b == b')')?;
    let tid: i32 = std::str::from_utf8(&raw[..open]).ok()?.trim().parse().ok()?;
    if tid != wanted || close <= open || close + 2 >= raw.len() {
        return None;
    }
    let name = &raw[open + 1..close];
    if name.len() >= 32 {
        return None;
    }
    let rest = std::str::from_utf8(&raw[close + 1..]).ok()?.split_whitespace().collect::<Vec<_>>();
    // Fields after the closing ')' begin at field 3.
    if rest.len() <= 38 {
        return None;
    }
    let ticks = rest
        .get(11)?
        .parse::<u64>()
        .ok()?
        .checked_add(rest.get(12)?.parse().ok()?)?;
    let nice = rest.get(16)?.parse::<i64>().ok()?;
    let start = rest.get(19)?.parse::<u64>().ok()?;
    let policy = rest.get(38)?.parse::<u64>().ok()?;
    if start == 0 {
        return None;
    }
    let mut copied = [0u8; 32];
    copied[..name.len()].copy_from_slice(name);
    Some(Stat {
        name: copied,
        len: name.len(),
        start,
        ticks,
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
    let v = line
        .split_whitespace()
        .skip(1)
        .map(|x| x.parse::<u32>().ok())
        .collect::<Option<Vec<_>>>()?;
    (v.len() == 4 && v.iter().all(|x| *x == v[0]) && app_uid(v[0])).then_some(v[0])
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
fn effective_cpuset(p: &Paths, group: &str) -> io::Result<Option<u32>> {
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
            match text(&path, 256) {
                Ok(v) => return Ok(cpulist(&v)),
                Err(e) if e.kind() == io::ErrorKind::NotFound => {}
                Err(e) => return Err(e),
            }
        }
    }
    Ok(None)
}
fn allowed(p: &Paths, pid: i32, tid: i32, foreground: bool) -> io::Result<Option<u32>> {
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

fn affinity_get(tid: i32) -> io::Result<Option<u32>> {
    let mut words = [0u64; CPU_BYTES / 8];
    // SAFETY: the buffer is valid for the exact size passed to the libc call.
    let rc = unsafe {
        libc::sched_getaffinity(tid, CPU_BYTES, words.as_mut_ptr() as *mut libc::cpu_set_t)
    };
    if rc != 0 {
        return Ok(None);
    }
    if words[1..].iter().any(|b| *b != 0) || words[0] > 65535 {
        return Ok(None);
    }
    let m = words[0] as u32;
    Ok(valid_mask(m).then_some(m))
}
fn affinity_set(tid: i32, mask: u32) -> io::Result<bool> {
    if !valid_mask(mask) {
        return Ok(false);
    }
    let mut words = [0u64; CPU_BYTES / 8];
    words[0] = mask.into();
    // SAFETY: the buffer is a zeroed Linux cpu mask and the size is explicit.
    let rc = unsafe {
        libc::sched_setaffinity(tid, CPU_BYTES, words.as_ptr() as *const libc::cpu_set_t)
    };
    Ok(rc == 0)
}

fn runtime(p: &Paths, pid: i32, tid: i32) -> Runtime {
    let path = p.root.join(format!("proc/{pid}/task/{tid}/schedstat"));
    let Ok(v) = text(&path, 128) else {
        return Runtime::default();
    };
    let mut it = v
        .split(|b| b.is_ascii_whitespace())
        .filter(|x| !x.is_empty())
        .map(parse_num);
    let (Some(Some(run)), Some(Some(wait)), Some(Some(n))) = (it.next(), it.next(), it.next())
    else {
        return Runtime::default();
    };
    if it.next().is_some() || run == 0 || n == 0 {
        Runtime::default()
    } else {
        Runtime {
            run,
            wait,
            valid: true,
        }
    }
}

fn role(name: &str, game: bool, nice: i64, policy: u64) -> Option<Role> {
    if nice < 0 || (policy != 0 && policy != 3) {
        return None;
    }
    if game {
        // Restrict only low-load submission helpers, not the main RenderThread.
        if matches!(name, "RHIThread" | "GfxDeviceWorker" | "VulkanSubmit") {
            return Some(Role::Render);
        }
        if name == "Job.Worker"
            || name == "Job.worker"
            || numbered(name, "Job.Worker")
            || numbered(name, "Job.worker")
            || name == "TaskGraphNP"
            || numbered(name, "TaskGraphNP")
        {
            return Some(Role::Work);
        }
        return None;
    }
    const MAINT: [&str; 8] = [
        "Profile Saver",
        "Jit thread pool",
        "FinalizerDaemon",
        "HeapTaskDaemon",
        "ReferenceQueueD",
        "CleanupReferenc",
        "FileObserver",
        "PerfettoHprof",
    ];
    const IO: [&str; 11] = [
        "queued-work-loo",
        "SharedPreferenc",
        "OkHttp DiskLruC",
        "DiskLruCache",
        "glide-disk-cach",
        "Chrome_FileThre",
        "Chrome_CacheThr",
        "CookieMonster",
        "RoomDatabase",
        "AsyncDiskWrite",
        "SQLiteLog",
    ];
    if MAINT.contains(&name) {
        return Some(Role::Maint);
    }
    if IO.contains(&name)
        || numbered(name, "arch_disk_io_")
        || numbered(name, "WM.task-")
        || numbered(name, "disk-cache-")
        || numbered(name, "Room-IO-")
    {
        return Some(Role::Io);
    }
    None
}
fn numbered(name: &str, stem: &str) -> bool {
    let Some(rest) = name.strip_prefix(stem) else {
        return false;
    };
    let rest = rest.trim_start();
    !rest.is_empty() && rest.bytes().all(|b| b.is_ascii_digit())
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
fn topology(policies: &[Policy]) -> Option<Plan> {
    let mut online = 0u32;
    let mut seen = 0u32;
    let mut max = 0i64;
    let mut min = i64::MAX;
    for p in policies {
        if p.members == 0 || p.members & !0xffff != 0 || p.hw_max <= 0 || seen & p.members != 0 {
            return None;
        }
        seen |= p.members;
        online |= p.members;
        max = max.max(p.hw_max);
        min = min.min(p.hw_max);
    }
    if count(online) < 2 || max <= 0 || min == i64::MAX {
        return None;
    }
    let mut nonpeak = 0;
    let mut low = 0;
    let mut mid = 0;
    for p in policies {
        if p.hw_max < max {
            nonpeak |= p.members;
        }
        if p.hw_max == min {
            low |= p.members;
        }
        if p.hw_max > min && p.hw_max < max {
            mid |= p.members;
        }
    }
    (count(nonpeak) >= 2).then_some(Plan {
        online,
        nonpeak,
        low,
        mid,
    })
}
fn zone(role: Role, mode: i32, plan: Plan) -> u32 {
    if mode == 2 {
        return 0;
    }
    let z = match role {
        Role::Maint if mode == 1 => plan.nonpeak,
        Role::Maint => {
            if count(plan.low) >= 2 {
                plan.low
            } else {
                plan.nonpeak
            }
        }
        Role::Io if mode == 1 => {
            if count(plan.low) >= 2 {
                plan.low
            } else {
                0
            }
        }
        Role::Io => plan.nonpeak,
        Role::Work if mode == 1 => plan.mid,
        Role::Work => plan.nonpeak,
        Role::Render if mode == 1 => plan.online & !plan.nonpeak,
        Role::Render => plan.online & !plan.low,
    };
    if count(z) >= 2 { z } else { 0 }
}

#[derive(Debug, PartialEq, Eq)]
enum Restore {
    Done,
    Pending,
    Write,
}

fn restore_action(before: u32, applied: u32, cur: u32, live: u32) -> Restore {
    if cur == before {
        return Restore::Done;
    }
    // Hotplug/cpuset changes can clip either our hint or a racing restore.
    if before & live != before && (cur == applied || cur == applied & live || cur == before & live)
    {
        return Restore::Pending;
    }
    if cur == applied {
        Restore::Write
    } else {
        Restore::Done
    } // external owner
}

fn valid_boot(s: &str) -> bool {
    s.len() == 36
        && s.bytes().enumerate().all(|(i, b)| match i {
            8 | 13 | 18 | 23 => b == b'-',
            _ => b.is_ascii_hexdigit(),
        })
}

fn boot_id(p: &Paths) -> io::Result<String> {
    let v = text(&p.root.join("proc/sys/kernel/random/boot_id"), 64)?;
    let s = std::str::from_utf8(&v).ok().map(str::trim).unwrap_or("");
    if valid_boot(s) {
        Ok(s.to_owned())
    } else {
        Err(err("invalid boot id"))
    }
}

impl Threads {
    fn save(&mut self, p: &Paths) -> io::Result<()> {
        if self.owned.is_empty() {
            match fs::remove_file(p.runtime.join("affinity.saved")) {
                Ok(()) => {}
                Err(e) if e.kind() == io::ErrorKind::NotFound => {}
                Err(e) => return Err(e),
            }
            self.dirty = false;
            return Ok(());
        }
        let id = boot_id(p)?;
        let mut out = format!("v1 {id}\n");
        for r in &self.owned {
            let _ = writeln!(
                out,
                "{} {} {} {} {} {:x} {:x} {}",
                r.pid,
                r.tid,
                r.uid,
                r.process_start,
                r.task_start,
                r.before,
                r.applied,
                r.role.n()
            );
        }
        lifecycle::write_atomic(&p.runtime, "affinity.saved", out.as_bytes())?;
        self.dirty = false;
        Ok(())
    }
    fn load(&mut self, p: &Paths) -> io::Result<()> {
        if self.loaded {
            return Ok(());
        }
        let raw = match text(&p.runtime.join("affinity.saved"), 8192) {
            Ok(v) => v,
            Err(e) if e.kind() == io::ErrorKind::NotFound => {
                self.loaded = true;
                return Ok(());
            }
            Err(e) => return Err(e),
        };
        if p.root != Path::new("/") || !raw.ends_with(b"\n") {
            return Err(err("unexpected affinity source"));
        }
        let mut lines = std::str::from_utf8(&raw)
            .map_err(|_| err("invalid journal"))?
            .lines();
        let Some(header) = lines.next() else {
            return Err(err("bad affinity journal"));
        };
        let mut hi = header.split_whitespace();
        if hi.next() != Some("v1") {
            return Err(err("bad affinity journal"));
        }
        let saved_boot = hi
            .next()
            .filter(|id| valid_boot(id))
            .ok_or_else(|| err("bad affinity journal"))?;
        if hi.next().is_some() {
            return Err(err("bad affinity journal"));
        }
        let mut rows = Vec::new();
        for line in lines.filter(|x| !x.is_empty()) {
            let f = line.split_whitespace().collect::<Vec<_>>();
            if f.len() != 8 {
                return Err(err("bad affinity journal"));
            }
            let nums = (
                f[0].parse::<i32>(),
                f[1].parse::<i32>(),
                f[2].parse::<u32>(),
                f[3].parse::<u64>(),
                f[4].parse::<u64>(),
                u32::from_str_radix(f[5], 16),
                u32::from_str_radix(f[6], 16),
                f[7].parse::<usize>(),
            );
            let (Ok(pid), Ok(tid), Ok(uid), Ok(ps), Ok(ts), Ok(before), Ok(applied), Ok(rr)) = nums
            else {
                return Err(err("bad affinity journal"));
            };
            if pid <= 1
                || tid <= 1
                || pid == tid
                || !app_uid(uid)
                || ps == 0
                || ts < ps
                || !valid_mask(before)
                || !valid_mask(applied)
                || applied == before
                || applied & !before != 0
                || count(applied) < 2
                || rr > 3
            {
                return Err(err("bad affinity journal"));
            }
            let r = [Role::Maint, Role::Io, Role::Render, Role::Work][rr];
            rows.push(Owned {
                pid,
                tid,
                uid,
                process_start: ps,
                task_start: ts,
                before,
                applied,
                role: r,
                pending: true,
            });
            if rows.len() > MAX_TASKS {
                return Err(err("too many affinity rows"));
            }
        }
        if saved_boot == boot_id(p)? {
            self.owned = rows;
        } else {
            self.dirty = true;
        }
        self.loaded = true;
        Ok(())
    }
    fn flush_if_dirty(&mut self, p: &Paths) -> io::Result<()> {
        if self.dirty {
            self.save(p)
        } else {
            Ok(())
        }
    }
    fn owned_index(&self, tid: i32) -> Option<usize> {
        self.owned.iter().position(|r| r.tid == tid)
    }

    fn process(&self, p: &Paths, package: &str) -> io::Result<Option<Session>> {
        let mut found: Option<Session> = None;
        // cpuset 切换期间，部分 ROM 的主进程只在 cpuctl 的 top-app 中。
        // 仍需前台包名、主进程 UID、出生时间及 cpuset 全部吻合。
        let mut ids = std::collections::BTreeSet::new();
        for file in ["dev/cpuset/top-app/cgroup.procs", "dev/cpuctl/top-app/cgroup.procs",
                     "sys/fs/cgroup/top-app/cgroup.procs"] {
            let Ok(bytes) = text(&p.root.join(file), 4096) else { continue };
            let Ok(names) = std::str::from_utf8(&bytes) else { return Ok(None) };
            for s in names.split_ascii_whitespace() {
                let Ok(pid) = s.parse::<i32>() else { return Ok(None) };
                if pid > 1 { ids.insert(pid); }
                if ids.len() > 128 { return Ok(None); }
            }
        }
        for pid in ids {
            if read_cmdline(p, pid).ok().flatten().as_deref() != Some(package) {
                continue;
            }
            let Some(st) = read_stat(p, pid, pid)? else {
                continue;
            };
            let Some(uid) = read_uid(p, pid, pid)? else {
                continue;
            };
            if !app_uid(uid) {
                continue;
            }
            if allowed(p, pid, pid, true)?.is_none() {
                continue;
            }
            if found.is_some() {
                return Ok(None);
            }
            found = Some(Session {
                pid,
                uid,
                start: st.start,
                package: package.to_owned(),
            });
        }
        Ok(found)
    }
    fn task(
        p: &Paths,
        app: &Session,
        tid: i32,
        game: bool,
    ) -> io::Result<Option<(Stat, Role, u32, u32)>> {
        let Some(st) = read_stat(p, app.pid, tid)? else {
            return Ok(None);
        };
        let Some(role) = role(st.name(), game, st.nice, st.policy) else {
            return Ok(None);
        };
        if read_uid(p, app.pid, tid)? != Some(app.uid) {
            return Ok(None);
        }
        let Some(live) = allowed(p, app.pid, tid, true)? else {
            return Ok(None);
        };
        Ok(affinity_get(tid)?.map(|cur| (st, role, live, cur)))
    }

    fn restore_one(&mut self, p: &Paths, idx: usize) -> io::Result<()> {
        self.owned[idx].pending = true;
        let r = &self.owned[idx];
        let check = || -> io::Result<Restore> {
            if read_stat(p, r.pid, r.pid)?.map(|s| s.start) != Some(r.process_start)
                || read_stat(p, r.pid, r.tid)?.map(|s| s.start) != Some(r.task_start)
                || read_uid(p, r.pid, r.pid)? != Some(r.uid)
                || read_uid(p, r.pid, r.tid)? != Some(r.uid)
            {
                return Ok(Restore::Done);
            }
            let Some(live) = allowed(p, r.pid, r.tid, false)? else {
                return Ok(Restore::Pending);
            };
            let Some(cur) = affinity_get(r.tid)? else {
                return Ok(Restore::Pending);
            };
            Ok(restore_action(r.before, r.applied, cur, live))
        };
        match check()? {
            Restore::Pending => return Ok(()),
            Restore::Write => {
                if check()? != Restore::Write
                    || !affinity_set(r.tid, r.before)?
                    || affinity_get(r.tid)? != Some(r.before)
                {
                    return Ok(());
                }
            }
            Restore::Done => {}
        }
        self.owned.remove(idx);
        self.dirty = true;
        Ok(())
    }

    fn retry_pending(&mut self, p: &Paths) -> io::Result<()> {
        for i in (0..self.owned.len()).rev() {
            if self.owned[i].pending {
                self.restore_one(p, i)?;
            }
        }
        self.flush_if_dirty(p)
    }

    fn gate(cfg: &Config, input: &Input, game: bool) -> Result<(), &'static str> {
        let key = if game {
            "THREAD_ALLOC_GAME"
        } else {
            "THREAD_ALLOC"
        };
        if cfg.fields.get(key) != Some("1") {
            return Err("off");
        }
        if cfg.smart || cfg.fields.get("STRATEGY") == Some("smart") {
            return Err("smart");
        }
        // The coordinator releases these hints before a verified FAS trial.
        if input.screen != Some(true)
            || !input.confirmed
            || !matches!(input.source.as_str(), "window" | "acc" | "top")
        {
            return Err("foreground");
        }
        if input.boot || input.camera || input.frame.camera || input.frame.screen_off {
            return Err("protected");
        }
        let Some(pkg) = input
            .package
            .as_deref()
            .filter(|s| crate::config::valid_package(s))
        else {
            return Err("no_app");
        };
        if game != cfg.is_game(pkg) {
            return Err("scene_change");
        }
        if cfg.mode(pkg) == Mode::Full {
            return Err("full_app");
        }
        Ok(())
    }

    pub(crate) fn step(
        &mut self,
        p: &Paths,
        cfg: &Config,
        input: &Input,
        game: bool,
        policies: &[sf_device::Policy],
    ) -> io::Result<()> {
        if p.root != Path::new("/") {
            return Ok(());
        }
        self.scene = if game { "game" } else { "daily" };
        self.enabled = false;
        self.maint = 0;
        self.io = 0;
        self.render = 0;
        self.work = 0;
        self.load(p)?;
        self.retry_pending(p)?;
        if self.has_pending() {
            return self.yield_tasks(p);
        }
        if let Err(reason) = Self::gate(cfg, input, game) {
            self.why = reason;
            self.state = if reason == "off" { "off" } else { "wait" };
            if !self.owned.is_empty() || !self.candidates.is_empty() {
                self.yield_tasks(p)?;
            }
            return Ok(());
        }
        self.enabled = true;
        let package = input
            .package
            .as_deref()
            .ok_or_else(|| err("missing package"))?;
        let Some(found) = self.process(p, package)? else {
            self.why = "identity";
            self.state = "unavailable";
            if !self.owned.is_empty() {
                self.yield_tasks(p)?;
            }
            self.candidates.clear();
            return Ok(());
        };
        if self.session.as_ref().is_some_and(|s| {
            s.pid != found.pid
                || s.start != found.start
                || s.uid != found.uid
                || s.package != found.package
        }) {
            self.yield_tasks(p)?;
            self.candidates.clear();
        }
        self.session = Some(found.clone());
        let Some(plan) = topology(policies) else {
            self.why = "topology";
            self.state = "topology";
            if !self.owned.is_empty() {
                self.yield_tasks(p)?;
            }
            self.candidates.clear();
            return Ok(());
        };
        let now = if input.now > 0 {
            input.now
        } else {
            crate::mono_ms()
        };
        let scan_sec = config_num(cfg, "THREAD_SCAN_SEC", 8, 2, 30) as i64;
        if now >= self.next_scan && self.candidates.len() < MAX_TASKS {
            self.next_scan = now + scan_sec * 1000;
            let dir = fs::read_dir(p.root.join(format!("proc/{}/task", found.pid)));
            if let Ok(dir) = dir {
                for ent in dir.take(128).flatten() {
                    let Some(s) = ent.file_name().to_str().map(str::to_owned) else {
                        continue;
                    };
                    let Ok(tid) = s.parse::<i32>() else { continue };
                    if tid <= 1
                        || tid == found.pid
                        || self.owned_index(tid).is_some()
                        || self.candidates.iter().any(|c| c.tid == tid)
                    {
                        continue;
                    }
                    let Some((st, r, live, before)) = Self::task(p, &found, tid, game)? else {
                        continue;
                    };
                    // Never take over an application-defined restriction.
                    if before != live || count(before) < 2 {
                        continue;
                    }
                    self.candidates.push(Candidate {
                        tid,
                        role: r,
                        stat: st,
                        before,
                        runtime: runtime(p, found.pid, tid),
                        last_ticks: st.ticks,
                        last_now: now,
                        steady: 0,
                        target: 0,
                    });
                    if self.candidates.len() >= MAX_TASKS {
                        break;
                    }
                }
            }
        }
        if self.not_before == 0 {
            self.not_before = now + i64::from(config_num(cfg, "THREAD_DELAY_SEC", 0, 0, 10)) * 1000;
        }
        let hz = unsafe {
            let v = libc::sysconf(libc::_SC_CLK_TCK);
            if v > 0 {
                v as u64
            } else {
                100
            }
        };
        let mut i = self.candidates.len();
        let mut busy = false;
        while i > 0 {
            i -= 1;
            let tid = self.candidates[i].tid;
            let old = self.candidates[i].clone();
            let matches = |(st, role, live, _): &(Stat, Role, u32, u32)| {
                st.start == old.stat.start
                    && st.name() == old.stat.name()
                    && *role == old.role
                    && *live == old.before
            };
            let owned = self.owned_index(tid);
            let expected = owned.map_or(old.before, |n| self.owned[n].applied);
            let Some((st, _, _, _)) = Self::task(p, &found, tid, game)?
                .filter(matches)
                .filter(|x| x.3 == expected)
            else {
                self.candidates.remove(i);
                if let Some(n) = owned {
                    self.restore_one(p, n)?;
                }
                continue;
            };
            let dt = now.saturating_sub(old.last_now);
            if dt < 250 {
                continue;
            }
            let rt = runtime(p, found.pid, tid);
            let threshold = match old.role {
                Role::Maint => 4,
                Role::Io => 7,
                Role::Work => 3,
                Role::Render => 2,
            };
            let light = dt <= 1500
                && if rt.valid && old.runtime.valid {
                    let ns = dt as u64 * 1_000_000;
                    rt.run >= old.runtime.run
                        && rt.wait >= old.runtime.wait
                        && rt.run - old.runtime.run <= ns * threshold / 100
                        && rt.wait - old.runtime.wait <= ns / 10
                } else {
                    st.ticks >= old.last_ticks
                        && st.ticks - old.last_ticks <= (dt as u64) * hz * threshold / 100_000
                };
            let c = &mut self.candidates[i];
            c.stat = st;
            c.runtime = rt;
            c.last_ticks = st.ticks;
            c.last_now = now;
            let mode_key = match old.role {
                Role::Maint => "THREAD_MAINT",
                Role::Io => "THREAD_IO",
                Role::Render => "THREAD_RENDER",
                Role::Work => "THREAD_WORK",
            };
            let target = old.before & zone(old.role, config_num(cfg, mode_key, 0, 0, 2), plan);
            let eligible = light && count(target) >= 2 && target != old.before;
            if let Some(n) = owned {
                if self.owned[n].pending || !eligible || expected != target {
                    self.candidates.remove(i);
                    self.restore_one(p, n)?;
                }
                continue;
            }
            if !eligible {
                c.steady = 0;
                busy = true;
                continue;
            }
            if target != old.target {
                c.target = target;
                c.steady = 0;
            }
            c.steady = c.steady.saturating_add(1).min(2);
            if c.steady < 2 || now < self.not_before || self.owned.len() >= MAX_TASKS {
                busy = true;
                continue;
            }
            self.owned.push(Owned {
                pid: found.pid,
                tid,
                uid: found.uid,
                process_start: found.start,
                task_start: st.start,
                before: old.before,
                applied: target,
                role: old.role,
                pending: true,
            });
            self.dirty = true;
            if let Err(e) = self.save(p) {
                self.owned.pop();
                self.dirty = true;
                return Err(e);
            }
            let sampled = self.candidates.remove(i);
            let verified = |mask| -> io::Result<bool> {
                Ok(self.process(p, package)?.is_some_and(|x| {
                    x.pid == found.pid && x.start == found.start && x.uid == found.uid
                }) && Self::task(p, &found, tid, game)?
                    .filter(matches)
                    .is_some_and(|x| x.3 == mask))
            };
            let n = self.owned.len() - 1;
            let written = verified(old.before).and_then(|ok| {
                if !ok
                    || lifecycle::blocked(p)
                    || lifecycle::paused(p)
                    || lifecycle::stopping()
                    || Config::identity(p)[0] != cfg.stamp
                {
                    return Ok(false);
                }
                affinity_set(tid, target)
            });
            // A failed precheck/write never grants ownership of an identical external mask.
            if !matches!(written, Ok(true)) {
                self.owned.pop();
                self.dirty = true;
                self.save(p)?;
                written?;
                continue;
            }
            if verified(target)? {
                self.owned[n].pending = false;
                self.candidates.insert(i, sampled);
            } else {
                self.restore_one(p, n)?;
            }
        }
        self.flush_if_dirty(p)?;
        self.maint = self
            .owned
            .iter()
            .filter(|r| !r.pending && r.role == Role::Maint)
            .count();
        self.io = self
            .owned
            .iter()
            .filter(|r| !r.pending && r.role == Role::Io)
            .count();
        self.render = self
            .owned
            .iter()
            .filter(|r| !r.pending && r.role == Role::Render)
            .count();
        self.work = self
            .owned
            .iter()
            .filter(|r| !r.pending && r.role == Role::Work)
            .count();
        self.why = if self.maint + self.io + self.render + self.work > 0 {
            "-"
        } else if busy {
            "load"
        } else {
            "idle"
        };
        self.state = if self.owned.iter().any(|r| r.pending) {
            "pending"
        } else if self.maint + self.io + self.render + self.work > 0 {
            "active"
        } else {
            "sample"
        };
        Ok(())
    }

    pub(crate) fn has_pending(&self) -> bool {
        self.owned.iter().any(|row| row.pending)
    }

    // 从前台转入后台后，系统的 cpuset 可能暂时排除超大核。
    // 保留原掩码，待系统放宽后重试。绝不扩展 cpuset 或清空未还原的记录。
    pub(crate) fn yield_tasks(&mut self, p: &Paths) -> io::Result<()> {
        self.load(p)?;
        self.session = None;
        self.next_scan = 0;
        self.not_before = 0;
        self.candidates.clear();
        self.enabled = false;
        self.maint = 0;
        self.io = 0;
        self.render = 0;
        self.work = 0;
        for r in &mut self.owned {
            r.pending = true;
        }
        self.retry_pending(p)?;
        let failed = !self.owned.is_empty();
        self.state = if failed { "pending" } else { "off" };
        self.why = if failed { "restore" } else { "off" };
        Ok(())
    }

    pub(crate) fn release(&mut self, p: &Paths) -> io::Result<()> {
        self.yield_tasks(p)?;
        if self.has_pending() {
            return Err(err("affinity restore pending"));
        }
        Ok(())
    }

    pub(crate) fn status(&self, out: &mut String) {
        let active = self.maint + self.io + self.render + self.work;
        let pending = self.owned.iter().filter(|r| r.pending).count();
        let _=writeln!(out,"ta_tune_api=1\nta_scene={}\nta_state={}\nta_why={}\nta_enabled={}\nta_candidates={}\nta_pending={}\nta_active={}\nta_maint={}\nta_io={}\nta_render={}\nta_work={}",self.scene,self.state,self.why,u8::from(self.enabled),self.candidates.len(),pending,active,self.maint,self.io,self.render,self.work);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn restore_requires_full_mask_and_ownership() {
        use Restore::*;
        assert_eq!(restore_action(15, 3, 3, 15), Write);
        assert_eq!(restore_action(15, 3, 3, 7), Pending);
        assert_eq!(restore_action(15, 3, 1, 5), Pending);
        assert_eq!(restore_action(15, 3, 5, 5), Pending);
        assert_eq!(restore_action(15, 3, 4, 7), Done);
        assert_eq!(restore_action(15, 3, 15, 15), Done);
    }
    #[test]
    fn truncated_utf8_never_authorizes_a_task() {
        let mut raw = b"900 (worker)\xe4\xb8) S".to_vec();
        for field in 4..=44 {
            raw.extend_from_slice(if field == 22 { b" 123" } else { b" 0" });
        }
        let st = proc_stat(&raw,900).unwrap();
        assert_eq!(st.start,123);
        assert_eq!(role(st.name(),false,st.nice,st.policy),None);
        assert!(proc_stat(&raw,901).is_none());
        assert!(task_gone(&io::Error::from_raw_os_error(libc::ESRCH)));
        assert!(!task_gone(&io::Error::from_raw_os_error(libc::EACCES)));
    }
    #[test]
    fn group_change_delays_restoration_until_mask_returns() {
        assert_eq!(restore_action(255,63,63,63), Restore::Pending);
        assert_eq!(restore_action(255,63,63,255), Restore::Write);
        assert_eq!(restore_action(255,63,3,255), Restore::Done);
        assert_eq!(restore_action(255,63,255,255), Restore::Done);
    }
    #[test]
    fn masks_are_strict() {
        assert_eq!(cpulist(b"0-1,3"), Some(0b1011));
        assert_eq!(cpulist(b"1,1"), None);
        assert_eq!(cpulist(b"0-16"), None);
        assert_eq!(count(0b11), 2);
    }
    #[test]
    fn role_whitelist_excludes_renderer() {
        assert_eq!(role("Job.Worker 2", true, 0, 0), Some(Role::Work));
        assert_eq!(role("RenderThread", true, 0, 0), None);
        assert_eq!(role("Jit thread pool", false, 0, 0), Some(Role::Maint));
        assert_eq!(role("Jit thread pool", false, -1, 0), None);
    }
}
