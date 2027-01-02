// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0
use crate::fs::{decimal, invalid, now_ms, optional, Id, Node, Reader, Root};
use crate::{Engine, Outcome, Release, Status};
use std::io;

mod plan;
mod ring;
pub(crate) mod track;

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

/// Only a negative scheduling hint *after* a CPU handback was submitted.
/// Require the identical aggregate from every member of one confirmed policy;
/// partial and duplicate rows, off-table values and ambiguous aliases fail.
pub(super) fn same_release_vote(root:&Root,id:u32,current:i64,before:i64)->Option<u32> {
    let d=root.reader(&dir(id)).ok()?;
    let p=read_policy(&d,id).ok()?;
    if p.hw_min<=0 || current<=p.hw_min || current>=before || before>p.hw_max
        || !p.frequencies.contains(&current) || !p.frequencies.contains(&before)
        || p.boost.contains(&current) || p.boost.contains(&before)
        || !(p.hw_min..=current).contains(&d.number("scaling_min_freq").ok()?) {return None;}
    let mut members=0u32;
    for word in d.text("related_cpus",256).ok()?.split_ascii_whitespace(){
        let (lo,hi)=word.split_once('-').unwrap_or((word,word));
        let (lo,hi)=(decimal(lo).ok()?,decimal(hi).ok()?);
        if lo>hi || !(0..16).contains(&lo) || !(0..16).contains(&hi){return None;}
        for cpu in lo..=hi {
            if members&(1<<cpu)!=0{return None;}
            members|=1<<cpu;
        }
    }
    if members!=p.members || members&(1<<id)==0 {return None;}
    let mut found=false;
    for path in MSM {
        let Some(text)=optional(root.text(path,1023)).ok()? else {continue;};
        let mut seen=0u32;
        for field in text.split_ascii_whitespace() {
            let (cpu,value)=field.split_once(':')?;
            let cpu=decimal(cpu).ok()?;let value=decimal(value).ok()?;
            if !(0..16).contains(&cpu) || seen&(1<<cpu)!=0 || !(0..=i32::MAX as i64).contains(&value) {return None;}
            seen|=1<<cpu;
            if members&(1<<cpu)!=0 && value!=current {return None;}
        }
        if seen&members!=members{return None;}
        found=true;
    }
    found.then_some(members)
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
    // tier is assigned after discovering the other policies, not part of
    // the pinned policy itself. Compare the sorted OPP sets, not whitespace.
    fn same_domain(&self, q:&Policy) -> bool {
        self.id==q.id && self.members==q.members && self.hw_min==q.hw_min && self.hw_max==q.hw_max
            && self.frequencies==q.frequencies && self.boost==q.boost
    }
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

    /// Veto-only checkpoint. Never supplies values or permission to the writer.
    pub fn cpu_bounds_match(&self,id:u32,lo:i64,hi:i64)->bool {
        if id>=16 || lo<=0 || hi<=lo || hi>MAX {return false;}
        let Ok(d)=self.root.reader(&dir(id)) else{return false;};
        d.number("scaling_min_freq").ok()==Some(lo) && d.number("scaling_max_freq").ok()==Some(hi)
    }

    /// Optional AI floor input only. Not a substitute for the writer's fresh floor check.
    pub fn cpu_min(&self, id: u32) -> Option<i64> {
        if id >= 16 { return None; }
        self.root.number(&format!("{}/scaling_min_freq", dir(id))).ok()
            .filter(|v| (1..=MAX).contains(v))
    }

    /// Scheduling hint only; no journal, no ownership and no write.
    pub fn cpu_max_at_peak(&self,p:&Policy)->bool {
        if p.id>=16 || p.hw_max<=0 || p.frequencies.is_empty() || self.journal.get(&max_path(p.id)).is_some() {return false;}
        let Ok(d)=self.root.reader(&dir(p.id)) else {return false;};
        d.number("cpuinfo_max_freq").ok()==Some(p.hw_max) && d.number("scaling_max_freq").ok()==Some(p.hw_max)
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

/// Per-patrol negative hint. No raw dump, request id, owner, baseline or
/// successful sample is retained. A hint may only refuse a *different* axis.
#[derive(Default)]
pub(crate) struct DeniedSiblings { enabled:bool, at:i64, mask:u16 }
impl DeniedSiblings {
    pub(crate) fn begin(&mut self) { *self=Self{enabled:true,..Self::default()}; }
    fn consume(&mut self,cluster:i64,now:i64)->bool {
        if !self.enabled || self.at<=0 || !(0..=24).contains(&now.saturating_sub(self.at)) {
            self.mask=0;return false;
        }
        if !(0..16).contains(&cluster){return false;}
        let bit=1u16<<cluster;
        let deny=self.mask&bit!=0;
        self.mask &= !bit;
        deny
    }
}
#[cfg(test)]
fn fqm(text:&str,cluster:i64,current:i64,now:i64,reason:&mut &'static str)->io::Result<()> {
    fqm_scan(text,cluster,current,now,reason,None).map(|_| ())
}
fn fqm_scan(text: &str, cluster: i64, current: i64, now: i64, reason:&mut &'static str, mut hints:Option<&mut DeniedSiblings>) -> io::Result<Evidence> {
    if let Some(h)=hints.as_deref_mut(){h.mask=0;}
    *reason="fqm_format";
    let mut lines = text.split_terminator('\n');
    let first = lines.next().ok_or_else(invalid)?;
    if !text.ends_with('\n') || !first.starts_with("cnt, ")
        || first.len() > 510 || lines.next() != Some(HEADER) {
        return Err(invalid());
    }
    let mut sibling_max=[0i64;16];
    let mut request = None;
    let (mut latest, mut value, mut conflict) = (0, 0, false);
    for (n, line) in lines.enumerate() {
        if n >= 2048 || line.len() > 510 {
            return Err(invalid());
        }
        if !line.contains("store_scaling_max_freq") {
            continue;
        }
        let mut fields=line.splitn(13, ',').map(str::trim);
        let mut cols=["";13];
        for c in &mut cols {*c=fields.next().ok_or_else(invalid)?;}
        if cols[10].is_empty() || cols[11].is_empty()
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
            if let Ok(i)=usize::try_from(domain) {
                if let Some(t)=sibling_max.get_mut(i){ *t=(*t).max(stamp); }
            }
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
        else {
            // The short request number is only a change detector. A match
            // never overrides age, value, conflict, MSM, or ledger checks.
            *reason="-";
            return Ok(Evidence::Fqm { cluster, request:request.ok_or_else(invalid)?, latest });
        };
    if let Some(h)=hints.filter(|h|h.enabled && *reason=="fqm_expired") {
        h.at=now;
        h.mask=0;
        for (i,stamp) in sibling_max.into_iter().enumerate(){
            if stamp>0 && now.saturating_sub(stamp)>60_000 { h.mask|=1<<i; }
        }
    }
    Err(invalid())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Evidence {
    Ring { cluster:i64, request:i64, latest:i64, pid:i64 },
    Unmonitored,
    Regular,
    Fqm { cluster:i64, request:i64, latest:i64 },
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
struct Denial<'a> { old:Option<Expired>, key:Expired, slot:&'a mut Option<Expired>, siblings:&'a mut DeniedSiblings }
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
    let votes=msm.as_deref();
    if let Some(text) = votes {
        let ok=msm_allows(text,p,current,gate);
        if *gate=="msm_vote" { *veto=Some(text.to_owned()); }
        ok?;
    }
    if !monitor {
        return Ok(Evidence::Unmonitored);
    }
    *gate="fqm_config";
    // One pinned monitor directory per evidence pass. A new pass (including
    // the final submit check) never inherits any descriptor or response.
    let monitor_dir=root.reader(FQM)?;
    match monitor_dir.text("fqm_enable",31)?.trim_end() {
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
        "enabled=1" if monitor_dir.number("fqm_dump_enable")? == 1 => {
            *gate="fqm_cluster";
            let mut cluster = None;
            let cpu_dir=root.reader(BASE)?;
            for cpu in 0..16 {
                if mask & (1 << cpu) != 0 {
                    let c = cpu_dir.child(&format!("cpu{cpu}"))?.child("topology")?.number("cluster_id")?;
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
                // Reuse only a veto for a recently verified, identical negative
                // key. A changed goal/node, new cluster or first visit reads live.
                if prior.is_some() && t.siblings.consume(cluster,t.key.last) {
                    *t.slot=prior;*gate="fqm_deferred";return Err(invalid());
                }
                if let Some(old)=prior.filter(|old|old.defer(t.key.last)) {
                    *t.slot=Some(old); *gate="fqm_deferred"; return Err(invalid());
                }
            }
            *gate="fqm_dump";
            let text = monitor_dir.text("fqm_dump", 2050 * 511)?;
            *gate="fqm_proof";
            let failure=match fqm_scan(&text,cluster,current,now_ms(),gate,denied.as_mut().map(|d|&mut *d.siblings)) {
                Ok(proof)=>return Ok(proof), Err(err)=>err,
            };
            if *gate=="fqm_expired" {
                // For normal, lit downward control only. A fresh active-request
                // dump must independently corroborate the visible base. Never
                // infer ownership, or use this path during park or a trial.
                if !off && votes.is_some_and(|s| ring::covered(s,p,current))
                    && root.number(&format!("{d}/cpuinfo_max_freq")).ok()==Some(p.hw_max)
                    {
                    if let Some(active)=ring::live(&text,p,cluster,current,now_ms()) {
                    *gate="-";return Ok(active);
                    }
                }
                if let Some(mut t)=denied {
                    if let Some(old)=prior { t.key.first=old.first;t.key.n=old.n.saturating_add(1); }
                    *t.slot=Some(t.key);
                }
            }
            Err(failure)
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
        self.checked_ceiling(id,target_khz,park,half_step,extra,None,None)
    }

    /// A short trial cannot acquire a new vote. Check the live baseline and
    /// exact adjacent non-boost OPP again inside the normal writer.
    pub fn try_owned_step(&mut self,id:u32,base:i64,next:i64,guard:&dyn Fn()->bool)->io::Result<Outcome> {
        if id>=16 || base<=next || next<=0 {return Err(invalid());}
        self.checked_ceiling(id,next,false,false,None,Some((base,guard,90)),None)
    }

    /// Explicit short-lease writer. Keep the existing 90% contract for all
    /// other callers. Bind the exception to the exact selected cluster.
    pub fn dynamic_step(&mut self, selected:&Policy,base:i64,next:i64,guard:&dyn Fn()->bool)->io::Result<Outcome>{
        if selected.id>=16 || base<=next || next<=0 || base>MAX || self.context.is_none() || self.screen_off || !guard(){
            return Ok(Outcome::new(Status::Rejected,next,None));
        }
        self.checked_ceiling(selected.id,next,false,false,None,Some((base,guard,86)),Some((selected,guard)))
    }
    /// Bind the normal proposal to its exact frequency domain. Recheck the
    /// coordinator lease after journaling and immediately before fd validation.
    pub fn foreground_patrol(&mut self, expected:&Policy, target:i64, half:bool, extra:Option<i64>,
                             permit:&dyn Fn()->bool)->io::Result<Outcome> {
        if expected.id>=16 || self.context.is_none() || self.screen_off || !permit(){return Err(invalid());}
        self.checked_ceiling(expected.id,target,false,half,extra,None,Some((expected,permit)))
    }
    #[allow(clippy::too_many_arguments)]
    fn checked_ceiling(&mut self,id:u32,target_khz:i64,park:bool,half_step:bool,extra:Option<i64>,
        trial: Option<(i64,&dyn Fn()->bool,i64)>, expected: Option<(&Policy,&dyn Fn()->bool)>) -> io::Result<Outcome> {
        let path = max_path(id);
        let index = id as usize;
        // Consume the earlier observation even on I/O failure. Only a new
        // fully qualified observation can arm the next attempt.
        let mut earlier=self.samples[index].take();
        let candidate_policy=self.confirming[index].take();
        let last_expired=self.expired[index].take();
        self.vote_nodes[index]=None;
        self.cpu_gate[index]="-";
        self.observed_max[index]=None;
        let initial=self.root.reader(&dir(id));
        let node=match initial.as_ref().ok().and_then(|d|d.identified("scaling_max_freq").ok()) {
            Some((_,Some(n))) if (1..=MAX).contains(&n.raw) => n,
            _ => {
                self.tracks[index].interrupt();
                self.samples[index] = None;
                return Ok(Outcome::new(Status::Unconfirmed, 0, None));
            }
        };
        // Max + OPP/mask are from one pinned directory in this probe. The
        // separate writer still reopens the path and rechecks node + policy.
        let root_dir=initial?;
        let p=read_policy(&root_dir,id).inspect_err(|_|self.tracks[index].interrupt())?;
        if expected.is_some_and(|(plan,_)|!p.same_domain(plan)) {
            self.tracks[index].interrupt();
            self.cpu_gate[index]="topology";
            return Ok(Outcome::new(Status::Rejected,0,Some(node.raw)));
        }
        let same_table=candidate_policy.as_ref().is_some_and(|old|old.same_domain(&p));
        let base = p.snap(target_khz).unwrap_or(0);
        if !self.can_apply()? {
            self.tracks[index].interrupt();
            self.samples[index] = None;
            self.cpu_gate[index]="handoff";
            return Ok(Outcome::new(Status::Pending, base, Some(node.raw)));
        }
        let foreground=self.context.is_some() && !self.screen_off;
        let old=self.journal.get(&path);
        let late=old.is_some_and(|r|r.awaiting_readback(node) && now_ms()>=r.until);
        let foreign=old.is_some_and(|r|r.id!=node.id || (r.wanted!=node.raw && !r.awaiting_readback(node)));
        let owner = self.sync(&path, node)?;
        // A changed effective value invalidates the old ownership in sync().
        // Re-evaluate that very sample against the ordinary cap. Unconfirmed
        // submissions and replacement inodes never authorize a new request.
        let owned=matches!(owner,super::Ownership::Confirmed);
        let mut changed=foreign;
        if foreground {
            self.observed_max[index]=Some(node.raw);
            if matches!(owner,super::Ownership::Pending) {
                self.tracks[index].interrupt();
                self.cpu_gate[index]=if late {"readback_late"} else {"ownership"};
                return Ok(Outcome::new(Status::Pending,base,Some(node.raw)));
            }
            let (guard,edge)=self.tracks[index].observe(node,&p,owned);
            changed |= edge;
            if guard || (changed && (park || trial.is_some())) {
                self.cpu_gate[index]="cpu_external";
                let status=match node.raw.cmp(&base){
                    std::cmp::Ordering::Less=>Status::Lower,
                    std::cmp::Ordering::Equal=>Status::Matched,
                    std::cmp::Ordering::Greater=>Status::Pending,
                };
                return Ok(Outcome::new(status,base,Some(node.raw)));
            }
        }
        if base == 0 || target_khz > MAX {
            self.samples[index] = None;
            return Ok(Outcome::new(Status::Floor, base, Some(node.raw)));
        }
        // A stale plan must not become an accidental extra step below its target.
        if half_step && base != target_khz {
            self.samples[index] = None;
            return Ok(Outcome::new(Status::Unconfirmed, 0, Some(node.raw)));
        }
        if let Some((normal,guard,percent))=trial {
            if !owned || node.raw!=normal || !self.settled(&path,node) || base!=target_khz
                || !p.frequencies.contains(&normal) || p.snap(normal-1)!=Some(base)
                || base*100<normal*percent || p.boost.contains(&normal) || p.boost.contains(&base) || !guard(){
                return Ok(Outcome::new(Status::Rejected,base,Some(node.raw)));
            }
        }
        self.observed_max[id as usize]=Some(node.raw);
        let goal = plan::select(&p, node.raw, base, half_step,
                                extra.filter(|_| owned && base == target_khz));
        let result = |s| Ok(Outcome::new(s, goal, Some(node.raw)));
        if foreground && !owned && node.raw<=goal {
            // Equality supplied by another owner is not a license to restore.
            self.cpu_gate[index]=if node.raw<goal {"system_lower"} else {"system_equal"};
        }
        if node.raw <= goal || matches!(owner, super::Ownership::Pending) {
            self.samples[index] = None;
            return result(if node.raw < goal { Status::Lower }
                else if matches!(owner, super::Ownership::Pending) { self.cpu_gate[index]=if late {"readback_late"} else {"ownership"}; Status::Pending }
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
        // Only ordinary, confirmed foreground control gets the direct path.
        // A non-OPP ceiling still requires the legacy proof; do not invent a
        // restoration value from a boost vote or a rounded intermediate value.
        let normal=foreground && !park && trial.is_none() && extra.is_none() && self.journal.boot.is_some()
            && p.frequencies.contains(&node.raw) && !p.boost.contains(&node.raw);
        let direct=normal && matches!(owner,super::Ownership::New);
        if foreground && !park && (p.boost.contains(&goal) || root_dir.text("related_cpus",1023)
            .and_then(|s|members(&s)).ok()!=Some(p.members)) {
            self.cpu_gate[index]="topology";
            return result(Status::Rejected);
        }
        let proof = if !direct && matches!(owner, super::Ownership::New) && node.raw != p.hw_max {
            let mut why="-";
            let mut veto=None;
            let denial=(!off && !park && extra.is_none()).then_some(Denial{
                old:last_expired.filter(|_|same_table), key:Expired{node,members:p.members,goal,cluster:-1,first:now,last:now,n:1},slot:&mut self.expired[index],siblings:&mut self.denied_siblings});
            let Ok(proof) = evidence(&self.root, &p, node.raw, off, &mut why, &mut veto,denial) else {
                if why=="fqm_deferred" {self.fqm_deferred=self.fqm_deferred.saturating_add(1);}
                // An expired observation and an affirmative first sample are
                // mutually exclusive. Keep the pinned table for either, never
                // use it as a substitute for a live submission-time read.
                if self.expired[index].is_some(){self.confirming[index]=Some(p);}
                self.cpu_gate[index]=why;
                self.vote_nodes[index]=veto.map(|text|(node,text));
                self.samples[index] = None;
                return result(Status::Pending);
            };
            if matches!(proof,Evidence::Ring{..}) && (park || trial.is_some() || extra.is_some() || off || self.journal.boot.is_none()) {
                self.cpu_gate[index]="fqm_expired"; return result(Status::Pending);
            }
            if !same_table { earlier=None; }
            let sample = Sample { since: now, id: node.id, value: node.raw, evidence: proof, goal, mask: p.members };
            if !stable(&mut earlier, sample, now) {
                self.samples[index]=earlier;
                self.confirming[index]=Some(p);
                self.cpu_gate[index]="stabilizing";
                return result(Status::Pending);
            }
            Some(proof)
        } else {
            None
        };
        self.samples[index] = None;
        let root = &self.root;
        if matches!(proof,Some(Evidence::Ring{..})){self.cpu_gate[index]="live_vote";}
        let submitted = self.journal.submit(root, &path, node, goal, || {
            if foreground && !park && members(&root.text(&format!("{}/related_cpus",dir(id)),1023)?)?!=p.members {return Err(invalid());}
            if policy(root, id)? != p {
                return Err(invalid());
            }
            if let Some(expected) = proof {
                if evidence(root, &p, node.raw, off, &mut "-",&mut None,None)? != expected {
                    return Err(invalid());
                }
            }
            floor(root, &p, node, base, goal, park)?;
            if trial.is_some_and(|(_,permit,_)|!permit()) || (trial.is_none() && expected.is_some_and(|(_,permit)|!permit())) {return Err(invalid());}
            Ok(())
        })?;
        let out=self.outcome(&path, node, goal, submitted, Some)?;
        if foreground && submitted {
            self.tracks[index].written(node,&p,out.actual);
            self.cpu_gate[index]=match out.status {
                Status::Applied if direct && changed=>"recap",
                Status::Applied if direct=>"baseline",
                Status::Lower=>"system_lower",
                Status::Pending=>"ownership",
                Status::Unconfirmed=>"readback_changed",
                _=>self.cpu_gate[index],
            };
        }
        Ok(out)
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


impl Engine {
    /// A fast *negative* decision, using this patrol's already read topology.
    /// Never establishes ownership, extends a timer, or arms a successful sample.
    /// On any mismatch leave the normal fresh probe and final submit path intact.
    pub fn deferred_patrol(&mut self, p: &Policy, goal: i64) -> Option<Outcome> {
        if self.context.is_some(){return None;}
        let i = p.id as usize;
        let old = (*self.expired.get(i)?)?;
        if !self.confirming[i].as_ref()?.same_domain(p) {
            self.expired[i]=None; self.confirming[i]=None;
            return None;
        }
        let now = now_ms();
        if self.startup || self.screen_off || now <= 0 || now < self.resume_at
            || !old.defer(now) || self.samples[i].is_some() || self.has_cpu_record(p.id)
            || old.goal != goal || old.members != p.members || p.members == 0
            || goal >= old.node.raw || old.node.raw >= p.hw_max || p.snap(goal) != Some(goal)
            || !old.node.writable() || self.journal.blocked(&self.root) { return None; }
        let d = self.root.reader(&dir(p.id)).ok()?;
        // The caller's policy is a frame-start snapshot. Re-read it from the
        // same pinned directory as Max/floor and refuse to defer if anything
        // changed, so a stale OPP table can never stand in for a live one.
        let q = read_policy(&d, p.id).ok()?;
        let n = d.identified("scaling_max_freq").ok()?.1?;
        let lo = d.number("scaling_min_freq").ok()?;
        if !q.same_domain(p) || q.snap(goal) != Some(goal) {
            self.expired[i]=None; self.confirming[i]=None;
            return None;
        }
        if n != old.node || q.hw_min <= 0 || lo < q.hw_min || lo >= goal
            || members(&d.text("related_cpus",1023).ok()?).ok()? != q.members { return None; }
        let text = match optional(self.root.text(MSM[0],1023)).ok()? {
            Some(s) => s, None => self.root.text(MSM[1],1023).ok()?,
        };
        msm_allows(&text,&q,n.raw,&mut "-").ok()?;
        let m = self.root.reader(FQM).ok()?;
        if m.text("fqm_enable",31).ok()?.trim_end() != "enabled=1" || m.number("fqm_dump_enable").ok()? != 1 {return None;}
        let cpus = self.root.reader(BASE).ok()?;
        for id in 0..16 {
            if p.members & (1 << id) != 0 && cpus.child(&format!("cpu{id}")).ok()?.child("topology").ok()?.number("cluster_id").ok()? != old.cluster {return None;}
        }
        if !old.defer(now_ms()) {return None;}
        self.cpu_gate[i]="fqm_deferred";
        self.observed_max[i]=Some(n.raw);
        self.fqm_deferred=self.fqm_deferred.saturating_add(1);
        Some(Outcome::new(Status::Pending,goal,Some(n.raw)))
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
    fn same_frame_can_only_defer_expired_siblings_once(){
        let line=|cluster,stamp|format!("7, 3, {stamp}, {cluster}, 1, 0, 42, 0, 2400000, 1, fixture, time, freq_qos_update_request<-store_scaling_max_freq<-other\n");
        let now=100_000;
        let mut h=DeniedSiblings::default();
        let stale=format!("cnt, 3\n{HEADER}\n{}{}{}",line(0,1),line(1,2),line(2,3));
        let mut why="-";
        for when in [now-1,now,now+24,now+25]{
            h.begin();assert!(fqm_scan(&stale,0,2400000,now,&mut why,Some(&mut h)).is_err());
            assert_eq!(why,"fqm_expired");assert!(!h.consume(0,now));
            assert_eq!(h.consume(1,when),(now..=now+24).contains(&when));
            assert!(!h.consume(1,when));
            h.begin();assert!(!h.consume(2,now));
        }
        h.begin();let mixed=stale.clone()+&line(1,now);
        assert!(fqm_scan(&mixed,0,2400000,now,&mut why,Some(&mut h)).is_err());
        assert!(!h.consume(1,now));assert!(h.consume(2,now));
        h.begin();assert!(fqm_scan(&mixed,1,2400000,now,&mut why,Some(&mut h)).is_ok());
        assert!(!h.consume(0,now));assert!(!h.consume(2,now));
        let truncated=stale+"Too many requests, stop printing";
        assert!(fqm_scan(&truncated,0,2400000,now,&mut why,Some(&mut h)).is_err());
        assert_eq!(why,"fqm_format");assert!(!h.consume(1,now));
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
