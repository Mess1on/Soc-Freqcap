// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0
//! Read-only CPU Energy Model (EM) view, at most one curve per cpufreq policy.
//!
//! Independent implementation of the behaviour that was reviewed in the
//! reference `energy_plan.c` design (which is GPL-3.0-or-later). No code was
//! copied from it; this file stays under this repository's license and uses
//! no new dependency.
//!
//! Nothing here writes a node, mounts anything, changes permissions, runs a
//! shell command or reads an environment variable. The model is read from an
//! already mounted debugfs only:
//!
//! * discovery walks `proc/self/mounts` **inside the root the caller passes**,
//!   keeps only `debugfs` lines whose mount point is an absolute path without
//!   an octal escape, opens the mount point and `<mount>/energy_model` with
//!   `O_DIRECTORY | O_NOFOLLOW`, and on the live `/` root of an Android device
//!   additionally requires `fstatfs` to report `DEBUGFS_MAGIC`. A fixed path
//!   such as `/sys/kernel/debug` is never assumed, and no mount is created.
//!   Every path component of a mount point, a policy directory, an EM domain
//!   or a `cpuN` directory is checked on its own, and a `ps:` state directory
//!   is opened link-free below the already validated domain, so a symlink
//!   anywhere in the chain rejects the policy.
//! * a policy is used only when the kernel reports the same domain members,
//!   the same complete OPP set, one supported ABI for the whole domain and a
//!   self-consistent native cost for every point. Anything else leaves that
//!   policy with the old behaviour; the other domains are unaffected.
//! * the live device is never touched by a test or a non-Android build: a `/`
//!   root is refused unless this is an Android build outside `cfg(test)`.
//!
//! Accepted layouts, decided from the presence of `flags`/`units` and of the
//! per-point `performance`/`inefficient` nodes (never guessed):
//!
//! * modern (`flags` = `0x1`/`0x3`, `performance` + `inefficient`):
//!   `cost == power * 10 / performance`, `power` in µW.
//! * 6.1 (`flags` = `0x1`/`0x3`, `inefficient`, no `performance`):
//!   capacity scaled from the shared `cpu_capacity` and the *complete* EM
//!   maximum, `cost == em_max * power / freq`, `inefficient` must agree with
//!   the reverse cost scan.
//! * legacy (`units` = `milliWatts`, no `flags`, no `performance`, no
//!   `inefficient`): power converted to µW, `cost == em_max * power / freq`,
//!   dominance derived from the reverse cost scan.
//!
//! `flags` and `units` are never mixed, `bogoWatts` or any other unit, a
//! multi-line or NUL-carrying node, a symlink, a non-regular node, an
//! out-of-range or duplicated state and a mixed ABI all reject the domain.
//!
//! The table is cached per policy and updated in place: an unchanged policy
//! costs one small fingerprint per frame and never copies a curve, so the
//! daemon may call `refresh` on every tick. A ready curve is re-read once a
//! minute, a missing or rejected one is retried every five minutes, and a
//! changed topology, member set, OPP list, boost list or hardware range, or a
//! clock that moved backwards, discards the old verification at once. An
//! absent table is always reported as `None`, so the caller keeps its existing
//! strategy and never borrows another device's numbers.

use sf_device::Policy;
use std::fs::{File, OpenOptions};
use std::io::Read;
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};

/// Bit index limit of [`EnergyMap::ready_mask`].
const MAX_ID: u32 = 16;
/// Regular OPPs per domain, mirroring the reviewed limit.
const EM_MAX_POINTS: usize = 64;
/// EM states per domain, including states above the regular set.
const EM_MAX_STATES: usize = 128;
/// Reference tiers: eco, balanced, performance, fast.
const TIERS: usize = 4;
const WEIGHT: [i64; TIERS] = [55, 100, 150, 250];
/// A ready curve is re-verified this often; a rejected one is retried later.
const KEEP_MS: i64 = 60_000;
const RETRY_MS: i64 = 300_000;
/// `DEBUGFS_MAGIC` from the kernel's `linux/magic.h`.
const DEBUGFS_MAGIC: u64 = 0x6462_6720;
const MOUNTS_LIMIT: usize = 256 * 1024;
const MAX_MOUNTS: usize = 512;
const MAX_ROOTS: usize = 4;
/// The real device is probed only by a production Android build.
const PROBE_LIVE: bool = cfg!(target_os = "android") && !cfg!(test);

/// Why a domain has no usable curve. Only `Ready` yields a decision.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Status {
    /// No table, no policy node, too few OPPs, or not probed yet.
    #[default]
    Missing,
    /// OPP set disagrees with the policy's own frequency table.
    BadTable,
    /// Members, ABI family or unit marker is unsupported or inconsistent.
    BadDomain,
    /// At least one point is missing, malformed, out of range or contradicted.
    BadPoint,
    Ready,
}

/// Native table layout, decided from the nodes that actually exist.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Abi {
    #[default]
    Unknown,
    /// µW power, performance score, kernel cost and inefficient flag.
    Modern,
    /// µW power, capacity derived from `cpu_capacity`, frequency based cost.
    V61,
    /// milliWatt power, frequency based cost, dominance derived.
    Legacy,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Point {
    khz: i64,
    perf: i64,
    uw: i64,
    cost: u64,
    skip: bool,
}

/// Verified points of one domain. Never cloned on the hot path.
#[derive(Debug)]
struct Curve {
    points: Vec<Point>,
    reference: [i64; TIERS],
    usable: usize,
    status: Status,
    abi: Abi,
}

impl Default for Curve {
    fn default() -> Self {
        Self {
            points: Vec::new(),
            reference: [0; TIERS],
            usable: 0,
            status: Status::Missing,
            abi: Abi::Unknown,
        }
    }
}

struct Slot {
    id: u32,
    /// Fingerprint of the policy shape the curve was verified against.
    shape: u64,
    at_ms: Option<i64>,
    curve: Curve,
    knee: Option<i64>,
}

/// Per-policy cache of verified curves. Contains no load, package or history.
#[derive(Default)]
pub(super) struct EnergyMap {
    em_root: Option<PathBuf>,
    probed_ms: Option<i64>,
    slots: Vec<Slot>,
}

/// Fingerprint of everything a cached curve was derived from. A changed
/// topology, member set, OPP list, boost list or hardware range invalidates
/// the old verification instead of reusing it.
pub(crate) fn shape(p: &Policy) -> u64 {
    let mut h = 0xcbf2_9ce4_8422_2325u64;
    let mut mix = |v: u64| {
        h ^= v;
        h = h.wrapping_mul(0x0000_0100_0000_01b3);
    };
    mix(u64::from(p.id));
    mix(u64::from(p.members));
    mix(p.tier as u64);
    mix(p.hw_min as u64);
    mix(p.hw_max as u64);
    mix(p.opps.len() as u64);
    mix(p.frequencies.len() as u64);
    for &f in &p.frequencies {
        mix(f as u64);
    }
    mix(p.boost.len() as u64);
    for &b in &p.boost {
        mix(b as u64);
    }
    h
}

impl EnergyMap {
    /// Refresh the cached curves for `policies` from the tree rooted at `root`.
    ///
    /// `root` is the same explicit filesystem root the rest of the runtime
    /// uses (`/` on the device), so the CPU nodes are read from
    /// `<root>/sys/devices/system/cpu` and the mount table from
    /// `<root>/proc/self/mounts`. `now_ms` is a monotonic millisecond stamp.
    /// Cheap enough for every daemon frame: an unchanged policy keeps its
    /// cached curve in place with no allocation, and a domain is re-read at
    /// most once a minute when ready and once per five minutes otherwise.
    pub(super) fn refresh(&mut self, root: &Path, policies: &[Policy], now_ms: i64) {
        if !root.is_absolute() || (root == Path::new("/") && !PROBE_LIVE) {
            // A relative root, a test or a non-Android build never reads the
            // real device. Drop every cached curve instead of guessing.
            self.slots.clear();
            self.em_root = None;
            self.probed_ms = Some(now_ms);
            return;
        }
        // Forget domains that are no longer present, then keep every other
        // entry in place: the hot path never copies a curve.
        self.slots.retain(|s| policies.iter().any(|p| p.id == s.id));
        if policies.is_empty() {
            return;
        }
        let root_ttl = if self.em_root.is_some() {
            KEEP_MS
        } else {
            RETRY_MS
        };
        if due(self.probed_ms, now_ms, root_ttl) {
            self.probed_ms = Some(now_ms);
            self.em_root = discover(root).into_iter().next();
        }
        let em_root = self.em_root.as_deref();
        for p in policies {
            if p.id >= MAX_ID {
                continue;
            }
            let idx = match self.slots.iter().position(|s| s.id == p.id) {
                Some(i) => i,
                None => {
                    self.slots.push(Slot {
                        id: p.id,
                        shape: 0,
                        at_ms: None,
                        curve: Curve::default(),
                        knee: None,
                    });
                    self.slots.len() - 1
                }
            };
            let slot = &mut self.slots[idx];
            let now = shape(p);
            let ttl = if slot.curve.status == Status::Ready {
                KEEP_MS
            } else {
                RETRY_MS
            };
            // A changed policy shape or a clock that moved backwards drops the
            // old verification instead of reusing it.
            if slot.at_ms.is_none() || slot.shape != now || due(slot.at_ms, now_ms, ttl) {
                slot.shape = now;
                slot.at_ms = Some(now_ms);
                slot.curve = load(root, em_root, p);
                slot.knee = bend(&slot.curve);
            }
        }
    }

    /// Judge one step from `base_khz` down to `next_khz` in the light-load tier.
    ///
    /// `None` when `id` has no usable table (missing, unreadable, inconsistent
    /// or not part of the last refresh): the caller keeps its old strategy and
    /// never borrows another device's numbers. `Some(true)` only when
    /// `next_khz` is the *adjacent* lower OPP the verified curve prefers over
    /// `base_khz` under light load; every other case, including a frequency
    /// that is not in the table, is `Some(false)`. This is a comparison only:
    /// it never returns or requests a target.
    pub(super) fn assess(&self, id: u32, base_khz: i64, next_khz: i64) -> Option<bool> {
        let slot = self.slots.iter().find(|s| s.id == id)?;
        if slot.curve.status != Status::Ready {
            return None;
        }
        let pick = suggest(&slot.curve, base_khz, 0);
        Some(pick != base_khz && pick == next_khz)
    }

    /// Dynamic mode only. A larger performance concession needs an exact
    /// same-domain model, efficient neighbours and a larger cost reduction.
    pub(super) fn dynamic(&self,p:&Policy,base:i64,next:i64)->bool {
        let Some(s)=self.slots.iter().find(|s|s.id==p.id && s.shape==shape(p)) else{return false};
        let c=&s.curve;
        if c.status!=Status::Ready || c.usable<TIERS || base<=c.reference[0] || base<=next || next*100<base*86 {return false;}
        let Some(w)=c.points.windows(2).find(|w|w[0].khz==next && w[1].khz==base)else{return false};
        let (lo,hi)=(w[0],w[1]);
        !lo.skip && !hi.skip && hi.cost>0 && lo.cost>0 && i128::from(lo.cost)*100<=i128::from(hi.cost)*95
            && i128::from(lo.perf)*100>=i128::from(hi.perf)*86 && utility(&lo,c.points.last().unwrap(),0)>utility(&hi,c.points.last().unwrap(),0)
    }

    // Observed decrease in basis points, not joules or permission to lower a cap.
    pub(super) fn comparison(&self,id:u32,base:i64,next:i64)->Option<(i64,i64)>{
        let c=&self.slots.iter().find(|x|x.id==id)?.curve;
        if c.status!=Status::Ready {return None;}
        let pair=c.points.windows(2).find(|w|w[1].khz==base && w[0].khz==next)?;
        let (hi,lo)=(pair[1],pair[0]);
        if hi.skip || lo.skip || hi.perf<=0 || hi.cost==0 {return None;}
        let loss=|a:i128,b:i128|i64::try_from((a-b)*10000/a).ok();
        Some((loss(hi.perf.into(),lo.perf.into())?,loss(hi.cost.into(),lo.cost.into())?))
    }

    /// For passive accounting only. Not a target or a substitute for assess().
    pub(super) fn study_point(&self,id:u32)->Option<(i64,u64,i64)>{
        let s=self.slots.iter().find(|s|s.id==id && s.curve.status==Status::Ready)?;
        Some((s.knee?,s.shape,s.at_ms?))
    }
    #[cfg(test)]
    fn knee(&self,id:u32)->Option<i64>{self.study_point(id).map(|q|q.0)}

    /// Bit `id` is set for each policy whose curve passed every check.
    pub(super) fn ready_mask(&self) -> u16 {
        let mut mask = 0u16;
        for slot in &self.slots {
            if slot.curve.status == Status::Ready && slot.id < MAX_ID {
                mask |= 1 << slot.id;
            }
        }
        mask
    }
}

// Largest positive gap between normalized performance and power. Compare
// only validated regular efficient points from this domain. Flat, nearly
// linear and non-unique maxima do not justify a reference. Use i128 to
// avoid rounding a tie into a winner on legacy or large-power tables.
fn bend(c:&Curve)->Option<i64>{
    if c.status!=Status::Ready || c.usable<TIERS{return None;}
    let a=c.points.iter().find(|p|!p.skip)?;
    let b=c.points.iter().rfind(|p|!p.skip)?;
    let perf=i128::from(b.perf)-i128::from(a.perf);
    let power=i128::from(b.uw)-i128::from(a.uw);
    if perf<=0 || power<=0{return None;}
    let mut best=0i128;let mut knee=None;
    for x in c.points.iter().filter(|p| !p.skip && p.khz>a.khz && p.khz<b.khz) {
        let d=(i128::from(x.perf)-i128::from(a.perf))*power
            - (i128::from(x.uw)-i128::from(a.uw))*perf;
        if d>best {best=d;knee=Some(x.khz);} else if d==best {knee=None;}
    }
    if best*100<perf*power*5 {None}else{knee}
}

fn due(last: Option<i64>, now: i64, ttl: i64) -> bool {
    match last {
        None => true,
        // A stamp that moved backwards is never evidence of a fresh probe.
        Some(at) => now < at || now.saturating_sub(at) >= ttl,
    }
}

/// One adjacent lower OPP for `base`, exactly as reviewed: both points must be
/// usable, the lower one must keep enough performance and save enough cost,
/// and it must win the same-cluster utility. Only completed curves answer.
fn suggest(c: &Curve, base: i64, tier: usize) -> i64 {
    if c.status != Status::Ready || c.usable < TIERS || tier >= 2 || c.points.len() < 2 {
        return base;
    }
    if base <= c.reference[tier] {
        return base;
    }
    let (perf_pct, cost_pct) = if tier == 0 {
        (92i64, 97u64)
    } else {
        (95i64, 96u64)
    };
    let top = c.points[c.points.len() - 1];
    for i in 1..c.points.len() {
        let hi = c.points[i];
        if hi.khz != base {
            continue;
        }
        let lo = c.points[i - 1];
        if hi.skip
            || lo.skip
            || lo.perf.saturating_mul(100) < hi.perf.saturating_mul(perf_pct)
            || lo.cost.saturating_mul(100) > hi.cost.saturating_mul(cost_pct)
            || utility(&lo, &top, tier) <= utility(&hi, &top, tier)
        {
            return base;
        }
        return lo.khz;
    }
    base
}

/// Same-cluster utility `w * capacity / capacity_max - power / power_max`.
/// Integer only, no floats and no cross-cluster score.
fn utility(p: &Point, top: &Point, tier: usize) -> i64 {
    WEIGHT[tier]
        .saturating_mul(p.perf)
        .saturating_mul(top.uw)
        .saturating_sub(100i64.saturating_mul(p.uw).saturating_mul(top.perf))
}

/// Locate `energy_model` under an already mounted debugfs inside `root`.
/// Returns every candidate that exists; nothing here creates or mounts.
fn discover(root: &Path) -> Vec<PathBuf> {
    let mut found = Vec::new();
    let live = root == Path::new("/");
    if live && !PROBE_LIVE {
        return found;
    }
    let Some(raw) = read_bounded(&root.join("proc/self/mounts"), MOUNTS_LIMIT) else {
        return found;
    };
    let Ok(text) = String::from_utf8(raw) else {
        return found;
    };
    for line in text.lines().take(MAX_MOUNTS) {
        let mut fields = line.split(' ').filter(|s| !s.is_empty());
        let (_, Some(mnt), Some(kind)) = (fields.next(), fields.next(), fields.next()) else {
            continue;
        };
        if kind != "debugfs"
            || mnt.split('/').any(|s| matches!(s, "." | ".."))
            || !mnt.starts_with('/')
            || mnt.contains('\\')
        {
            continue;
        }
        let mount = root.join(mnt.trim_start_matches('/'));
        if !strict_dir(&mount) {
            continue;
        }
        let Some(magic) = dir_magic(&mount) else {
            continue;
        };
        if live && magic != DEBUGFS_MAGIC {
            continue;
        }
        let em = mount.join("energy_model");
        if !strict_dir(&em) {
            continue;
        }
        let Some(child) = dir_magic(&em) else {
            continue;
        };
        if live && child != DEBUGFS_MAGIC {
            continue;
        }
        if !found.iter().any(|p| p == &em) {
            found.push(em);
        }
        if found.len() >= MAX_ROOTS {
            break;
        }
    }
    found
}

/// Open a directory without following a link and report its filesystem magic.
fn dir_magic(path: &Path) -> Option<u64> {
    let f = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_CLOEXEC)
        .open(path)
        .ok()?;
    if !f.metadata().ok()?.is_dir() {
        return None;
    }
    fs_magic(&f)
}

fn fs_magic(f: &File) -> Option<u64> {
    use std::os::unix::io::AsRawFd;
    let mut st = std::mem::MaybeUninit::<libc::statfs>::zeroed();
    // SAFETY: fstatfs writes one `struct statfs` into the buffer we own; the
    // descriptor stays open for the duration of the call.
    if unsafe { libc::fstatfs(f.as_raw_fd(), st.as_mut_ptr()) } != 0 {
        return None;
    }
    // SAFETY: a zero return means the kernel filled the whole structure.
    let st = unsafe { st.assume_init() };
    u64::try_from(i128::from(st.f_type)).ok()
}

fn check_dir(path: &Path) -> bool {
    dir_magic(path).is_some()
}

/// Every component from `/` down must be a real directory: a symlink in the
/// middle of a path is rejected just like a symlinked final component, so a
/// rewritten tree can never redirect a node read. Relative paths, `.` and
/// `..` are refused outright.
pub(super) fn strict_dir(path: &Path) -> bool {
    use std::path::Component;
    if !path.is_absolute() || path == Path::new("/") {
        return false;
    }
    let mut cur = PathBuf::from("/");
    for part in path.components() {
        match part {
            Component::RootDir => continue,
            Component::Normal(name) => cur.push(name),
            _ => return false,
        }
        if !check_dir(&cur) {
            return false;
        }
    }
    true
}

/// Read a regular node without following a link, bounded by `limit` bytes.
fn read_bounded(path: &Path, limit: usize) -> Option<Vec<u8>> {
    let f = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_CLOEXEC | libc::O_NONBLOCK)
        .open(path)
        .ok()?;
    if !f.metadata().ok()?.is_file() {
        return None;
    }
    let mut buf = Vec::new();
    f.take(limit as u64).read_to_end(&mut buf).ok()?;
    Some(buf)
}

/// Never trust the first token of a partial, multi-line or oversized read.
/// The node must be one complete line: no NUL, a trailing newline and nothing
/// after it, shorter than `limit`.
fn line_in(dir: &Path, name: &str, limit: usize) -> Option<String> {
    let mut buf = read_bounded(&dir.join(name), limit)?;
    if buf.is_empty() || buf.len() >= limit || buf.contains(&0) {
        return None;
    }
    if buf.pop() != Some(b'\n') || buf.contains(&b'\n') {
        return None;
    }
    String::from_utf8(buf).ok()
}

/// 1 for a regular node, 0 only for a real `ENOENT`, -1 for anything else.
/// A broken file, a link, a directory or denied access is never evidence of
/// a different ABI.
fn presence(dir: &Path, name: &str) -> i8 {
    match std::fs::symlink_metadata(dir.join(name)) {
        Ok(m) => {
            if m.is_file() {
                1
            } else {
                -1
            }
        }
        Err(e) => {
            if e.kind() == std::io::ErrorKind::NotFound {
                0
            } else {
                -1
            }
        }
    }
}

/// Strict unsigned decimal: digits only, no sign, no space, no leading junk.
fn decimal(text: &str) -> Option<u64> {
    let b = text.as_bytes();
    if b.is_empty() || b.len() > 31 || !b[0].is_ascii_digit() {
        return None;
    }
    let mut v = 0u64;
    for &c in b {
        if !c.is_ascii_digit() {
            return None;
        }
        v = v.checked_mul(10)?.checked_add(u64::from(c - b'0'))?;
    }
    Some(v)
}

fn number(dir: &Path, name: &str, hi: u32) -> Option<u32> {
    let v = decimal(&line_in(dir, name, 32)?)?;
    if v > u64::from(hi) {
        return None;
    }
    Some(v as u32)
}

/// Kernel CPU list. The EM `cpus` node is a cpulist (`0-3,5`); the cpufreq
/// `related_cpus` node is printed space separated by most kernels, so both
/// separators are accepted there. Ranges stay allowed in both, every element
/// must be ascending, unique and below 64 bits.
fn cpu_mask(text: &str, spaces: bool) -> Option<u64> {
    let b = text.as_bytes();
    if b.is_empty() {
        return None;
    }
    let mut mask = 0u64;
    let mut i = 0usize;
    loop {
        let start = i;
        while i < b.len() && b[i].is_ascii_digit() {
            i += 1;
        }
        let lo = decimal(&text[start..i])?;
        let mut hi = lo;
        if i < b.len() && b[i] == b'-' {
            i += 1;
            let tail = i;
            while i < b.len() && b[i].is_ascii_digit() {
                i += 1;
            }
            hi = decimal(&text[tail..i])?;
        }
        if lo > hi || hi >= 64 {
            return None;
        }
        for cpu in lo..=hi {
            let bit = 1u64 << cpu;
            if mask & bit != 0 {
                return None;
            }
            mask |= bit;
        }
        if i == b.len() {
            break;
        }
        let sep = b[i];
        if sep != b',' && !(spaces && sep == b' ') {
            return None;
        }
        i += 1;
        if i == b.len() {
            return None;
        }
    }
    (mask != 0).then_some(mask)
}

/// Sorted, unique `ps:<kHz>` states. Any other malformed `ps:` entry, an
/// out-of-range or duplicated frequency and an over-long directory fail the
/// whole domain instead of being skipped.
fn enumerate(dir: &Path) -> Option<Vec<i64>> {
    let entries = std::fs::read_dir(dir).ok()?;
    let mut budget = EM_MAX_STATES + 16;
    let mut freq: Vec<i64> = Vec::new();
    for entry in entries {
        if budget == 0 {
            return None;
        }
        budget -= 1;
        let entry = entry.ok()?;
        let name = entry.file_name().into_string().ok()?;
        let Some(rest) = name.strip_prefix("ps:") else {
            continue;
        };
        let b = rest.as_bytes();
        if b.is_empty() || !(b'1'..=b'9').contains(&b[0]) {
            return None;
        }
        let f = decimal(rest)?;
        if !(10_000..=10_000_000).contains(&f) || freq.len() == EM_MAX_STATES {
            return None;
        }
        freq.push(f as i64);
    }
    freq.sort_unstable();
    for w in freq.windows(2) {
        if w[0] == w[1] {
            return None;
        }
    }
    Some(freq)
}

fn abi_at(dir: &Path, mw: bool) -> Abi {
    let perf = presence(dir, "performance");
    let skip = presence(dir, "inefficient");
    if mw {
        return if perf == 0 && skip == 0 {
            Abi::Legacy
        } else {
            Abi::Unknown
        };
    }
    if skip != 1 {
        return Abi::Unknown;
    }
    match perf {
        1 => Abi::Modern,
        0 => Abi::V61,
        _ => Abi::Unknown,
    }
}

/// The EM domain must describe exactly one policy: one unit family, the same
/// member set as the cpufreq policy and a mask that contains its own CPU.
fn matching_domain(em_dir: &Path, pol_dir: &Path, id: u32, members: u32) -> Option<(u64, bool)> {
    let flags = presence(em_dir, "flags");
    let units = presence(em_dir, "units");
    let mw = if flags == 1 && units == 0 {
        let text = line_in(em_dir, "flags", 256)?;
        if text != "0x1" && text != "0x3" {
            return None;
        }
        false
    } else if flags == 0 && units == 1 {
        let text = line_in(em_dir, "units", 256)?;
        if text != "milliWatts" {
            return None;
        }
        true
    } else {
        return None;
    };
    let mask = cpu_mask(&line_in(em_dir, "cpus", 256)?, false)?;
    if mask & (1u64 << id) == 0 {
        return None;
    }
    let policy_mask = cpu_mask(&line_in(pol_dir, "related_cpus", 1024)?, true)?;
    if policy_mask != mask || mask != u64::from(members) {
        return None;
    }
    Some((mask, mw))
}

/// The complete, unique, strictly ascending regular OPP set, cross-checked
/// against the policy node. A missing point is never filled from boost or from
/// `cpuinfo_max_freq`.
fn matching_table(pol_dir: &Path, regular: &[i64]) -> bool {
    let n = regular.len();
    if !(2..=EM_MAX_POINTS).contains(&n) {
        return false;
    }
    for i in 0..n {
        if !(10_000..=10_000_000).contains(&regular[i]) {
            return false;
        }
        if i > 0 && regular[i - 1] >= regular[i] {
            return false;
        }
    }
    let Some(text) = line_in(pol_dir, "scaling_available_frequencies", 2048) else {
        return false;
    };
    let mut seen = [false; EM_MAX_POINTS];
    let mut count = 0usize;
    for token in text.split([' ', '\t']).filter(|s| !s.is_empty()) {
        let Some(v) = decimal(token) else {
            return false;
        };
        let Some(i) = regular.iter().position(|&x| x as u64 == v) else {
            return false;
        };
        if seen[i] {
            return false;
        }
        seen[i] = true;
        count += 1;
    }
    count == n
}

/// One capacity for the whole domain: every member must expose the same,
/// readable, non-zero `cpu_capacity`. Anything else yields 0, which makes the
/// derived performance score zero and rejects the domain.
fn capacity(root: &Path, mask: u64) -> u32 {
    let base = root.join("sys/devices/system/cpu");
    let mut scale = 0u32;
    for cpu in 0..64u32 {
        if mask & (1u64 << cpu) == 0 {
            continue;
        }
        let dir = base.join(format!("cpu{cpu}"));
        if !strict_dir(&dir) {
            return 0;
        }
        let Some(v) = number(&dir, "cpu_capacity", 1024) else {
            return 0;
        };
        if v == 0 || (scale != 0 && v != scale) {
            return 0;
        }
        scale = v;
    }
    scale
}

/// Validate one point against its own directory name and the declared ABI.
fn point_at(dir: &Path, f: i64, abi: Abi, em_max: i64, scale: u32) -> Option<Point> {
    let mw = abi == Abi::Legacy;
    let khz = number(dir, "frequency", 10_000_000)?;
    if i64::from(khz) != f {
        return None;
    }
    let power = number(dir, "power", if mw { 65_535 } else { 64_000_000 })?;
    if power == 0 {
        return None;
    }
    let cost = decimal(&line_in(dir, "cost", 32)?)?;
    if cost == 0 {
        return None;
    }
    let mut skip = false;
    if !mw {
        skip = number(dir, "inefficient", 1)? == 1;
    }
    let uw = if mw {
        u64::from(power) * 1000
    } else {
        u64::from(power)
    };
    let (perf, expect) = if abi == Abi::Modern {
        let p = number(dir, "performance", 1024)?;
        if p == 0 {
            return None;
        }
        (u64::from(p), uw.saturating_mul(10) / u64::from(p))
    } else {
        let f_khz = f as u64;
        let max = em_max as u64;
        if max == 0 || f_khz == 0 {
            return None;
        }
        let p = u64::from(scale).checked_mul(f_khz)? / max;
        if p == 0 {
            return None;
        }
        (p, max.checked_mul(uw)? / f_khz)
    };
    if cost != expect {
        return None;
    }
    Some(Point {
        khz: f,
        perf: perf as i64,
        uw: uw as i64,
        cost,
        skip,
    })
}

/// Read one complete domain from the highest EM state downwards. Extra states
/// above the regular set are validated and counted for the derived basis, but
/// they are never stored as a target.
fn read_domain(
    root: &Path,
    em_dir: &Path,
    pol_dir: &Path,
    policy: &Policy,
    mask: u64,
    mw: bool,
) -> Option<Curve> {
    let (id, members, regular) = (policy.id, policy.members, policy.frequencies.as_slice());
    let n = regular.len();
    if !strict_dir(em_dir) || !strict_dir(pol_dir) {
        return None;
    }
    let states = enumerate(em_dir)?;
    if states.len() < n || states.len() > EM_MAX_STATES {
        return None;
    }
    let em_max = *states.last()?;
    let mut abi: Option<Abi> = None;
    let mut scale = 0u32;
    let mut min_cost = u64::MAX;
    let mut points: Vec<Option<Point>> = vec![None; n];
    let mut pos = n;
    let entries = states.len();
    for (idx, &f) in states.iter().enumerate().rev() {
        let dir = em_dir.join(format!("ps:{f}"));
        if !check_dir(&dir) {
            return None;
        }
        let kind = abi_at(&dir, mw);
        if idx + 1 == entries {
            if kind == Abi::V61 || kind == Abi::Legacy {
                scale = capacity(root, mask);
            }
            abi = Some(kind);
        }
        if kind == Abi::Unknown || Some(kind) != abi {
            return None;
        }
        let mut point = point_at(&dir, f, kind, em_max, scale)?;
        if kind == Abi::Legacy {
            point.skip = point.cost >= min_cost;
        }
        // 5.x has no skip node. 6.1 still has it, so require agreement
        // rather than silently replacing an OEM fork's data.
        if kind != Abi::Legacy && point.skip != (point.cost >= min_cost) {
            return None;
        }
        if point.cost < min_cost {
            min_cost = point.cost;
        }
        if pos > 0 {
            let want = regular[pos - 1];
            if want == f {
                pos -= 1;
                points[pos] = Some(point);
            } else if want > f {
                return None;
            }
        }
    }
    if pos != 0 {
        return None;
    }
    // The directory must still describe the same, completed domain.
    if enumerate(em_dir)? != states {
        return None;
    }
    let (after, mw_after) = matching_domain(em_dir, pol_dir, id, members)?;
    if after != mask || mw_after != mw {
        return None;
    }
    if scale != 0 && scale != capacity(root, mask) {
        return None;
    }
    if !matching_table(pol_dir, regular) {
        return None;
    }
    let mut curve = Curve {
        points: points.into_iter().collect::<Option<Vec<Point>>>()?,
        reference: [0; TIERS],
        usable: 0,
        status: Status::Ready,
        abi: abi?,
    };
    if !fit(&mut curve) {
        return None;
    }
    Some(curve)
}

/// Monotonic performance and power, no hidden milliWatt step, at least one
/// usable point per reference tier, and the four tier references.
fn fit(c: &mut Curve) -> bool {
    let n = c.points.len();
    if !(2..=EM_MAX_POINTS).contains(&n) {
        return false;
    }
    let top = c.points[n - 1];
    if top.skip {
        return false;
    }
    let mut usable = 0usize;
    for i in 0..n {
        let p = c.points[i];
        if i > 0 {
            let prev = c.points[i - 1];
            if p.perf <= prev.perf || p.uw < prev.uw {
                return false;
            }
            // Integer mW can hide a power step. The lower OPP must already be
            // dominated in the full table and lose to this neighbour.
            if p.uw == prev.uw && (c.abi != Abi::Legacy || !prev.skip || p.cost >= prev.cost) {
                return false;
            }
        }
        if !p.skip {
            usable += 1;
        }
    }
    if usable < TIERS {
        return false;
    }
    for tier in 0..TIERS {
        let mut best = i64::MIN;
        let mut pick = 0i64;
        for p in &c.points {
            if p.skip {
                continue;
            }
            let score = utility(p, &top, tier);
            if score > best {
                best = score;
                pick = p.khz;
            }
        }
        c.reference[tier] = pick;
    }
    c.usable = usable;
    true
}

/// Probe one policy. Any failure keeps the whole domain conservative.
fn load(root: &Path, em_root: Option<&Path>, p: &Policy) -> Curve {
    let mut curve = Curve::default();
    let Some(em_root) = em_root else {
        return curve;
    };
    let n = p.frequencies.len();
    if p.id >= MAX_ID || !(TIERS..=EM_MAX_POINTS).contains(&n) {
        return curve;
    }
    let cpu_base = root.join("sys/devices/system/cpu");
    let pol_dir = cpu_base.join("cpufreq").join(format!("policy{}", p.id));
    if !strict_dir(&pol_dir) {
        return curve;
    }
    let em_dir = em_root.join(format!("cpu{}", p.id));
    if !strict_dir(&em_dir) {
        return curve;
    }
    match matching_domain(&em_dir, &pol_dir, p.id, p.members) {
        None => curve.status = Status::BadDomain,
        Some((mask, mw)) => {
            if !matching_table(&pol_dir, &p.frequencies) {
                curve.status = Status::BadTable;
            } else {
                match read_domain(root, &em_dir, &pol_dir, p, mask, mw) {
                    Some(ready) => curve = ready,
                    None => curve.status = Status::BadPoint,
                }
            }
        }
    }
    curve
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::os::unix::fs::{symlink, DirBuilderExt};
    use std::sync::atomic::{AtomicU64, Ordering};

    const T0: i64 = 1_000;

    #[derive(Clone, Copy, PartialEq, Eq, Debug)]
    enum Kind {
        Modern,
        V61,
        LegacyMw,
    }

    /// One recorded OPP of the reference SM8750 (OnePlus 13, 2027-01-01):
    /// kHz, kernel performance score, µW, native cost, inefficient flag.
    #[derive(Clone, Copy)]
    struct Pt {
        khz: i64,
        perf: u32,
        uw: u32,
        cost: u64,
        skip: u8,
    }

    const P0: [Pt; 16] = [
        Pt {
            khz: 384_000,
            perf: 86,
            uw: 10_224,
            cost: 1188,
            skip: 0,
        },
        Pt {
            khz: 556_800,
            perf: 124,
            uw: 14_825,
            cost: 1195,
            skip: 0,
        },
        Pt {
            khz: 748_800,
            perf: 167,
            uw: 23_482,
            cost: 1406,
            skip: 1,
        },
        Pt {
            khz: 960_000,
            perf: 215,
            uw: 30_105,
            cost: 1400,
            skip: 1,
        },
        Pt {
            khz: 1_152_000,
            perf: 258,
            uw: 36_126,
            cost: 1400,
            skip: 0,
        },
        Pt {
            khz: 1_363_200,
            perf: 305,
            uw: 45_858,
            cost: 1503,
            skip: 0,
        },
        Pt {
            khz: 1_555_200,
            perf: 348,
            uw: 55_987,
            cost: 1608,
            skip: 0,
        },
        Pt {
            khz: 1_785_600,
            perf: 400,
            uw: 70_421,
            cost: 1760,
            skip: 0,
        },
        Pt {
            khz: 1_996_800,
            perf: 447,
            uw: 84_884,
            cost: 1898,
            skip: 0,
        },
        Pt {
            khz: 2_227_200,
            perf: 499,
            uw: 104_200,
            cost: 2088,
            skip: 0,
        },
        Pt {
            khz: 2_400_000,
            perf: 538,
            uw: 118_947,
            cost: 2210,
            skip: 0,
        },
        Pt {
            khz: 2_745_600,
            perf: 615,
            uw: 156_920,
            cost: 2551,
            skip: 0,
        },
        Pt {
            khz: 2_918_400,
            perf: 654,
            uw: 184_914,
            cost: 2827,
            skip: 0,
        },
        Pt {
            khz: 3_072_000,
            perf: 688,
            uw: 210_611,
            cost: 3061,
            skip: 0,
        },
        Pt {
            khz: 3_321_600,
            perf: 744,
            uw: 259_568,
            cost: 3488,
            skip: 0,
        },
        Pt {
            khz: 3_532_800,
            perf: 792,
            uw: 309_507,
            cost: 3907,
            skip: 0,
        },
    ];

    const P6: [Pt; 16] = [
        Pt {
            khz: 1_017_600,
            perf: 241,
            uw: 44_022,
            cost: 1826,
            skip: 0,
        },
        Pt {
            khz: 1_209_600,
            perf: 286,
            uw: 56_105,
            cost: 1961,
            skip: 0,
        },
        Pt {
            khz: 1_401_600,
            perf: 332,
            uw: 69_540,
            cost: 2094,
            skip: 0,
        },
        Pt {
            khz: 1_689_600,
            perf: 400,
            uw: 92_947,
            cost: 2323,
            skip: 0,
        },
        Pt {
            khz: 1_958_400,
            perf: 464,
            uw: 116_018,
            cost: 2500,
            skip: 0,
        },
        Pt {
            khz: 2_246_400,
            perf: 532,
            uw: 146_297,
            cost: 2749,
            skip: 0,
        },
        Pt {
            khz: 2_438_400,
            perf: 577,
            uw: 170_008,
            cost: 2946,
            skip: 0,
        },
        Pt {
            khz: 2_649_600,
            perf: 628,
            uw: 197_325,
            cost: 3142,
            skip: 0,
        },
        Pt {
            khz: 2_841_600,
            perf: 673,
            uw: 225_573,
            cost: 3351,
            skip: 0,
        },
        Pt {
            khz: 3_072_000,
            perf: 728,
            uw: 264_719,
            cost: 3636,
            skip: 0,
        },
        Pt {
            khz: 3_283_200,
            perf: 778,
            uw: 306_123,
            cost: 3934,
            skip: 0,
        },
        Pt {
            khz: 3_513_600,
            perf: 832,
            uw: 356_712,
            cost: 4287,
            skip: 0,
        },
        Pt {
            khz: 3_801_600,
            perf: 901,
            uw: 445_247,
            cost: 4941,
            skip: 0,
        },
        Pt {
            khz: 4_089_600,
            perf: 969,
            uw: 547_322,
            cost: 5648,
            skip: 0,
        },
        Pt {
            khz: 4_204_800,
            perf: 996,
            uw: 590_298,
            cost: 5926,
            skip: 0,
        },
        Pt {
            khz: 4_320_000,
            perf: 1024,
            uw: 640_359,
            cost: 6253,
            skip: 0,
        },
    ];

    /// Offline sandbox tree. Every read happens inside it.
    struct Tree {
        root: PathBuf,
        dbg: String,
    }

    impl Tree {
        fn new(tag: &str) -> Self {
            Self::under(tag, "/sys/kernel/debug")
        }
        fn under(tag: &str, mount: &str) -> Self {
            static NEXT: AtomicU64 = AtomicU64::new(0);
            let dir = std::env::temp_dir().join(format!(
                "em-{}-{}-{}",
                tag,
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            ));
            let _ = fs::remove_dir_all(&dir);
            fs::DirBuilder::new()
                .mode(0o700)
                .recursive(true)
                .create(&dir)
                .expect("fixture root");
            let tree = Tree {
                root: dir.canonicalize().expect("canonical fixture root"),
                dbg: mount.trim_start_matches('/').to_owned(),
            };
            tree.mounts(&format!(
                "rootfs / rootfs rw 0 0\ndebugfs {mount} debugfs rw,nosuid,nodev,noexec,relatime 0 0\ntmpfs /dev tmpfs rw 0 0\n"
            ));
            tree
        }
        fn path(&self, rel: &str) -> PathBuf {
            self.root.join(rel)
        }
        fn put(&self, rel: &str, text: &str) {
            let p = self.path(rel);
            if let Some(parent) = p.parent() {
                fs::DirBuilder::new()
                    .mode(0o755)
                    .recursive(true)
                    .create(parent)
                    .expect("fixture dir");
            }
            fs::write(&p, text).expect("fixture file");
        }
        fn mounts(&self, text: &str) {
            self.put("proc/self/mounts", text);
        }
        fn em(&self, id: u32) -> String {
            format!("{}/energy_model/cpu{id}", self.dbg)
        }
        fn cpu(&self, id: u32) -> String {
            format!("sys/devices/system/cpu/cpufreq/policy{id}")
        }
    }

    impl Drop for Tree {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.root);
        }
    }

    fn policy(id: u32, members: u32, freqs: &[i64]) -> Policy {
        Policy {
            id,
            members,
            tier: 0,
            hw_min: 300_000,
            hw_max: freqs.last().copied().unwrap_or(0),
            opps: String::new(),
            frequencies: freqs.to_vec(),
            boost: Vec::new(),
        }
    }

    fn freqs(pts: &[Pt]) -> Vec<i64> {
        pts.iter().map(|p| p.khz).collect()
    }

    fn sm_policies() -> Vec<Policy> {
        vec![policy(0, 0x3f, &freqs(&P0)), policy(6, 0xc0, &freqs(&P6))]
    }

    /// Write a whole domain: shared capacity, the policy nodes and the EM
    /// nodes of the requested layout. Legacy power is rounded to whole mW, so
    /// its cost differs from the µW table.
    fn install(tree: &Tree, id: u32, cpus: &str, flags: &str, scale: u32, kind: Kind, pts: &[Pt]) {
        let em_max = pts[pts.len() - 1].khz as u64;
        let members: Vec<u32> = cpus.split(' ').filter_map(|s| s.parse().ok()).collect();
        for cpu in &members {
            tree.put(
                &format!("sys/devices/system/cpu/cpu{cpu}/cpu_capacity"),
                &format!("{scale}\n"),
            );
        }
        let pol = tree.cpu(id);
        let list: Vec<String> = pts.iter().map(|p| p.khz.to_string()).collect();
        tree.put(
            &format!("{pol}/scaling_available_frequencies"),
            &format!("{}\n", list.join(" ")),
        );
        tree.put(&format!("{pol}/related_cpus"), &format!("{cpus}\n"));
        let em = tree.em(id);
        match kind {
            Kind::LegacyMw => tree.put(&format!("{em}/units"), "milliWatts\n"),
            _ => tree.put(&format!("{em}/flags"), &format!("{flags}\n")),
        }
        tree.put(
            &format!("{em}/cpus"),
            &format!("{}-{}\n", members[0], members[members.len() - 1]),
        );
        for p in pts {
            let dir = format!("{em}/ps:{}", p.khz);
            let khz = p.khz as u64;
            let (power, cost) = match kind {
                Kind::Modern => (u64::from(p.uw), p.cost),
                Kind::V61 => (u64::from(p.uw), em_max * u64::from(p.uw) / khz),
                Kind::LegacyMw => {
                    let mw = u64::from(p.uw) / 1000;
                    (mw, em_max * (mw * 1000) / khz)
                }
            };
            tree.put(&format!("{dir}/frequency"), &format!("{}\n", p.khz));
            tree.put(&format!("{dir}/power"), &format!("{power}\n"));
            tree.put(&format!("{dir}/cost"), &format!("{cost}\n"));
            if kind != Kind::LegacyMw {
                tree.put(&format!("{dir}/inefficient"), &format!("{}\n", p.skip));
            }
            if kind == Kind::Modern {
                tree.put(&format!("{dir}/performance"), &format!("{}\n", p.perf));
            }
        }
    }

    fn sm8750(tag: &str) -> (Tree, Vec<Policy>) {
        let tree = Tree::new(tag);
        install(&tree, 0, "0 1 2 3 4 5", "0x3", 792, Kind::Modern, &P0);
        install(&tree, 6, "6 7", "0x1", 1024, Kind::Modern, &P6);
        (tree, sm_policies())
    }

    fn rejected(tree: &Tree, pols: &[Policy], why: &str) {
        let mut map = EnergyMap::default();
        map.refresh(&tree.root, pols, T0);
        assert_eq!(map.ready_mask() & 1, 0, "{why}");
        assert_eq!(map.assess(0, 3_532_800, 3_321_600), None, "{why}");
    }

    #[test]
    fn without_a_verified_table_nothing_is_reported() {
        let empty = EnergyMap::default();
        assert_eq!(empty.ready_mask(), 0);
        assert_eq!(empty.assess(0, 4_320_000, 4_204_800), None);

        // No debugfs mount at all.
        let (tree, pols) = sm8750("nodbg");
        tree.mounts("rootfs / rootfs rw 0 0\ntmpfs /dev tmpfs rw 0 0\n");
        rejected(&tree, &pols, "no debugfs");

        // No mount table.
        let (tree, pols) = sm8750("nomounts");
        fs::remove_file(tree.path("proc/self/mounts")).unwrap();
        rejected(&tree, &pols, "no mount table");

        // Mount point escaped by the kernel (`\040`): never guessed.
        let (tree, pols) = sm8750("escaped");
        tree.mounts("debugfs /sys/kernel/debug\\040x debugfs rw 0 0\n");
        rejected(&tree, &pols, "escaped mount point");

        // debugfs mounted, but no energy_model directory in it.
        let (tree, pols) = sm8750("noem");
        fs::remove_dir_all(tree.path("sys/kernel/debug/energy_model")).unwrap();
        rejected(&tree, &pols, "no energy_model");

        // A debugfs mount without the directory must not hide a later one.
        let (tree, pols) = sm8750("second");
        fs::DirBuilder::new()
            .recursive(true)
            .create(tree.path("vendor/empty"))
            .unwrap();
        tree.mounts(
            "debugfs /vendor/empty debugfs rw 0 0\ndebugfs /sys/kernel/debug debugfs rw 0 0\n",
        );
        let mut map = EnergyMap::default();
        map.refresh(&tree.root, &pols, T0);
        assert_eq!(map.ready_mask(), 0x41);

        // No policies in this frame.
        let (tree, _) = sm8750("nopolicy");
        let mut map = EnergyMap::default();
        map.refresh(&tree.root, &[], T0);
        assert_eq!(map.ready_mask(), 0);
    }

    #[test]
    fn the_mount_location_is_discovered_not_assumed() {
        let tree = Tree::under("vendor", "/vendor/dbg-em");
        install(&tree, 0, "0 1 2 3 4 5", "0x3", 792, Kind::Modern, &P0);
        install(&tree, 6, "6 7", "0x1", 1024, Kind::Modern, &P6);
        let mut map = EnergyMap::default();
        map.refresh(&tree.root, &sm_policies(), T0);
        assert_eq!(map.ready_mask(), 0x41);
        assert_eq!(map.assess(0, 3_532_800, 3_321_600), Some(true));
        // The usual path is not consulted at all.
        assert!(!tree.path("sys/kernel/debug/energy_model").exists());
    }

    #[test]
    fn sm8750_modern_curve_steps_one_opp_only_on_light_load() {
        let (tree, pols) = sm8750("modern");
        let mut map = EnergyMap::default();
        assert_eq!(map.ready_mask(), 0);
        assert_eq!(map.assess(0, 3_532_800, 3_321_600), None);
        map.refresh(&tree.root, &pols, T0);
        assert_eq!(map.ready_mask(), 0x41);

        for (base, next) in [
            (3_532_800, 3_321_600),
            (3_321_600, 3_072_000),
            (3_072_000, 2_918_400),
            (2_918_400, 2_745_600),
            (2_400_000, 2_227_200),
        ] {
            assert_eq!(
                map.assess(0, base, next),
                Some(true),
                "policy0 {base} -> {next}"
            );
            // The same frequencies are not a step inside the other domain.
            assert_eq!(
                map.assess(6, base, next),
                Some(false),
                "policy6 {base} -> {next}"
            );
        }
        for (base, next) in [
            (3_532_800, 3_072_000), // skips a step
            (3_532_800, 3_532_800), // no move
            (2_745_600, 2_400_000), // 615 -> 538: loses too much capacity
            (2_227_200, 1_996_800), // 499 -> 447: the same
            (960_000, 748_800),     // both marked inefficient
            (1_152_000, 960_000),   // lower OPP is inefficient, equal cost
            (556_800, 384_000),     // 124 -> 86: loses too much capacity
            (353_300, 332_160),     // not an OPP in the table
            (0, 0),
            (-1, -2),
        ] {
            assert_eq!(
                map.assess(0, base, next),
                Some(false),
                "policy0 {base} -> {next}"
            );
        }

        // The second domain keeps its own reference points.
        assert_eq!(map.assess(6, 4_320_000, 4_204_800), Some(true));
        assert_eq!(map.assess(6, 2_438_400, 2_246_400), Some(true));
        assert_eq!(map.assess(6, 2_841_600, 2_649_600), Some(true));
        assert_eq!(map.assess(6, 4_320_000, 4_089_600), Some(false));
        assert_eq!(map.assess(6, 2_649_600, 2_438_400), Some(false));
        assert_eq!(map.assess(6, 1_401_600, 1_209_600), Some(false));

        // A policy outside the last refresh has no table, not a false answer.
        assert_eq!(map.assess(1, 3_532_800, 3_321_600), None);
        assert_eq!(map.assess(7, 4_320_000, 4_204_800), None);
        assert_eq!(map.assess(16, 4_320_000, 4_204_800), None);
    }

    #[test]
    fn cpulist_and_space_separated_members_are_both_accepted() {
        let (tree, pols) = sm8750("cpulist");
        tree.put(&format!("{}/related_cpus", tree.cpu(0)), "0-5\n");
        tree.put(&format!("{}/cpus", tree.em(0)), "0,1,2,3,4,5\n");
        let mut map = EnergyMap::default();
        map.refresh(&tree.root, &pols, T0);
        assert_eq!(map.ready_mask(), 0x41);

        // One changed member rejects only that domain.
        tree.put(&format!("{}/cpus", tree.em(0)), "0-4\n");
        map.refresh(&tree.root, &pols, T0 + KEEP_MS);
        assert_eq!(map.ready_mask(), 0x40);
        assert_eq!(map.assess(0, 3_532_800, 3_321_600), None);
        assert_eq!(map.assess(6, 4_320_000, 4_204_800), Some(true));
    }

    #[test]
    fn states_above_the_regular_set_are_checked_but_never_targets() {
        let (tree, pols) = sm8750("boost");
        let dir = format!("{}/ps:3648000", tree.em(0));
        tree.put(&format!("{dir}/frequency"), "3648000\n");
        tree.put(&format!("{dir}/power"), "330000\n");
        tree.put(&format!("{dir}/performance"), "800\n");
        tree.put(&format!("{dir}/cost"), "4125\n");
        tree.put(&format!("{dir}/inefficient"), "0\n");
        let mut map = EnergyMap::default();
        map.refresh(&tree.root, &pols, T0);
        assert_eq!(map.ready_mask(), 0x41);
        assert_eq!(map.assess(0, 3_532_800, 3_321_600), Some(true));
        assert_eq!(map.assess(0, 3_648_000, 3_532_800), Some(false));

        // A contradicted boost point still rejects the whole domain.
        tree.put(&format!("{dir}/cost"), "4124\n");
        map.refresh(&tree.root, &pols, T0 + KEEP_MS);
        assert_eq!(map.ready_mask(), 0x40);
        assert_eq!(map.assess(6, 4_320_000, 4_204_800), Some(true));
    }

    #[test]
    fn legacy_milliwatts_and_61_layouts_are_accepted_with_native_costs() {
        // 5.x: milliWatts, no flags, no performance, no inefficient node.
        let tree = Tree::new("legacy");
        install(&tree, 0, "0 1 2 3 4 5", "0x3", 792, Kind::LegacyMw, &P0);
        install(&tree, 6, "6 7", "0x1", 1024, Kind::LegacyMw, &P6);
        let em0 = tree.em(0);
        assert_eq!(
            fs::read_to_string(tree.path(&format!("{em0}/ps:384000/power"))).unwrap(),
            "10\n"
        );
        assert_eq!(
            fs::read_to_string(tree.path(&format!("{em0}/ps:384000/cost"))).unwrap(),
            "92000\n"
        );
        assert!(!tree.path(&format!("{em0}/flags")).exists());
        assert!(!tree.path(&format!("{em0}/ps:384000/inefficient")).exists());
        let mut map = EnergyMap::default();
        map.refresh(&tree.root, &sm_policies(), T0);
        assert_eq!(map.ready_mask(), 0x41, "legacy mW");
        assert_eq!(map.assess(0, 3_532_800, 3_321_600), Some(true));
        assert_eq!(map.assess(0, 2_400_000, 2_227_200), Some(true));
        assert_eq!(map.assess(0, 1_152_000, 960_000), Some(false));
        assert_eq!(map.assess(6, 4_320_000, 4_204_800), Some(true));
        assert_eq!(map.assess(6, 2_649_600, 2_438_400), Some(false));

        // 6.1: flags, µW power, inefficient without performance.
        let tree = Tree::new("v61");
        install(&tree, 0, "0 1 2 3 4 5", "0x3", 792, Kind::V61, &P0);
        install(&tree, 6, "6 7", "0x1", 1024, Kind::V61, &P6);
        let em0 = tree.em(0);
        assert_eq!(
            fs::read_to_string(tree.path(&format!("{em0}/ps:384000/cost"))).unwrap(),
            "94060\n"
        );
        assert!(!tree.path(&format!("{em0}/ps:384000/performance")).exists());
        let mut map = EnergyMap::default();
        map.refresh(&tree.root, &sm_policies(), T0);
        assert_eq!(map.ready_mask(), 0x41, "6.1");
        assert_eq!(map.assess(0, 3_532_800, 3_321_600), Some(true));
        assert_eq!(map.assess(0, 960_000, 748_800), Some(false));
        assert_eq!(map.assess(6, 4_320_000, 4_204_800), Some(true));

        // 6.1 must not carry an inefficient flag that its own cost scan denies.
        tree.put(&format!("{em0}/ps:1152000/inefficient"), "1\n");
        map.refresh(&tree.root, &sm_policies(), T0 + KEEP_MS);
        assert_eq!(map.ready_mask(), 0x40);
    }

    #[test]
    fn malformed_or_contradicted_domains_are_rejected() {
        // Both unit families in one domain: never mixed.
        let (tree, pols) = sm8750("both");
        tree.put(&format!("{}/units", tree.em(0)), "milliWatts\n");
        rejected(&tree, &pols, "flags and units");

        // Unknown unit.
        let tree = Tree::new("unit");
        install(&tree, 0, "0 1 2 3 4 5", "0x3", 792, Kind::LegacyMw, &P0);
        tree.put(&format!("{}/units", tree.em(0)), "bogoWatts\n");
        rejected(&tree, &sm_policies(), "bogoWatts");

        // Unsupported flag value.
        let (tree, pols) = sm8750("flag");
        tree.put(&format!("{}/flags", tree.em(0)), "0x2\n");
        rejected(&tree, &pols, "flags 0x2");

        // Member set differs from the policy.
        let (tree, pols) = sm8750("cpus");
        tree.put(&format!("{}/cpus", tree.em(0)), "0-4\n");
        rejected(&tree, &pols, "em cpus misses a member");
        let (tree, pols) = sm8750("rel");
        tree.put(&format!("{}/related_cpus", tree.cpu(0)), "0 1 2 3 4\n");
        rejected(&tree, &pols, "related_cpus misses a member");
        let (tree, pols) = sm8750("dup");
        tree.put(&format!("{}/related_cpus", tree.cpu(0)), "0 1 2 3 4 5 5\n");
        rejected(&tree, &pols, "duplicate member");
        let (tree, pols) = sm8750("range");
        tree.put(&format!("{}/cpus", tree.em(0)), "0-70\n");
        rejected(&tree, &pols, "member out of range");
        let (tree, pols) = sm8750("mask");
        tree.put(&format!("{}/related_cpus", tree.cpu(0)), "0 1 2 3 4 5 6\n");
        rejected(&tree, &pols, "member outside the policy");
        // A policy that itself claims the wrong members is not trusted either.
        let (tree, _) = sm8750("policymask");
        let bad = vec![policy(0, 0x1f, &freqs(&P0)), policy(6, 0xc0, &freqs(&P6))];
        rejected(&tree, &bad, "policy members");

        // Cost that does not match the native formula.
        let (tree, pols) = sm8750("cost");
        tree.put(&format!("{}/ps:384000/cost", tree.em(0)), "1189\n");
        rejected(&tree, &pols, "bad cost");
        // Cost is required to be a single complete line.
        let (tree, pols) = sm8750("twolines");
        tree.put(&format!("{}/ps:384000/cost", tree.em(0)), "1188\n1188\n");
        rejected(&tree, &pols, "two lines");
        let (tree, pols) = sm8750("nul");
        tree.put(&format!("{}/ps:384000/cost", tree.em(0)), "1188\0\n");
        rejected(&tree, &pols, "nul byte");

        // Frequency node disagrees with its own directory name.
        let (tree, pols) = sm8750("freq");
        tree.put(&format!("{}/ps:384000/frequency", tree.em(0)), "400000\n");
        rejected(&tree, &pols, "frequency mismatch");

        // Power is not monotonic inside the domain.
        let (tree, pols) = sm8750("mono");
        tree.put(&format!("{}/ps:556800/power", tree.em(0)), "5000\n");
        tree.put(&format!("{}/ps:556800/cost", tree.em(0)), "403\n");
        rejected(&tree, &pols, "power not monotonic");

        // Capacity matters where it is part of the model: a different or
        // missing cpu_capacity inside one 6.1 domain rejects it.
        let tree = Tree::new("scale");
        install(&tree, 0, "0 1 2 3 4 5", "0x3", 792, Kind::V61, &P0);
        install(&tree, 6, "6 7", "0x1", 1024, Kind::V61, &P6);
        tree.put("sys/devices/system/cpu/cpu3/cpu_capacity", "800\n");
        rejected(&tree, &sm_policies(), "capacity mismatch");
        let tree = Tree::new("noscale");
        install(&tree, 0, "0 1 2 3 4 5", "0x3", 792, Kind::V61, &P0);
        install(&tree, 6, "6 7", "0x1", 1024, Kind::V61, &P6);
        fs::remove_file(tree.path("sys/devices/system/cpu/cpu5/cpu_capacity")).unwrap();
        rejected(&tree, &sm_policies(), "capacity missing");
        // A modern table carries its own performance score and does not read
        // cpu_capacity, exactly like the reviewed reference.
        let (tree, pols) = sm8750("modernscale");
        fs::remove_file(tree.path("sys/devices/system/cpu/cpu5/cpu_capacity")).unwrap();
        let mut map = EnergyMap::default();
        map.refresh(&tree.root, &pols, T0);
        assert_eq!(map.ready_mask(), 0x41);
        assert_eq!(map.assess(0, 3_532_800, 3_321_600), Some(true));

        // A point marked inefficient while another layout is expected.
        let (tree, pols) = sm8750("mixed");
        fs::remove_file(tree.path(&format!("{}/ps:384000/performance", tree.em(0)))).unwrap();
        rejected(&tree, &pols, "mixed ABI");
        let (tree, pols) = sm8750("noskip");
        fs::remove_file(tree.path(&format!("{}/ps:384000/inefficient", tree.em(0)))).unwrap();
        rejected(&tree, &pols, "missing inefficient node");
        let (tree, pols) = sm8750("badskt");
        tree.put(&format!("{}/ps:384000/inefficient", tree.em(0)), "2\n");
        rejected(&tree, &pols, "inefficient out of range");

        // The EM must cover every regular OPP, and the policy node must agree.
        let (tree, pols) = sm8750("few");
        fs::remove_dir_all(tree.path(&format!("{}/ps:384000", tree.em(0)))).unwrap();
        rejected(&tree, &pols, "missing regular state");
        let (tree, pols) = sm8750("opnode");
        let list: Vec<String> = freqs(&P0)[..15].iter().map(|f| f.to_string()).collect();
        tree.put(
            &format!("{}/scaling_available_frequencies", tree.cpu(0)),
            &format!("{}\n", list.join(" ")),
        );
        rejected(&tree, &pols, "policy node disagrees");
        let (tree, _) = sm8750("unsorted");
        let mut shuffled = freqs(&P0);
        shuffled.swap(0, 1);
        let bad = vec![policy(0, 0x3f, &shuffled), policy(6, 0xc0, &freqs(&P6))];
        rejected(&tree, &bad, "unsorted frequencies");
        let (tree, _) = sm8750("short");
        let bad = vec![
            policy(0, 0x3f, &[384_000, 1_152_000, 2_400_000]),
            policy(6, 0xc0, &freqs(&P6)),
        ];
        rejected(&tree, &bad, "fewer than four OPPs");
        let (tree, _) = sm8750("dupfreq");
        let mut with_dup = freqs(&P0);
        with_dup.push(3_532_800);
        let bad = vec![policy(0, 0x3f, &with_dup), policy(6, 0xc0, &freqs(&P6))];
        rejected(&tree, &bad, "duplicated OPP");

        // A junk or malformed state name is not skipped.
        let (tree, pols) = sm8750("junk");
        fs::DirBuilder::new()
            .recursive(true)
            .create(tree.path(&format!("{}/ps:abc", tree.em(0))))
            .unwrap();
        rejected(&tree, &pols, "junk ps entry");
        let (tree, pols) = sm8750("zero");
        fs::DirBuilder::new()
            .recursive(true)
            .create(tree.path(&format!("{}/ps:0384000", tree.em(0))))
            .unwrap();
        rejected(&tree, &pols, "leading zero state");
        let (tree, pols) = sm8750("tiny");
        fs::DirBuilder::new()
            .recursive(true)
            .create(tree.path(&format!("{}/ps:5000", tree.em(0))))
            .unwrap();
        rejected(&tree, &pols, "state out of range");

        // No symlink is followed: neither a state directory nor a node.
        let (tree, pols) = sm8750("linkcost");
        let real = tree.path("elsewhere/cost");
        fs::DirBuilder::new()
            .recursive(true)
            .create(tree.path("elsewhere"))
            .unwrap();
        fs::write(&real, "1188\n").unwrap();
        let node = tree.path(&format!("{}/ps:384000/cost", tree.em(0)));
        fs::remove_file(&node).unwrap();
        symlink(&real, &node).unwrap();
        rejected(&tree, &pols, "symlinked cost node");

        let (tree, pols) = sm8750("linkdir");
        let state = tree.path(&format!("{}/ps:384000", tree.em(0)));
        let moved = tree.path("elsewhere/state");
        fs::DirBuilder::new()
            .recursive(true)
            .create(tree.path("elsewhere"))
            .unwrap();
        fs::rename(&state, &moved).unwrap();
        symlink(&moved, &state).unwrap();
        rejected(&tree, &pols, "symlinked state directory");

        let (tree, pols) = sm8750("linkem");
        let em0 = tree.path(&tree.em(0));
        let moved = tree.path("elsewhere/cpu0");
        fs::DirBuilder::new()
            .recursive(true)
            .create(tree.path("elsewhere"))
            .unwrap();
        fs::rename(&em0, &moved).unwrap();
        symlink(&moved, &em0).unwrap();
        rejected(&tree, &pols, "symlinked domain directory");
    }

    #[test]
    fn ready_tables_are_cached_and_failures_back_off() {
        let (tree, pols) = sm8750("cache");
        let cost = format!("{}/ps:384000/cost", tree.em(0));
        tree.put(&cost, "1189\n");
        let mut map = EnergyMap::default();
        map.refresh(&tree.root, &pols, T0);
        assert_eq!(map.ready_mask(), 0x40);
        assert_eq!(map.assess(0, 3_532_800, 3_321_600), None);
        assert_eq!(map.assess(6, 4_320_000, 4_204_800), Some(true));

        // Repaired, but a rejected domain is not retried on every frame.
        tree.put(&cost, "1188\n");
        map.refresh(&tree.root, &pols, T0 + 1_000);
        assert_eq!(map.ready_mask(), 0x40);
        map.refresh(&tree.root, &pols, T0 + RETRY_MS - 1);
        assert_eq!(map.ready_mask(), 0x40);
        map.refresh(&tree.root, &pols, T0 + RETRY_MS);
        assert_eq!(map.ready_mask(), 0x41);

        // A ready domain is re-verified after its own interval.
        tree.put(&cost, "1189\n");
        map.refresh(&tree.root, &pols, T0 + RETRY_MS + 1_000);
        assert_eq!(map.ready_mask(), 0x41);
        map.refresh(&tree.root, &pols, T0 + RETRY_MS + KEEP_MS - 1);
        assert_eq!(map.ready_mask(), 0x41);
        let at = T0 + RETRY_MS + KEEP_MS;
        map.refresh(&tree.root, &pols, at);
        assert_eq!(map.ready_mask(), 0x40);

        // A stamp that moved backwards is never trusted as fresh.
        tree.put(&cost, "1188\n");
        map.refresh(&tree.root, &pols, at - 5);
        assert_eq!(map.ready_mask(), 0x41);

        // Dropping a policy drops its cached table.
        let only6 = vec![pols[1].clone()];
        map.refresh(&tree.root, &only6, at + 1);
        assert_eq!(map.ready_mask(), 0x40);
        assert_eq!(map.assess(0, 3_532_800, 3_321_600), None);
        assert_eq!(map.assess(6, 4_320_000, 4_204_800), Some(true));

        // Losing the debugfs mount is noticed once discovery is due again.
        tree.mounts("rootfs / rootfs rw 0 0\ntmpfs /dev tmpfs rw 0 0\n");
        map.refresh(&tree.root, &only6, at + 1 + KEEP_MS);
        assert_eq!(map.ready_mask(), 0);
        assert_eq!(map.assess(6, 4_320_000, 4_204_800), None);
    }

    #[test]
    fn a_changed_policy_shape_discards_the_old_verification_at_once() {
        let (tree, pols) = sm8750("shape");
        let mut map = EnergyMap::default();
        map.refresh(&tree.root, &pols, T0);
        assert_eq!(map.ready_mask(), 0x41);

        // No time passed: a changed member set must not keep the curve that
        // was verified against the old policy.
        let mut changed = pols.clone();
        changed[0].members = 0x1f;
        map.refresh(&tree.root, &changed, T0 + 1);
        assert_eq!(map.ready_mask(), 0x40);
        assert_eq!(map.assess(0, 3_532_800, 3_321_600), None);
        assert_eq!(map.assess(6, 4_320_000, 4_204_800), Some(true));

        // The original shape is verified again immediately.
        let mut again = pols.clone();
        map.refresh(&tree.root, &again, T0 + 2);
        assert_eq!(map.ready_mask(), 0x41);

        // A changed regular OPP list invalidates as well.
        again[0].frequencies.pop();
        map.refresh(&tree.root, &again, T0 + 3);
        assert_eq!(map.ready_mask(), 0x40);

        // So does a boost list change: the table that breaks at the same
        // moment is noticed without waiting for the re-read interval.
        let mut boost = pols.clone();
        map.refresh(&tree.root, &boost, T0 + 4);
        assert_eq!(map.ready_mask(), 0x41);
        tree.put(&format!("{}/ps:384000/cost", tree.em(0)), "1189\n");
        boost[0].boost = vec![3_648_000];
        map.refresh(&tree.root, &boost, T0 + 5);
        assert_eq!(map.ready_mask(), 0x40);

        // A hardware range change counts too.
        tree.put(&format!("{}/ps:384000/cost", tree.em(0)), "1188\n");
        let mut hw = pols.clone();
        map.refresh(&tree.root, &hw, T0 + 6);
        assert_eq!(map.ready_mask(), 0x41);
        tree.put(&format!("{}/ps:384000/cost", tree.em(0)), "1189\n");
        hw[0].hw_max = 3_648_000;
        map.refresh(&tree.root, &hw, T0 + 7);
        assert_eq!(map.ready_mask(), 0x40);
    }

    #[test]
    fn a_test_or_host_build_never_reads_the_live_device() {
        let pols = sm_policies();
        let mut map = EnergyMap::default();
        // The live root is refused even when the device really has a table.
        map.refresh(Path::new("/"), &pols, T0);
        assert_eq!(map.ready_mask(), 0);
        assert_eq!(map.assess(0, 3_532_800, 3_321_600), None);
        assert!(map.slots.is_empty());
        // A relative root is refused as well.
        map.refresh(Path::new("sys/devices/system/cpu"), &pols, T0);
        assert_eq!(map.ready_mask(), 0);
        // A sandbox root is still read normally afterwards.
        let (tree, pols) = sm8750("guard");
        map.refresh(&tree.root, &pols, T0 + 2 * RETRY_MS);
        assert_eq!(map.ready_mask(), 0x41);
        assert!(map
            .em_root
            .as_deref()
            .is_some_and(|p| p.starts_with(&tree.root)));
    }

    #[test]
    fn audit_separates_wide_and_ordinary_intervals_without_a_device_writer() {
        use crate::daemon::{audit::{Audit,Block}, Input,receipt::Cpu};
        let (tree,pols)=sm8750("passive");
        let paths=crate::Paths::at(&tree.root);
        let mut map=EnergyMap::default();map.refresh(&tree.root,&pols,T0);
        assert_eq!(map.ready_mask(),65);
        let mut x=Input::default();x.sample.temperature_milli=35000;x.sample.psi_total_us=Some(0);
        x.sample.psi_pct=0;x.sample.power_mw=900;
        for (base,why) in [(1996800,"wide"),(2400000,"ready")] {
            let mut a=Audit::default();
            let rows=[Cpu::audit_test(0,base),Cpu::audit_test(6,1689600)];
            for i in 0..=12 {
                x.now=1000+500*i;
                tree.put("proc/stat",&(0..8).map(|n|format!("cpu{n} {} 0 0 {}\n",4*i,46*i)).collect::<String>());
                let tis=pols[0].frequencies.iter().map(|k|format!("{k} {}\n",if *k==base {50*i} else {0})).collect::<String>();
                tree.put("sys/devices/system/cpu/cpufreq/policy0/stats/time_in_state",&tis);
                a.observe(&paths,&x,&pols,&rows,1,None,&map);
            }
            let r=a.test_record();
            println!("{base}: {r}");
            assert!(r.contains(&format!("audit_reason={why}\n")),"{r}");
            assert!(r.contains(if why=="wide"{"audit_axis_0=3,0,2000,0"}else{"audit_axis_0=3,2000,0,0"}));
            assert!(r.contains("audit_model_bp="));
            x.now+=500;a.observe(&paths,&x,&pols,&rows,1,Some(Block::Pressure),&map);
            let r=a.test_record();assert!(r.contains("audit_reason=pressure") && !r.contains("audit_current="));
            assert!(r.lines().any(|s|s.starts_with("audit_axis_0=") && s.ends_with(",1")));
            x.now+=500;a.observe(&paths,&x,&pols,&rows,0,None,&map);
            assert!(a.test_record().contains("audit_reason=unowned"));
            assert!(!paths.runtime.exists() && !paths.cpus().join("cpufreq/policy0/scaling_max_freq").exists());
        }
    }
    #[test]
    fn approved_wide_budget_is_model_bound_not_a_global_relaxation(){
        let (t,pols)=sm8750("dynamic");let mut map=EnergyMap::default();map.refresh(&t.root,&pols,10000);
        for (base,next) in [(1996800,1785600),(1785600,1555200)]{
            assert_ne!(map.assess(0,base,next),Some(true));
            assert!(map.dynamic(&pols[0],base,next));
            let mut altered=pols[0].clone();altered.members=1;
            assert!(!map.dynamic(&altered,base,next));
        }
        assert!(!map.dynamic(&pols[0],1996800,1555200));
        assert!(!map.dynamic(&pols[1],1689600,1401600));
        assert!(!map.dynamic(&pols[0],1152000,960000));
        assert!(!EnergyMap::default().dynamic(&pols[0],1996800,1785600));
    }
    #[test]
    fn native_bends_are_per_domain_and_never_survive_a_bad_table(){
        let (tree,ps)=sm8750("bend");let mut map=EnergyMap::default();
        map.refresh(&tree.root,&ps,T0);
        assert_eq!(map.knee(0),Some(2400000));assert_eq!(map.knee(6),Some(3072000));
        assert_eq!(map.knee(1),None);
        tree.put(&format!("{}/ps:384000/cost",tree.em(0)),"0\n");
        map.refresh(&tree.root,&ps,T0+KEEP_MS+1);
        assert_eq!(map.knee(0),None);assert_eq!(map.knee(6),Some(3072000));
        map.refresh(&tree.root,&[],T0+KEEP_MS+2);assert_eq!(map.knee(6),None);
    }
    #[test]
    fn weak_or_ambiguous_bends_are_not_estimates(){
        let make=|w:[i64;5]| Curve{status:Status::Ready,usable:5,points:w.iter().enumerate().map(|(i,&uw)|Point{khz:i as i64+1,perf:i as i64+1,uw,..Default::default()}).collect(),..Default::default()};
        assert_eq!(bend(&make([1,2,3,4,5])),None);
        assert_eq!(bend(&make([1,2,4,6,9])),None);
        let mut c=make([1,2,3,6,9]);assert_eq!(bend(&c),Some(3));
        c.points[2].skip=true;assert_ne!(bend(&c),Some(3));
    }

}
