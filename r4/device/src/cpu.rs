// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0
use crate::fs::{decimal, invalid, now_ms, optional, Id, Node, Reader, Root};
use crate::{Engine, Outcome, Release, Status};
use std::io;

mod plan;

pub(crate) const MAX: i64 = 10_000_000;
const BASE: &str = "/sys/devices/system/cpu";
const FQM: &str = "/proc/oplus_freqreq_monitor";
const MSM: [&str; 2] = [
    "/sys/module/msm_performance/parameters/cpu_max_freq",
    "/sys/kernel/msm_performance/parameters/cpu_max_freq",
];

fn dir(id: u32) -> String {
    format!("{BASE}/cpufreq/policy{id}")
}

fn max_path(id: u32) -> String {
    format!("{BASE}/cpufreq/policy{id}/scaling_max_freq")
}

pub(crate) fn id(path: &str) -> Option<u32> {
    let digits = path.strip_prefix(BASE)?.strip_prefix("/cpufreq/policy")?.strip_suffix("/scaling_max_freq")?;
    let n = decimal(digits).ok()?;
    (n < 16 && (digits.len() == 1 || !digits.starts_with('0'))).then_some(n as u32)
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Policy {
    pub id: u32,
    /// Bitmap of related CPUs, including the policy CPU itself.
    pub members: u32,
    /// 0 BIG, 1 MID2, 2 MID, 3 LITTLE; equal peaks retain independent IDs.
    pub tier: usize,
    pub hw_min: i64,
    pub hw_max: i64,
    /// Original validated scaling_available_frequencies for the policy crate.
    /// Empty if unavailable or malformed. Boost OPPs are not write targets.
    pub opps: String,
    pub frequencies: Vec<i64>,
    pub boost: Vec<i64>,
}

impl Policy {
    pub fn snap(&self, target_khz: i64) -> Option<i64> {
        self.frequencies.iter().copied().rev().find(|&v| v <= target_khz)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CpuSnapshot {
    pub id: u32,
    pub min_khz: Option<i64>,
    pub max_khz: Option<i64>,
    pub cur_khz: Option<i64>,
}

fn table(text: &str) -> io::Result<Vec<i64>> {
    let mut values = Vec::new();
    for token in text.split_ascii_whitespace() {
        let v = decimal(token)?;
        if token.len() > 8 || !(1..=MAX).contains(&v) {
            return Err(invalid());
        }
        values.push(v);
    }
    if values.is_empty() {
        return Err(invalid());
    }
    values.sort_unstable();
    values.dedup();
    Ok(values)
}

fn members(text: &str) -> io::Result<u32> {
    let mut mask = 0;
    for part in text.split(|c: char| c == ',' || c.is_ascii_whitespace()).filter(|s| !s.is_empty()) {
        let (a, b) = part.split_once('-').unwrap_or((part, part));
        let (a, b) = (decimal(a)?, decimal(b)?);
        if a > b || b >= 16 {
            return Err(invalid());
        }
        for cpu in a..=b {
            mask |= 1 << cpu;
        }
    }
    if mask == 0 { Err(invalid()) } else { Ok(mask) }
}

fn policy(root: &Root, id: u32) -> io::Result<Policy> {
    if id >= 16 {
        return Err(invalid());
    }
    // Each apply and its final validation reopen the policy from the root.
    read_policy(&root.reader(&dir(id)).map_err(|_| invalid())?, id)
}

fn snapshot(d: Option<&Reader>, id: u32) -> CpuSnapshot {
    let max=d.and_then(|r| r.number("scaling_max_freq").ok()).filter(|v|(1..=MAX).contains(v));
    snapshot_with_max(d,id,max)
}
fn snapshot_with_max(d: Option<&Reader>, id: u32, max_khz:Option<i64>) -> CpuSnapshot {
    let get = |name: &str| d?.number(name).ok().filter(|v| (1..=MAX).contains(v));
    CpuSnapshot {
        id, min_khz: get("scaling_min_freq"), max_khz,
        cur_khz: get("cpuinfo_cur_freq").or_else(|| get("scaling_cur_freq")),
    }
}

fn read_policy(d: &Reader, id: u32) -> io::Result<Policy> {
    let raw = d.text("scaling_available_frequencies", 4094).unwrap_or_default();
    let frequencies = table(&raw).unwrap_or_default();
    let maximum = d.number("cpuinfo_max_freq").unwrap_or(0);
    let hw_max = maximum.max(frequencies.last().copied().unwrap_or(0));
    if !(1..=MAX).contains(&hw_max) {
        return Err(invalid());
    }
    let mask = d.text("related_cpus", 1023)
        .and_then(|text| members(&text)).unwrap_or(0);
    let boost = d.text("scaling_boost_frequencies", 4094)
        .and_then(|s| table(&s)).unwrap_or_default();
    Ok(Policy {
        id, members: mask | (1 << id), tier: 0,
        hw_min: d.number("cpuinfo_min_freq").unwrap_or(0), hw_max,
        opps: if frequencies.is_empty() { String::new() } else { raw },
        frequencies, boost,
    })
}

impl Engine {
    pub fn topology(&self) -> io::Result<Vec<Policy>> {
        self.scan_policies(|_, _| {})
    }

    /// Fresh post-evaluation readback. Never used to authorize a write.
    pub fn patrol_snapshot(&self) -> io::Result<(Vec<Policy>, Vec<CpuSnapshot>)> {
        let mut states = Vec::with_capacity(2);
        let policies = self.scan_policies(|d, id| states.push(snapshot(Some(d), id)))?;
        Ok((policies, states))
    }

    fn scan_policies(&self, mut visit: impl FnMut(&Reader, u32)) -> io::Result<Vec<Policy>> {
        let Ok(base) = self.root.reader("/sys/devices/system/cpu/cpufreq") else {
            return Ok(Vec::new());
        };
        const NAMES: [&str; 16] = ["policy0", "policy1", "policy2", "policy3", "policy4", "policy5", "policy6", "policy7",
            "policy8", "policy9", "policy10", "policy11", "policy12", "policy13", "policy14", "policy15"];
        let mut policies: Vec<_> = NAMES.iter().enumerate().filter_map(|(id, name)| {
            let d = base.child(name).ok()?;
            let p = read_policy(&d, id as u32).ok()?;
            visit(&d, p.id);
            Some(p)
        }).collect();
        let mut ladder: Vec<_> = policies.iter().map(|p| p.hw_max).collect();
        ladder.sort_unstable();
        ladder.dedup();
        for p in &mut policies {
            let above = ladder.iter().filter(|&&v| v > p.hw_max).count();
            p.tier = if above == 0 { 0 } else if above + 1 == ladder.len() { 3 }
                else if above == 1 && ladder.len() >= 4 { 1 } else { 2 };
        }
        Ok(policies)
    }

    /// Optional AI floor input only. Not a substitute for the writer's fresh floor check.
    pub fn cpu_min(&self, id: u32) -> Option<i64> {
        if id >= 16 { return None; }
        self.root.number(&format!("{}/scaling_min_freq", dir(id))).ok()
            .filter(|v| (1..=MAX).contains(v))
    }

    /// Scheduling hint only; no journal, no ownership and no write.
    pub fn cpu_max_at_peak(&self,p:&Policy)->bool {
        p.id<16 && p.hw_max>0 && !p.frequencies.is_empty()
            && self.root.number(&format!("{}/cpuinfo_max_freq",dir(p.id))).ok()==Some(p.hw_max)
            && self.journal.get(&max_path(p.id)).is_none()
            && self.root.number(&max_path(p.id)).ok()==Some(p.hw_max)
    }

    /// Cheap continuity check during the optional dwell. Never authorizes a
    /// write: the actual decision reopens the node and synchronizes ownership.
    pub fn holding_cpu(&self, id: u32, target: i64) -> bool {
        if id >= 16 || target <= 0 { return false; }
        let path = max_path(id);
        self.journal.get(&path).is_some_and(|r| {
            r.cpu && r.valid() && r.until == 0 && r.wanted == target
                && self.root.node(&path).is_ok_and(|n| n.id == r.id && n.raw == target)
        })
    }

    /// App readback only. A historical or pre-boot Max is not a live frame lease.
    pub fn frame_receipt(&self, id: u32, base: i64, target: i64) -> bool {
        self.journal.boot.is_some() && self.holding_cpu(id, target)
            && self.journal.get(&max_path(id)).is_some_and(|r| {
                r.boot == self.journal.boot && r.before == base
            })
    }

    /// Display only. On some drivers cpuinfo_cur_freq sticks at the hardware
    /// peak. Check another real sample against this policy's max, never clamp.
    pub fn cpu_display(&self, id: u32) -> io::Result<CpuSnapshot> {
        if id >= 16 { return Err(invalid()); }
        let reader = self.root.reader(&dir(id)).ok();
        let mut sample = snapshot(reader.as_ref(), id);
        if let Some(max) = sample.max_khz {
            if sample.cur_khz.is_some_and(|v| v > max) {
                sample.cur_khz = reader.and_then(|d| d.number("scaling_cur_freq").ok())
                    .filter(|v| (1..=max).contains(v));
            }
        }
        Ok(sample)
    }

    pub fn cpu(&self, id: u32) -> io::Result<CpuSnapshot> {
        if id >= 16 {
            return Err(invalid());
        }
        Ok(snapshot(self.root.reader(&dir(id)).ok().as_ref(), id))
    }
}

// Distinguish verified votes from broken or incomplete rows. None can
// authorize a write. Finish parsing before classifying a veto as stable.
fn msm_allows(text: &str, p: &Policy, current: i64, gate: &mut &'static str) -> io::Result<()> {
    *gate = "msm_format";
    if text.trim().is_empty() { return Err(invalid()); }
    let mut veto = false;
    let mut seen = 0u32;
    for field in text.split_ascii_whitespace() {
        let (cpu, val) = field.split_once(':').ok_or_else(invalid)?;
        let (cpu, val) = (decimal(cpu)?, decimal(val)?);
        if cpu >= 16 || seen & (1 << cpu) != 0 {
            return Err(invalid());
        }
        seen |= 1 << cpu;
        // An off-OPP vote can still round down to the observed maximum.
        if p.members & (1 << cpu) != 0 && val > 0 && val < p.hw_max
            && !p.frequencies.iter().chain(&p.boost).any(|&v| current < v && v <= val) {
            veto = true;
        }
    }
    // MSM may only expose the clusters it controls. Silence about every
    // member of this policy is not an external veto; partial coverage is
    // ambiguous and still fails closed.
    let covered = seen & p.members;
    if covered != 0 && covered != p.members { *gate="msm_partial"; return Err(invalid()); }
    if veto { *gate="msm_vote"; return Err(invalid()); }
    *gate="-";
    Ok(())
}

const HEADER: &str = "req, index, timestamp, cluster, pid, larget_min, smallest_max, min, max, max_cluster, comm, utc, stack";

fn fqm(text: &str, cluster: i64, current: i64, now: i64, reason:&mut &'static str) -> io::Result<()> {
    *reason="fqm_format";
    let mut lines = text.split_terminator('\n');
    let first = lines.next().ok_or_else(invalid)?;
    if !text.ends_with('\n') || !first.starts_with("cnt, ")
        || first.len() > 510 || lines.next() != Some(HEADER) {
        return Err(invalid());
    }
    let mut request = None;
    let (mut latest, mut value, mut conflict) = (0, 0, false);
    for (n, line) in lines.enumerate() {
        if n >= 2048 || line.len() > 510 {
            return Err(invalid());
        }
        if !line.contains("store_scaling_max_freq") {
            continue;
        }
        let cols: Vec<_> = line.splitn(13, ',').map(str::trim).collect();
        if cols.len() != 13 || cols[10].is_empty() || cols[11].is_empty()
            || !cols[12].starts_with("freq_qos_update_request<-store_scaling_max_freq<-") {
            return Err(invalid());
        }
        for i in [1, 4, 5, 6, 7, 9] {
            cols[i].parse::<i32>().map_err(|_| invalid())?;
        }
        let (req, stamp, domain, limit) = (
            decimal(cols[0])?, decimal(cols[2])?, decimal(cols[3])?, decimal(cols[8])?,
        );
        if domain != cluster {
            continue;
        }
        if stamp == 0 || stamp > now || limit == 0 || request.is_some_and(|id| id != req) {
            return Err(invalid());
        }
        request = Some(req);
        if stamp > latest {
            latest = stamp;
            value = limit;
            conflict = false;
        } else if stamp == latest && value != limit {
            conflict = true;
        }
    }
    *reason=if conflict {"fqm_conflict"} else if latest==0 {"fqm_missing"}
        else if now-latest>60_000 {"fqm_expired"} else if value!=current {"fqm_mismatch"}
        else {*reason="-";return Ok(());};
    Err(invalid())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Evidence {
    Unmonitored,
    Regular,
    Fqm,
}

// Negative observations only. An expired proof never establishes a baseline,
// extends the retry deadline or counts towards the two-sample permission.
#[derive(Clone, Copy)]
pub(crate) struct Expired { node:Node, members:u32, goal:i64, cluster:i64, first:i64, last:i64, n:u8 }
impl Expired {
    fn same(&self,other:&Self)->bool{
        self.node==other.node && self.members==other.members && self.goal==other.goal
            && self.cluster==other.cluster && self.last>0 && (0..=1500).contains(&(other.last-self.last))
    }
    fn defer(&self, now:i64)->bool {
        Self::window(self.n,self.first,self.last,now)
    }
    fn window(n:u8,first:i64,last:i64,now:i64)->bool{
        n>=3 && first>0 && first<=last && (0..1000).contains(&now.saturating_sub(last))
    }
}
struct Denial<'a> { old:Option<Expired>, key:Expired, slot:&'a mut Option<Expired> }
/// Neither the monitor nor MSM supplies a restore value. They can only veto.
fn evidence(root: &Root, p: &Policy, current: i64, off: bool, gate: &mut &'static str, veto: &mut Option<String>, mut denied:Option<Denial<'_>>) -> io::Result<Evidence> {
    *gate="source_io";
    let msm = match optional(root.text(MSM[0], 1023))? {
        Some(t) => Some(t),
        None => optional(root.text(MSM[1], 1023))?,
    };
    let monitor = root.exists(FQM)?;
    if !monitor && msm.is_none() {
        return Ok(Evidence::Unmonitored);
    }
    let d = dir(p.id);
    let mask = members(&root.text(&format!("{d}/related_cpus"), 1023)?)?;
    if mask != p.members {
        return Err(invalid());
    }
    if let Some(text) = msm {
        let ok=msm_allows(&text,p,current,gate);
        if *gate=="msm_vote" { *veto=Some(text); }
        ok?;
    }
    if !monitor {
        return Ok(Evidence::Unmonitored);
    }
    *gate="fqm_config";
    match root.text(&format!("{FQM}/fqm_enable"), 31)?.trim_end() {
        "enabled=0" if !off
            && p.frequencies.first() == Some(&p.hw_min)
            && (p.frequencies.contains(&current) || p.boost.contains(&current))
            && match (p.frequencies.last(), p.boost.last()) {
                (_, Some(&peak)) => peak == p.hw_max && p.boost.first().is_some_and(|&v| v > current),
                (Some(&peak), None) => peak == p.hw_max,
                _ => false,
            }
            && optional(root.text(&format!("{d}/boost"), 30))?
                .map_or(p.boost.is_empty(), |text| text.trim_end() == "0")
            && root.text(&format!("{BASE}/cpufreq/boost"), 30)?.trim_end() == "0" => Ok(Evidence::Regular),
        "enabled=1" if root.number(&format!("{FQM}/fqm_dump_enable"))? == 1 => {
            *gate="fqm_cluster";
            let mut cluster = None;
            for cpu in 0..16 {
                if mask & (1 << cpu) != 0 {
                    let c = root.number(&format!("{BASE}/cpu{cpu}/topology/cluster_id"))?;
                    if cluster.replace(c).is_some_and(|prev| prev != c) {
                        return Err(invalid());
                    }
                }
            }
            let cluster=cluster.ok_or_else(invalid)?;
            let mut prior=None;
            if let Some(t)=denied.as_mut(){
                t.key.cluster=cluster;
                prior=t.old.filter(|old|old.same(&t.key));
                if let Some(old)=prior.filter(|old|old.defer(t.key.last)) {
                    *t.slot=Some(old); *gate="fqm_deferred"; return Err(invalid());
                }
            }
            *gate="fqm_dump";
            let text = root.text(&format!("{FQM}/fqm_dump"), 2050 * 511)?;
            *gate="fqm_proof";
            if let Err(err)=fqm(&text, cluster, current, now_ms(),gate){
                if *gate=="fqm_expired" {
                    if let Some(mut t)=denied {
                        if let Some(old)=prior { t.key.first=old.first;t.key.n=old.n.saturating_add(1); }
                        *t.slot=Some(t.key);
                    }
                }
                return Err(err);
            }
            Ok(Evidence::Fqm)
        }
        _ => Err(invalid()),
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) struct Sample {
    since: i64,
    id: Id,
    value: i64,
    evidence: Evidence,
    goal: i64,
    mask: u32,
}

fn stable(slot: &mut Option<Sample>, mut sample: Sample, now: i64) -> bool {
    if let Some(previous) = *slot {
        sample.since = previous.since;
        let age = now.saturating_sub(previous.since);
        if sample == previous && (0..=6500).contains(&age) {
            return age >= 200;
        }
    }
    *slot = Some(Sample { since: now, ..sample });
    false
}

fn floor(root: &Root, p: &Policy, node: Node, base: i64, target: i64, park: bool) -> io::Result<()> {
    let lo = root.number(&format!("{}/scaling_min_freq", dir(p.id)))?;
    if p.hw_min > 0 && p.hw_min <= lo && (lo < base.min(target) || (park && lo == target && target == base && target == p.hw_min)) && target < node.raw && node.raw <= p.hw_max {
        Ok(())
    } else {
        Err(invalid())
    }
}

pub(crate) fn release_check(root: &Root, id: u32, before: i64) -> io::Result<()> {
    let lo = root.number(&format!("{}/scaling_min_freq", dir(id)))?;
    if lo > 0 && lo < before && before <= MAX { Ok(()) } else { Err(invalid()) }
}

impl Engine {
    /// One normal-state evaluation. Clamp to a validated regular OPP; a
    /// looser new goal never undoes a previous, tighter application.
    pub fn apply_cpu(&mut self, id: u32, target_khz: i64) -> io::Result<Outcome> {
        self.patrol_cpu(id, target_khz, false, None)
    }

    /// A frame trial may tighten a ceiling or return one owned step. Never
    /// inherit an external ceiling as the restoration baseline.
    pub fn frame_step(&mut self, expected: &Policy, identity: (u64, u64), previous: i64,
                      target: i64, permit: impl Fn() -> bool) -> io::Result<Option<Outcome>> {
        let id = expected.id;
        if id >= 16 || self.screen_off || now_ms() < self.resume_at || !self.can_apply()? {
            return Ok(None);
        }
        let path = max_path(id);
        let (Ok(node), Ok(p)) = (self.root.node(&path), policy(&self.root, id)) else { return Ok(None) };
        if node.id != Id(identity.0, identity.1) || node.raw != previous || !node.writable()
            || p.hw_max != expected.hw_max || p.hw_min != expected.hw_min || p.members != expected.members
            || p.frequencies != expected.frequencies || p.boost != expected.boost
            || p.snap(target) != Some(target) || p.boost.contains(&target) || target == previous || target >= p.hw_max {
            return Ok(None);
        }
        let owned = self.journal.get(&path).is_some_and(|r| r.valid() && r.until == 0
            && r.id == node.id && r.before == p.hw_max && r.wanted == previous);
        if (previous == p.hw_max && self.has_records()) || (previous != p.hw_max && !owned) {
            return Ok(None);
        }
        let root = &self.root;
        let validate = || {
            if !permit() || policy(root, id)? != p { return Err(invalid()); }
            if target > previous {
                if p.frequencies.iter().copied().find(|v| *v>previous && !p.boost.contains(v))!=Some(target) {
                    return Err(invalid());
                }
                release_check(root, id, target)
            } else {
                floor(root, &p, node, target, target, false)
            }
        };
        if validate().is_err() { return Ok(None); }
        let submitted = if target > previous {
            let Some(row) = self.journal.get(&path).cloned() else {return Ok(None)};
            self.journal.withdraw_cpu(root,node,row,target,validate)?
        } else {
            self.journal.submit(root,&path,node,target,validate)?
        };
        self.outcome(&path, node, target, submitted, Some).map(Some)
    }

    /// Tighten only an owned, visible cap. A higher selection is not a request to raise it.
    pub fn sleep_cpu(&mut self, expected: &Policy, goal: i64, permit: impl Fn() -> bool) -> io::Result<Option<Outcome>> {
        let id = expected.id;
        if !self.screen_off || !self.owns_cpu_request(id) || !self.can_apply()? { return Ok(None); }
        let path = max_path(id);
        let (Ok(node), Ok(p)) = (self.root.node(&path), policy(&self.root, id)) else { return Ok(None) };
        if !node.writable() || p.snap(node.raw) != Some(node.raw) || !self.journal.get(&path)
            .is_some_and(|r| r.id == node.id && r.wanted == node.raw && r.until == 0 && r.valid()) {
            return Ok(None);
        }
        if p.hw_max != expected.hw_max || p.members != expected.members || p.frequencies != expected.frequencies
            || p.snap(goal) != Some(goal) || p.boost.contains(&goal) || now_ms() < self.resume_at
            || floor(&self.root, &p, node, goal, goal, false).is_err() || !permit() { return Ok(None); }
        let root = &self.root;
        let sent = self.journal.submit(root, &path, node, goal, || {
            if policy(root, id)? != p || !permit() { return Err(invalid()); }
            floor(root, &p, node, goal, goal, false)
        })?;
        self.outcome(&path, node, goal, sent, Some).map(Some)
    }

    // Explicit BIG_MIN only: never write scaling_min_freq. An exact hardware
    // minimum is allowed only if it is also the current, verified floor.
    pub fn park_peak(&mut self, id: u32) -> io::Result<Outcome> {
        let p = self.topology()?.into_iter().find(|p| p.id == id && p.tier == 0).ok_or_else(invalid)?;
        self.apply_ceiling(id, p.hw_min, true, false, None)
    }

    /// Retire only a temporary tightening, never an external lower limit. The
    /// saved pre-session Max remains the final handback target across a crash.
    pub fn withdraw_cpu(&mut self, id: u32, trial: i64, base: i64) -> io::Result<bool> {
        if id >= 16 || !self.can_apply()? { return Ok(false); }
        let path = max_path(id);
        let Ok(node) = self.root.node(&path) else { return Ok(false) };
        match self.sync(&path, node)? {
            super::Ownership::Pending => return Ok(false),
            super::Ownership::New => return Ok(true),
            super::Ownership::Confirmed => {}
        }
        let row = self.journal.get(&path).cloned().ok_or_else(invalid)?;
        // A previous withdrawal can become visible after its readback window.
        // sync() has now confirmed the staged baseline, not the older trial.
        if row.wanted != trial { return Ok(row.wanted == base); }
        if base >= row.before || base <= 0 {
            if !matches!(self.restore(&row, false)?, Release::Retired(_)) { return Ok(false); }
            self.journal.set(&self.root, &path, None)?;
            return Ok(true);
        }
        if base <= trial { return Ok(true); }
        let p = policy(&self.root, id)?;
        if !p.frequencies.contains(&base) || release_check(&self.root, id, base).is_err() {
            return Ok(false);
        }
        let root = &self.root;
        let submitted = self.journal.withdraw_cpu(root, node, row, base, || {
            if policy(root, id)? != p { return Err(invalid()); }
            release_check(root, id, base)
        })?;
        Ok(self.outcome(&path, node, base, submitted, Some)?.status == Status::Applied)
    }

    /// At most one write, based on the same fresh Max and OPP table that are
    /// checked again by submit. `extra` is only a proposal for an owned cap
    /// at exact equality, never a target for a raised or already lower Max.
    pub fn patrol_cpu(
        &mut self, id: u32, target_khz: i64, half_step: bool, extra: Option<i64>,
    ) -> io::Result<Outcome> {
        self.apply_ceiling(id, target_khz, false, half_step, extra)
    }

    fn apply_ceiling(
        &mut self, id: u32, target_khz: i64, park: bool, half_step: bool, extra: Option<i64>,
    ) -> io::Result<Outcome> {
        if id >= 16 {
            return Err(invalid());
        }
        let path = max_path(id);
        let index = id as usize;
        // Consume the earlier observation even on I/O failure. Only a new
        // fully qualified observation can arm the next attempt.
        let mut earlier=self.samples[index].take();
        let last_expired=self.expired[index].take();
        self.vote_nodes[index]=None;
        self.cpu_gate[index]="-";
        self.observed_max[index]=None;
        let node = match self.root.node(&path) {
            Ok(n) if (1..=MAX).contains(&n.raw) => n,
            _ => {
                self.samples[index] = None;
                return Ok(Outcome::new(Status::Unconfirmed, 0, None));
            }
        };
        let p = policy(&self.root, id)?;
        let base = p.snap(target_khz).unwrap_or(0);
        if !self.can_apply()? {
            self.samples[index] = None;
            self.cpu_gate[index]="handoff";
            return Ok(Outcome::new(Status::Pending, base, Some(node.raw)));
        }
        let owner = self.sync(&path, node)?;
        if base == 0 || target_khz > MAX {
            self.samples[index] = None;
            return Ok(Outcome::new(Status::Floor, base, Some(node.raw)));
        }
        // A stale plan must not become an accidental extra step below its target.
        if half_step && base != target_khz {
            self.samples[index] = None;
            return Ok(Outcome::new(Status::Unconfirmed, 0, Some(node.raw)));
        }
        let owned = matches!(owner, super::Ownership::Confirmed);
        self.observed_max[id as usize]=Some(node.raw);
        let goal = plan::select(&p, node.raw, base, half_step,
                                extra.filter(|_| owned && base == target_khz));
        let result = |s| Ok(Outcome::new(s, goal, Some(node.raw)));
        if node.raw <= goal || matches!(owner, super::Ownership::Pending) {
            self.samples[index] = None;
            return result(if node.raw < goal { Status::Lower }
                else if matches!(owner, super::Ownership::Pending) { self.cpu_gate[index]="ownership"; Status::Pending }
                else { Status::Matched });
        }
        if floor(&self.root, &p, node, base, goal, park).is_err() {
            self.samples[index] = None;
            self.cpu_gate[index]="floor";
            return result(Status::Floor);
        }
        if !node.writable() {
            self.samples[index] = None;
            self.cpu_gate[index]="locked";
            return result(Status::Locked);
        }
        let now = now_ms();
        if now <= 0 || now < self.resume_at {
            self.cpu_gate[index]="resume";
            self.samples[index] = None;
            return result(Status::Pending);
        }
        let off = self.screen_off;
        let proof = if matches!(owner, super::Ownership::New) && node.raw != p.hw_max {
            let mut why="-";
            let mut veto=None;
            let denial=(!off && !park && extra.is_none()).then_some(Denial{
                old:last_expired, key:Expired{node,members:p.members,goal,cluster:-1,first:now,last:now,n:1},slot:&mut self.expired[index]});
            let Ok(proof) = evidence(&self.root, &p, node.raw, off, &mut why, &mut veto,denial) else {
                if why=="fqm_deferred" {self.fqm_deferred=self.fqm_deferred.saturating_add(1);}
                self.cpu_gate[index]=why;
                self.vote_nodes[index]=veto.map(|text|(node,text));
                self.samples[index] = None;
                return result(Status::Pending);
            };
            let sample = Sample { since: now, id: node.id, value: node.raw, evidence: proof, goal, mask: p.members };
            if !stable(&mut earlier, sample, now) {
                self.samples[index]=earlier;
                self.cpu_gate[index]="stabilizing";
                return result(Status::Pending);
            }
            Some(proof)
        } else {
            None
        };
        self.samples[index] = None;
        let root = &self.root;
        let submitted = self.journal.submit(root, &path, node, goal, || {
            if policy(root, id)? != p {
                return Err(invalid());
            }
            if let Some(expected) = proof {
                if evidence(root, &p, node.raw, off, &mut "-",&mut None,None)? != expected {
                    return Err(invalid());
                }
            }
            floor(root, &p, node, base, goal, park)
        })?;
        self.outcome(&path, node, goal, submitted, Some)
    }
}

impl Engine {
    /// For diagnostics, not permission to change a node. The journal must
    /// contain a settled request, on this boot and this exact node. A matching
    /// number alone is not ownership (nor proof of the counterfactual gain).
    pub(crate) fn settled(&self,path:&str,node:Node)->bool {
        let Some(row)=self.journal.get(path) else {return false};
        row.boot.is_some() && row.boot==self.journal.boot && row.until==0 && row.wanted==node.raw
            && row.observe(node)==crate::ledger::Observation::Owned
    }

    /// Reuse the existing readback descriptor for ownership; never open a
    /// second Max or confuse identical values on a replacement inode.
    pub fn measured_policies(&self, held:&mut u32)->io::Result<(Vec<Policy>,Vec<CpuSnapshot>)> {
        *held=0;
        let mut states=Vec::with_capacity(2);
        let policies=self.scan_policies(|d,id| {
            let state=if self.owns_cpu_request(id) {
                let max=d.identified("scaling_max_freq").ok().map(|(raw,node)|{
                    if node.is_some_and(|n|self.settled(&max_path(id),n)){*held|=1<<id;}
                    raw
                }).filter(|v|(1..=MAX).contains(v));
                snapshot_with_max(Some(d),id,max)
            }else{snapshot(Some(d),id)};
            states.push(state)
        })?;
        Ok((policies,states))
    }

    /// Recheck an unsolicited hint, not a periodic safety check. Only a
    /// *continuing veto*, on an unowned node, can save an early full cycle.
    /// If the old vote stops vetoing, this frame grants no write: the caller
    /// must go through the original owner, floor, FQM and two-sample checks.
    pub fn same_vote_veto(&self, id:u32, max:i64, members:u32) -> bool {
        let Some(Some((old,text))) = self.vote_nodes.get(id as usize) else {return false};
        if old.raw != max || self.owns_cpu_request(id) {return false;}
        let Ok(node) = self.root.node(&max_path(id)) else {return false};
        if node != *old {return false;}
        let Ok(p) = policy(&self.root,id) else {return false};
        if p.members != members || p.frequencies.is_empty() {return false;}
        // No FQM dump on this path. A changed or missing MSM row always
        // returns to the full policy evaluation, even under a continuing veto.
        let latest=match optional(self.root.text(MSM[0],1023)) {
            Ok(Some(s))=>s,
            Ok(None)=>match self.root.text(MSM[1],1023){Ok(s)=>s,Err(_)=>return false},
            Err(_)=>return false,
        };
        let mut gate="-";
        latest==*text && msm_allows(&latest,&p,max,&mut gate).is_err() && gate=="msm_vote"
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn negative_deadline_is_bounded_even_without_a_valid_clock() {
        fn defer(n:u8,from:i64,last:i64,now:i64)->bool{Expired::window(n,from,last,now)}
        assert!(!defer(2,10,100,101));assert!(!defer(3,10,100,99));
        assert!(defer(3,10,100,1099));assert!(!defer(3,10,100,1100));
        assert!(!defer(3,100,99,100));assert!(!defer(3,0,0,1));
    }
    #[test]
    fn ring_uses_latest_independent_max_only() {
        let row = |stamp, max| format!("7, 3, {stamp}, 1, 44, 0, 42, 0, {max}, 1, owner, time, freq_qos_update_request<-store_scaling_max_freq<-other\n");
        let dump = format!("cnt, 2\n{HEADER}\n{}{}", row(90, 54), row(70, 42));
        assert!(fqm(&dump, 1, 54, 95, &mut "-").is_ok());
        assert!(fqm(&dump, 1, 42, 95, &mut "-").is_err());
        assert!(fqm(&dump, 1, 54, 89, &mut "-").is_err());
        assert!(fqm(&dump, 1, 54, 60091, &mut "-").is_err());
        assert!(fqm(&format!("{dump}{}", row(90, 33)), 1, 54, 95, &mut "-").is_err());
        assert!(fqm(&dump.replace("update_request", "unknown"), 1, 54, 95, &mut "-").is_err());
    }

    #[test]
    fn stable_sample_is_bound_to_time_and_identity() {
        let mut slot = None;
        let s = Sample { since: 100, id: Id(1, 2), value: 54, goal: 43, mask: 3, evidence: Evidence::Regular };
        assert!(!stable(&mut slot, s, 100));
        assert!(!stable(&mut slot, s, 299));
        assert!(stable(&mut slot, s, 300));
        assert!(!stable(&mut slot, s, 6601));
        assert!(!stable(&mut slot, Sample { id: Id(1, 3), ..s }, 6900));
    }
}
