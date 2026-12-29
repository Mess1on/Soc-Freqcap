// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0
//! Read-only accounting for the confirmed game. No affinity or frequency writes.
use super::{cpulist, online_mask, parse_num, text, Paths};
use sf_device::Policy;
use std::{collections::BTreeMap, fs, path::Path, time::Instant};

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Layout {
    online: u64,
    pub masks: Vec<u64>,
}

impl Layout {
    pub fn read(p: &Paths, policies: &[Policy]) -> Option<Self> {
        let online = online_mask(p)?;
        let mut seen = 0;
        let mut masks = Vec::new();
        for policy in policies {
            let dir = p.cpus().join(format!("cpufreq/policy{}", policy.id));
            let bytes = text(&dir.join("related_cpus"), 1024)
                .or_else(|_| text(&dir.join("affected_cpus"), 1024)).ok()?;
            let members = cpulist(&bytes)?;
            if members & seen != 0 || members & online == 0 { return None; }
            masks.push(members);
            seen |= members;
        }
        (seen & online == online && masks.len() <= 16).then_some(Self { online, masks })
    }

    fn unique(&self, allowed: u64) -> Option<usize> {
        let active = self.online & allowed;
        self.masks.iter().position(|m| active != 0 && active & !m == 0)
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct Identity { start: u64, critical: bool }

fn identity(dir: &Path, tid: i32, main: bool) -> Option<Identity> {
    let raw = text(&dir.join("stat"), 4096).ok()?;
    let left = raw.iter().position(|&v| v == b'(')?;
    let right = raw.iter().rposition(|&v| v == b')')?;
    if right <= left || parse_num(raw[..left].trim_ascii())? != tid as u64 { return None; }
    let mut rest = raw[right+1..].split(|b| b.is_ascii_whitespace()).filter(|s| !s.is_empty());
    if matches!(rest.next()?, b"Z" | b"X") { return None; }
    let start = parse_num(rest.nth(18)?)?;
    let name = &raw[left+1..right];
    // Names are hints for a veto only; they never authorize a write or bind a task.
    let critical = main || matches!(name, b"RenderThread" | b"UnityMain" | b"UnityGfxDeviceW" |
        b"RHIThread" | b"VulkanSubmit" | b"GameThread" | b"UnityGfxRenderS")
        || name.starts_with(b"RenderThread-");
    (start > 0).then_some(Identity { start, critical })
}

#[derive(Clone, Copy)]
struct Task {
    id: Identity,
    counts: [u64;16],
    fixed: Option<usize>,
    queue: Option<(u64,u64)>,
}

fn sched(dir: &Path) -> Option<(u64,u64)> {
    let raw = text(&dir.join("schedstat"), 160).ok()?;
    let mut columns = raw.split(|v| v.is_ascii_whitespace()).filter(|s| !s.is_empty());
    let pair = (parse_num(columns.next()?)?, parse_num(columns.next()?)?);
    parse_num(columns.next()?)?;
    columns.next().is_none().then_some(pair)
}

fn residency(raw: &[u8], layout: &Layout, schema: &mut Vec<u32>) -> Option<[u64;16]> {
    if !raw.ends_with(b"\n") { return None; }
    let mut totals = [0u64;16];
    let mut seen = 0u32;
    let mut axis = None;
    let mut rows = 0;
    let mut pos = 0;
    let seed = schema.is_empty();
    for line in std::str::from_utf8(raw).ok()?.lines().map(str::trim) {
        let key = if let Some(cpu) = line.strip_prefix("cpu") {
            if axis.is_some() && rows == 0 { return None; }
            let cpu = cpu.parse::<u32>().ok()?;
            let bit = 1u64.checked_shl(cpu)?;
            let i = layout.masks.iter().position(|m| m & bit != 0)?;
            if seen & (1<<i) != 0 { return None; }
            seen |= 1<<i;
            axis = Some(i);
            rows = 0;
            cpu
        } else {
            let i = axis?;
            let mut cols = line.split_ascii_whitespace();
            let freq = cols.next()?.parse::<u32>().ok()?;
            let ticks = cols.next()?.parse::<u64>().ok()?;
            rows += 1;
            if rows > 256 || !(1000..=10_000_000).contains(&freq) || cols.next().is_some() {return None;}
            totals[i] = totals[i].checked_add(ticks)?;
            freq
        };
        if seed { schema.push(key); } else if schema.get(pos) != Some(&key) { return None; }
        pos += 1;
    }
    (rows > 0 && seen.count_ones() as usize == layout.masks.len() && pos == schema.len()).then_some(totals)
}

fn snapshot(dir: &Path, tid: i32, main: bool, map: &Layout, schema: &mut Vec<u32>) -> Option<Task> {
    let id = identity(dir,tid,main)?;
    let mut fixed = None;
    let mut counts = [0;16];
    let mut path = dir.join("time_in_state");
    if main && !path.try_exists().ok()? { path = dir.parent()?.parent()?.join("time_in_state"); }
    match text(&path,32768) {
        Ok(raw) => counts = residency(&raw,map,schema)?,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            // Never infer a cluster from the last CPU of a migrating task.
            let raw = text(&dir.join("status"),16384).ok()?;
            let mut rows = raw.split(|b| *b == b'\n').filter_map(|s| s.strip_prefix(b"Cpus_allowed_list:"));
            let i = map.unique(cpulist(rows.next()?)?)?;
            if rows.next().is_some() { return None; }
            fixed = Some(i);
        }
        _ => return None,
    }
    let queue = if id.critical || fixed.is_some() { sched(dir) } else { None };
    if let Some(i) = fixed { counts[i] = queue?.0; }
    (identity(dir,tid,main)? == id).then_some(Task {id,counts,fixed,queue})
}

#[derive(Clone, Copy, Default, Debug)]
pub(crate) struct Load {
    pub share: [u16;16], // per mille of this process's execution
    pub peak: [u16;16],  // largest single-thread occupancy of a domain
    pub wait: u16,       // worst queue delay of a critical task, per mille of wall time
    pub weak: bool,
}

#[derive(Default)]
pub(crate) struct Meter {
    at: i64,
    schema: Vec<u32>,
    tasks: BTreeMap<i32,Task>,
    last: Option<Load>,
}

// Replay the same budget checks even when the host deschedules a test.
#[cfg(test)]
struct ScanClock(Instant, Option<std::time::Duration>);
#[cfg(test)]
impl ScanClock {
    fn elapsed(&self) -> std::time::Duration {
        self.1.unwrap_or_else(|| self.0.elapsed())
    }
}

impl Meter {
    pub fn sample(&mut self, p:&Paths, pid:i32, start:u64, map:&Layout, at:i64) -> Result<Option<Load>, &'static str> {
        let elapsed = at.saturating_sub(self.at);
        if self.at != 0 && !(0..=1600).contains(&elapsed) { return Err("stale"); }
        if self.at != 0 && elapsed < 500 { return Ok(self.last); }
        let begin = Instant::now();
        #[cfg(test)]
        let begin = ScanClock(begin, p.scan_elapsed);
        let proc = p.root.join(format!("proc/{pid}"));
        let dir = proc.join("task");
        let leader = snapshot(&dir.join(pid.to_string()),pid,true,map,&mut self.schema).ok_or("threads")?;
        if leader.id.start != start { return Err("identity"); }
        let mut fresh = BTreeMap::from([(pid,leader)]);
        let mut seen = 1;
        for item in fs::read_dir(&dir).map_err(|_|"threads")? {
            let item = item.map_err(|_|"threads")?;
            let tid = item.file_name().to_str().and_then(|s| s.parse::<i32>().ok()).ok_or("threads")?;
            if tid == pid {continue;}
            seen += 1;
            if seen > 512 || begin.elapsed().as_millis()>24 {return Err("scan_budget");}
            let path=item.path();
            if let Some(t)=snapshot(&path,tid,false,map,&mut self.schema) {
                fresh.insert(tid,t);
            } else if path.try_exists().map_err(|_|"threads")? {
                // A live but unreadable task may be the busiest render worker.
                // Only tolerate tasks which actually exited during enumeration.
                return Err("threads");
            }
        }
        if (seen-fresh.len())*10>seen || identity(&proc,pid,true)!=Some(leader.id) {return Err("threads");}
        if self.at!=0 {
            // SAFETY: sysconf returns a scalar time base; no pointers or side effects.
            let hz=unsafe{libc::sysconf(libc::_SC_CLK_TCK)};
            if !(10..=10000).contains(&hz){return Err("threads");}
            self.last=Some(delta(&self.tasks,&fresh,elapsed as u64*1_000_000,hz as u64).ok_or("threads")?);
        }
        if begin.elapsed().as_millis()>24 {return Err("scan_budget");}
        self.at=at;
        self.tasks=fresh;
        Ok(self.last)
    }
}

fn delta(old:&BTreeMap<i32,Task>, new:&BTreeMap<i32,Task>, span:u64, hz:u64) -> Option<Load> {
    if old.iter().any(|(tid,t)| t.id.critical && new.get(tid).is_none_or(|n| n.id!=t.id || n.fixed!=t.fixed)) {
        return None;
    }
    let mut load=Load::default();
    let mut work=[0u64;16];
    let mut matched=0;
    for (tid,next) in new {
        let Some(prev)=old.get(tid).filter(|t| t.id==next.id && t.fixed==next.fixed) else {
            if next.id.critical {return None;}
            continue;
        };
        matched+=1;
        if next.id.critical {
            match (prev.queue,next.queue) {
                (Some((r,w)),Some((run,wait)))=>{
                    let ran=run.checked_sub(r)?;
                    let queued=wait.checked_sub(w)?;
                    if ran>span+50_000_000 || queued>span+50_000_000 {return None;}
                    load.wait=load.wait.max((queued*1000/span) as u16);
                }
                (None,None)=>load.weak=true,
                _=>return None,
            }
        }
        load.weak |= next.fixed.is_some();
        let mut sum=0u64;
        for (i,slot) in work.iter_mut().enumerate() {
            let diff=next.counts[i].checked_sub(prev.counts[i])?;
            let ns=if next.fixed.is_some() {diff} else {diff.checked_mul(1_000_000_000)?/hz};
            sum=sum.checked_add(ns)?;
            if sum>span+50_000_000 {return None;}
            *slot+=ns;
            load.peak[i]=load.peak[i].max((ns*1000/span) as u16);
        }
    }
    let total=work.iter().sum::<u64>();
    if total<30_000_000 || matched*10<new.len()*9 {return None;}
    for (s,n) in load.share.iter_mut().zip(work) {*s=(n*1000/total) as u16;}
    Some(load)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn sparse_domains_and_reordered_counters() {
        let map=Layout{online:0b10101,masks:vec![1,4,16]};
        assert_eq!(map.unique(5),None);
        assert_eq!(map.unique(12),Some(1));
        let mut schema=vec![];
        let a=residency(b"cpu4\n1200000 9\ncpu0\n1000000 5\ncpu2\n800000 1\n",&map,&mut schema).unwrap();
        assert_eq!(&a[..3],&[5,1,9]);
        assert!(residency(b"cpu0\n1000000 5\ncpu2\n800000 1\ncpu4\n1200000 9\n",&map,&mut schema).is_none());
    }
    #[test]
    fn critical_wait_and_reuse_are_not_idle() {
        let task=|start,run,wait| Task{id:Identity{start,critical:true},counts:[run;16],fixed:None,queue:Some((0,wait))};
        let before=BTreeMap::from([(7,task(1,0,0))]);
        let read=|t|delta(&before,&BTreeMap::from([(7,t)]),500_000_000,100);
        assert_eq!(read(task(1,1,75_000_000)).unwrap().wait,150);
        let both=BTreeMap::from([(7,task(1,0,0)),(8,task(2,0,0))]);
        let lost=BTreeMap::from([(7,task(1,1,0))]);
        assert!(delta(&both,&lost,500_000_000,100).is_none());
        assert!(delta(&lost,&before,500_000_000,100).is_none());
        assert!(read(task(2,1,0)).is_none());
        assert!(read(task(1,u64::MAX,0)).is_none());
    }
}
