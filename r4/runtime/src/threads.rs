// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0
//! Conservative, single-owner affinity hints for already verified foreground apps.
//! This module never moves a task between cgroups, changes priority, or writes a
//! frequency control.  A journal row is written before every kernel write.
use crate::{
    config::{Config, Mode},
    daemon::Input,
    lifecycle, Paths,
};
mod journal;
mod load;
mod roles;
mod rules;
pub(crate) use rules::inspect;
mod topology;
use journal::{restore_action, Restore};
use roles::role;
use std::{fmt::Write as FmtWrite, fs, io, path::Path};
use topology::{cpulist, online_mask, topology, Mask, Plan};

const MAX_TASKS: usize = 16;
const MAX_CUSTOM: usize = 256;
const WRITES_PER_STEP: usize = 12;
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
#[derive(Clone, Debug, PartialEq, Eq)]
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
    before: Mask,
    runtime: Runtime,
    last_now: i64,
    steady: u8,
    target: Mask,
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
    loaded: bool,
    dirty: bool,
    owned: Vec<Owned>,
    candidates: Vec<Candidate>,
    session: Option<Session>,
    next_scan: i64,
    scan: Option<fs::ReadDir>,
    plan: Option<Plan>,
    generation: Option<[u64; 9]>,
    // 已被外部重设的线程不在本会话中反复争抢。
    yielded: Vec<(i32, u64)>,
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
    let rest = std::str::from_utf8(&raw[close + 1..])
        .ok()?
        .split_whitespace()
        .collect::<Vec<_>>();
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
// 游戏交权时传感器可能不采集日常压力，只读同一内核指标。
fn game_pressure_ok(p: &Paths) -> bool {
    let Ok(raw) = text(&p.root.join("proc/pressure/cpu"), 1024) else {
        return false;
    };
    let Some(line) = std::str::from_utf8(&raw)
        .ok()
        .and_then(|v| v.lines().next())
        .and_then(|l| l.strip_prefix("some "))
    else {
        return false;
    };
    let mut fields = line
        .split_ascii_whitespace()
        .filter_map(|v| v.strip_prefix("avg10="));
    fields
        .next()
        .and_then(|s| s.parse::<f32>().ok())
        .is_some_and(|v| (0.0..15.0).contains(&v))
        && fields.next().is_none()
}
impl Threads {
    fn pause(&mut self, p: &Paths, reason: &'static str) -> io::Result<()> {
        self.yield_tasks(p)?;
        if !self.has_pending() {
            self.why = reason;
            self.state = match reason {
                "off" => "off",
                "topology" => "topology",
                "identity" => "unavailable",
                _ => "wait",
            };
        }
        Ok(())
    }
    fn process(&self, p: &Paths, package: &str) -> io::Result<Option<Session>> {
        let mut found: Option<Session> = None;
        // cpuset 切换期间，部分 ROM 的主进程只在 cpuctl 的 top-app 中。
        // 仍需前台包名、主进程 UID、出生时间及 cpuset 全部吻合。
        let mut ids = std::collections::BTreeSet::new();
        for file in [
            "dev/cpuset/top-app/cgroup.procs",
            "dev/cpuctl/top-app/cgroup.procs",
            "sys/fs/cgroup/top-app/cgroup.procs",
        ] {
            let bytes = match text(&p.root.join(file), 4096) {
                Ok(v) => v,
                Err(e) if e.kind() == io::ErrorKind::NotFound => continue,
                Err(e) => return Err(e),
            };
            let Ok(names) = std::str::from_utf8(&bytes) else {
                return Ok(None);
            };
            for s in names.split_ascii_whitespace() {
                let Ok(pid) = s.parse::<i32>() else {
                    return Ok(None);
                };
                if pid > 1 {
                    ids.insert(pid);
                }
                if ids.len() > 128 {
                    return Ok(None);
                }
            }
        }
        for pid in ids {
            let Some(cmd) = read_cmdline(p, pid)? else {
                continue;
            };
            if cmd != package {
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
        &self,
        p: &Paths,
        app: &Session,
        tid: i32,
        game: bool,
    ) -> io::Result<Option<(Stat, Role, Mask, Mask)>> {
        let Some(st) = read_stat(p, app.pid, tid)? else {
            return Ok(None);
        };
        let Some(role) = self.rules.classify(&app.package, &st, tid == app.pid, game) else {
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
        if !cfg.enabled(key) {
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
        if input.boot
            || input.camera
            || input.frame.camera
            || input.frame.screen_off
            || (game && input.source != "window")
        {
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
        generation: [u64; 9],
        permit: impl Fn() -> bool,
    ) -> io::Result<()> {
        if p.root != Path::new("/") && !cfg!(test) {
            return Ok(());
        }
        if self.generation != Some(generation) || self.scene != if game { "game" } else { "daily" }
        {
            self.yield_tasks(p)?;
            self.generation = Some(generation);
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
            return self.pause(p, reason);
        }
        if input.sample.psi_pct >= 15 || (game && input.sample.psi_pct < 0 && !game_pressure_ok(p))
        {
            return self.pause(p, "pressure");
        }
        let package = input.package.as_deref().ok_or_else(|| err("no app"))?;
        let Some(found) = self.process(p, package).ok().flatten() else {
            return self.pause(p, "identity");
        };
        if self.invalid_rules {
            return self.pause(p, "rules");
        }
        let revision = self.rule_version;
        let permit = || permit() && (revision.is_none() || rules::version(p) == revision);
        let custom = self.rules.has(package);
        let current_online = online_mask(p);
        let refresh = self.session.as_ref() != Some(&found)
            || self.plan.map(|v| v.online) != current_online
            || input.now >= self.next_scan;
        let plan = if refresh {
            topology(p).or_else(|| current_online.filter(|_| custom).map(Plan::physical))
        } else {
            self.plan
        };
        let Some(plan) = plan else {
            return self.pause(p, "topology");
        };
        if self.session.as_ref() != Some(&found) || self.plan != Some(plan) {
            self.yield_tasks(p)?;
            if self.has_pending() {
                return Ok(());
            }
            self.session = Some(found.clone());
            self.plan = Some(plan);
        }
        self.enabled = true;
        let now = if input.now > 0 {
            input.now
        } else {
            crate::mono_ms()
        };
        let scan_sec = config_num(cfg, "THREAD_SCAN_SEC", 8, 2, 30) as i64;
        if now >= self.next_scan {
            self.next_scan = now.saturating_add(scan_sec * 1000);
            let mut manual = self
                .candidates
                .iter()
                .filter(|c| c.role == Role::Custom)
                .count();
            let mut automatic = self.candidates.len() - manual;
            if automatic < MAX_TASKS || (custom && manual < MAX_CUSTOM) {
                if self.scan.is_none() {
                    self.scan = fs::read_dir(p.root.join(format!("proc/{}/task", found.pid))).ok();
                }
                // 保留目录迭代器本身；不收集也不排序整个目录，不在小目录上循环。
                for _ in 0..128 {
                    let Some(entry) = self.scan.as_mut().and_then(Iterator::next) else {
                        self.scan = None;
                        break;
                    };
                    let Ok(entry) = entry else { continue };
                    let Some(tid) = entry
                        .file_name()
                        .to_str()
                        .and_then(|s| s.parse::<i32>().ok())
                    else {
                        continue;
                    };
                    if tid <= 1
                        || (tid == found.pid && !custom)
                        || self.owned_index(tid).is_some()
                        || self.candidates.iter().any(|c| c.tid == tid)
                    {
                        continue;
                    }
                    let Some((st, r, live, before)) =
                        self.task(p, &found, tid, game).ok().flatten()
                    else {
                        continue;
                    };
                    if self.yielded.contains(&(tid, st.start)) {
                        continue;
                    }
                    if (r == Role::Custom && manual >= MAX_CUSTOM)
                        || (r != Role::Custom && automatic >= MAX_TASKS)
                    {
                        continue;
                    }
                    let target = if r == Role::Custom {
                        self.rules.target(package, st.name(), plan, before, live)
                    } else {
                        plan.target(r, config_num(cfg, r.key(), 0, 0, 2), before, live)
                    };
                    let Some(target) = target else {
                        continue;
                    };
                    if game
                        && r == Role::Work
                        && config_num(cfg, Role::Render.key(), 0, 0, 2) != 2
                        && self
                            .candidates
                            .iter()
                            .filter(|c| c.role == Role::Work)
                            .count()
                            >= MAX_TASKS - 2
                    {
                        continue;
                    }
                    if r == Role::Custom {
                        manual += 1;
                    } else {
                        automatic += 1;
                    }
                    self.candidates.push(Candidate {
                        tid,
                        role: r,
                        stat: st,
                        before,
                        runtime: if r == Role::Custom {
                            Runtime::default()
                        } else {
                            runtime(p, found.pid, tid)
                        },
                        last_now: now,
                        steady: 0,
                        target,
                    });
                    if automatic == MAX_TASKS && (!custom || manual == MAX_CUSTOM) {
                        break;
                    }
                }
            }
        }
        if self.not_before == 0 {
            self.not_before = now + i64::from(config_num(cfg, "THREAD_DELAY_SEC", 0, 0, 10)) * 1000;
        }
        // SAFETY: sysconf 只查询内核的时钟节拍常量。
        let hz = unsafe {
            let v = libc::sysconf(libc::_SC_CLK_TCK);
            if v > 0 {
                v as u64
            } else {
                0
            }
        };
        let mut i = self.candidates.len();
        let mut busy = false;
        let mut issued = 0;
        // 每轮限制新申请数量；旧请求的验证和交还不受此限。
        while i > 0 {
            i -= 1;
            let tid = self.candidates[i].tid;
            let old = self.candidates[i].clone();
            let matches = |(st, role, live, _): &(Stat, Role, Mask, Mask)| {
                st.start == old.stat.start
                    && st.name() == old.stat.name()
                    && *role == old.role
                    && *live == old.before
            };
            let owned = self.owned_index(tid);
            let expected = owned.map_or(old.before, |n| self.owned[n].applied);
            let current = self
                .task(p, &found, tid, game)
                .ok()
                .flatten()
                .filter(matches);
            if owned.is_some() && current.is_some_and(|x| x.3 != expected) {
                if self.yielded.len() >= MAX_TASKS + MAX_CUSTOM {
                    return self.pause(p, "external");
                }
                self.yielded.push((tid, old.stat.start));
            }
            let Some((st, _, live, _)) = current.filter(|x| x.3 == expected) else {
                self.candidates.remove(i);
                if let Some(n) = owned {
                    self.restore_one(p, n)?;
                }
                continue;
            };
            let dt = now.saturating_sub(old.last_now);
            if (0..250).contains(&dt) {
                continue;
            }
            let target = old.target;
            let c = &mut self.candidates[i];
            // 用户规则按已核实的具体身份执行，不用自动负载阈值反复解绑。
            // 会话、拓扑、配置或规则代数变化已在前面统一撤回，目标不可原地放宽。
            let eligible = if old.role == Role::Custom {
                c.stat = st;
                c.last_now = now;
                (250..=1500).contains(&dt)
                    && self
                        .rules
                        .target(package, st.name(), plan, old.before, live)
                        == Some(target)
            } else {
                let rt = runtime(p, found.pid, tid);
                let mode = config_num(cfg, old.role.key(), 0, 0, 2);
                plan.target(old.role, mode, old.before, live) == Some(target)
                    && c.sample(st, rt, now, hz, owned.is_some())
            };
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
            c.steady = c.steady.saturating_add(1).min(2);
            if c.steady < 2
                || now < self.not_before
                || (old.role == Role::Custom && issued >= WRITES_PER_STEP)
            {
                busy = true;
                continue;
            }
            if self.has_pending() || !permit() {
                return self.pause(p, "handoff");
            }
            if old.role == Role::Custom {
                issued += 1;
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
                Ok(permit()
                    && self.process(p, package)?.as_ref() == Some(&found)
                    && online_mask(p) == Some(plan.online)
                    && self
                        .task(p, &found, tid, game)?
                        .filter(matches)
                        .is_some_and(|x| x.3 == mask))
            };
            let n = self.owned.len() - 1;
            let written = verified(old.before).and_then(|ok| {
                if !ok
                    || lifecycle::blocked(p)
                    || lifecycle::paused(p)
                    || lifecycle::stopping()
                    || !permit()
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
                self.dirty = true;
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
        self.why = if self.has_pending() {
            "restore"
        } else if self.owned.iter().any(|r| !r.pending) {
            "-"
        } else if busy {
            "load"
        } else {
            "idle"
        };
        self.state = if self.owned.iter().any(|r| r.pending) {
            "pending"
        } else if self.owned.iter().any(|r| !r.pending) {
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
        self.scan = None;
        self.plan = None;
        self.yielded.clear();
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
        let custom = self
            .owned
            .iter()
            .filter(|r| !r.pending && r.role == Role::Custom)
            .count();
        let active = self.maint + self.io + self.render + self.work + custom;
        let _ = writeln!(
            out,
            "ta_rules_api=1\nta_custom={custom}\nta_rules_count={}",
            self.rules.count
        );
        let pending = self.owned.iter().filter(|r| r.pending).count();
        let _=writeln!(out,"ta_tune_api=1\nta_scene={}\nta_state={}\nta_why={}\nta_enabled={}\nta_candidates={}\nta_pending={}\nta_active={}\nta_maint={}\nta_io={}\nta_render={}\nta_work={}",self.scene,self.state,self.why,u8::from(self.enabled),self.candidates.len(),pending,active,self.maint,self.io,self.render,self.work);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn handoff_pending_tracks_only_unrestored_threads() {
        let mut threads = Threads::default();
        assert!(!threads.has_pending());
        threads.owned.push(Owned {
            pid: 500, tid: 501, uid: 10000, process_start: 1, task_start: 2,
            before: 255, applied: 63, role: Role::Maint, pending: false,
        });
        assert!(!threads.has_pending());
        threads.owned[0].pending = true;
        assert!(threads.has_pending());
        threads.owned.clear();
        assert!(!threads.has_pending());
    }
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
        let st = proc_stat(&raw, 900).unwrap();
        assert_eq!(st.start, 123);
        assert_eq!(role(st.name(), false, st.nice, st.policy), None);
        assert!(proc_stat(&raw, 901).is_none());
        assert!(task_gone(&io::Error::from_raw_os_error(libc::ESRCH)));
        assert!(!task_gone(&io::Error::from_raw_os_error(libc::EACCES)));
    }
    #[test]
    fn group_change_delays_restoration_until_mask_returns() {
        assert_eq!(restore_action(255, 63, 63, 63), Restore::Pending);
        assert_eq!(restore_action(255, 63, 63, 255), Restore::Write);
        assert_eq!(restore_action(255, 63, 3, 255), Restore::Done);
        assert_eq!(restore_action(255, 63, 255, 255), Restore::Done);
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
    #[test]
    fn role_whitelist_excludes_renderer() {
        assert_eq!(role("Job.Worker 2", true, 0, 0), Some(Role::Work));
        assert_eq!(role("RenderThread", true, 0, 0), None);
        assert_eq!(role("Jit thread pool", false, 0, 0), Some(Role::Maint));
        assert_eq!(role("Jit thread pool", false, -1, 0), None);
    }
}
