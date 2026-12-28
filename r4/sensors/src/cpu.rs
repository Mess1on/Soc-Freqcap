// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0
//! CPU demand is an average of valid per-core deltas, plus a capacity
//! weighted average only if every participant supplied a sane weight.
use crate::{read::Root, Sample};

const BASE: &str = "sys/devices/system/cpu";
const N: usize = 16;

#[derive(Clone, Copy, Default)]
struct Counter {
    total: u64,
    idle: u64,
}

impl Counter {
    fn parse(line: &str) -> Option<(usize, Self)> {
        let mut words = line.split_ascii_whitespace();
        let cpu = words.next()?.strip_prefix("cpu")?.parse::<usize>().ok()?;
        if cpu >= N { return None; }
        let mut v = Self::default();
        let mut n = 0;
        for (i, text) in words.take(8).enumerate() {
            let value = text.parse::<u64>().ok()?;
            v.total = v.total.checked_add(value)?;
            if i == 3 || i == 4 { v.idle += value; }
            n += 1;
        }
        (n >= 4 && v.total > 0).then_some((cpu, v))
    }

    fn load(self, old: Self) -> Option<i32> {
        if old.total == 0 || self.total <= old.total { return None; }
        let dt = self.total - old.total;
        let di = self.idle.checked_sub(old.idle)?;
        Some((u128::from(dt.checked_sub(di)?) * 100 / u128::from(dt)) as i32)
    }
}

pub(crate) struct Policy {
    pub id: usize,
    pub tier: usize,
    pub hw: i64,
    pub min: i64,
    members: u32,
}

fn members(text: &str) -> Option<u32> {
    let mut mask = 0;
    for part in text.split(|c: char| c == ',' || c.is_ascii_whitespace()).filter(|s| !s.is_empty()) {
        let (a, b) = part.split_once('-').unwrap_or((part, part));
        let lo = a.parse::<usize>().ok()?;
        let hi = b.parse::<usize>().ok()?;
        if lo > hi || hi >= N { return None; }
        for id in lo..=hi { mask |= 1 << id; }
    }
    Some(mask)
}

#[derive(Default)]
pub(crate) struct Cpu {
    prev: [Counter; N],
    at: Option<i64>,
    weight: [i32; N],
    retry_weights_ms: i64,
    pub policies: Vec<Policy>,
    pub clusters: usize,
    pub prime: i32,
    pub pressure: u32,
}

impl Cpu {
    pub fn discover(&mut self, root: &Root<'_>) {
        if !self.policies.is_empty() { return; }
        let mut ladder = Vec::new();
        for id in 0..N {
            let d = format!("{BASE}/cpufreq/policy{id}");
            let mut hw = root.num(&format!("{d}/cpuinfo_max_freq")).unwrap_or(0);
            if let Some(table) = root.read(&format!("{d}/scaling_available_frequencies"), 4094) {
                let mut values = table.split_ascii_whitespace().map(|v| {
                    v.parse::<i64>().ok().filter(|f| (1..=10_000_000).contains(f))
                });
                if let Some(peak) = values.try_fold(0, |m: i64, v| Some(m.max(v?))) {
                    hw = hw.max(peak);
                }
            }
            if !(1..=10_000_000).contains(&hw) { continue; }
            let min = root.num(&format!("{d}/cpuinfo_min_freq")).filter(|&f| f <= hw).unwrap_or(0);
            let mask = root.read(&format!("{d}/related_cpus"), 1024).and_then(|v| members(&v)).unwrap_or(0);
            self.policies.push(Policy { id, tier: 0, hw, min, members: mask | (1 << id) });
            ladder.push(hw);
        }
        ladder.sort_unstable();
        ladder.dedup();
        self.clusters = ladder.len();
        for p in &mut self.policies {
            let higher = ladder.iter().filter(|&&v| v > p.hw).count();
            p.tier = if higher == 0 { 0 } else if higher + 1 == self.clusters { 3 }
                else if higher == 1 && self.clusters >= 4 { 1 } else { 2 };
        }
    }

    pub fn below_half(&self, root: &Root<'_>) -> bool {
        !self.policies.is_empty() && self.policies.iter().all(|p| {
            let d = format!("{BASE}/cpufreq/policy{}", p.id);
            let max = root.num(&format!("{d}/scaling_max_freq")).unwrap_or(0);
            let cur = root.num(&format!("{d}/scaling_cur_freq")).unwrap_or(0);
            cur > 0 && max <= p.hw && cur <= max / 2
        })
    }

    pub fn sample(&mut self, root: &Root<'_>, now: i64, interval: i64, s: &mut Sample) -> i32 {
        self.pressure = 0;
        self.prime = -1;
        let Some(text) = root.read("proc/stat", 1024 * 1024) else { self.at = None; return -1 };
        let mut values = [Counter::default(); N];
        for (id, v) in text.lines().filter_map(Counter::parse) { values[id] = v; }
        let old = std::mem::replace(&mut self.prev, values);
        let Some(last) = self.at.replace(now) else { return -1 };
        if !(1..=interval.max(5) * 2000).contains(&(now - last)) { return -1; }
        if now >= self.retry_weights_ms {
            self.retry_weights_ms = now.saturating_add(60_000);
            for w in &mut self.weight { *w = (*w).max(0); }
        }
        let mut sums = [0; N];
        let mut counts = [0; N];
        let (mut weighted, mut weights, mut complete) = (0, 0, true);
        for (id, val) in values.iter().enumerate() {
            let Some(load) = val.load(old[id]) else {
                // Do not claim an all-core weighted sample on a hotplug edge.
                if val.total != 0 || old[id].total != 0 { complete = false; }
                continue;
            };
            let pol = root.policy_link(id).or_else(|| {
                self.policies.iter().find(|p| p.members & (1 << id) != 0).map(|p| p.id)
            });
            let Some(pol) = pol else { complete = false; continue };
            sums[pol] += load;
            counts[pol] += 1;
            s.peak = s.peak.max(load);
            // Candidate domains only; the policy still needs absolute demand,
            // a real stall, safe power and thermal headroom before relief.
            if load >= 65 {
                self.pressure |= 1 << pol;
            }
            if self.weight[id] == 0 {
                self.weight[id] = root.num(&format!("{BASE}/cpu{id}/cpu_capacity"))
                    .filter(|v| (1..=8192).contains(v)).map_or(-1, |v| v as i32);
            }
            let w = self.weight[id];
            if w > 0 { weighted += load * w; weights += w; } else { complete = false; }
        }
        let count: i32 = counts.iter().sum();
        if count == 0 { return -1; }
        s.cpu_busy = sums.iter().sum::<i32>() / count;
        if complete && weights > 0 { s.cpu_weighted = weighted / weights; }
        if let Some(p) = self.policies.iter().find(|p| p.tier == 0 && counts[p.id] > 0) {
            self.prime = sums[p.id] / counts[p.id];
        }
        // Kin uses capacity × busy, not frequency and not max(avg, weighted).
        // A single hot thread is handled separately by the moderate-state guard.
        if s.cpu_weighted >= 0 { s.cpu_weighted } else { s.cpu_busy }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn capacity_is_primary_and_partial_samples_revert_to_mean() {
        use std::fs;
        let dir = std::env::temp_dir().canonicalize().unwrap().join(format!("sf-capacity-{}", std::process::id()));
        fs::create_dir(&dir).unwrap();
        fs::create_dir(dir.join("proc")).unwrap();
        for id in [0, 4] {
            fs::create_dir_all(dir.join(format!("{BASE}/cpu{id}"))).unwrap();
            let policy = dir.join(format!("{BASE}/cpufreq/policy{id}"));
            fs::create_dir_all(&policy).unwrap();
            fs::write(policy.join("cpuinfo_max_freq"), if id == 0 { "2000000" } else { "3302400" }).unwrap();
        }
        fs::write(dir.join(format!("{BASE}/cpu0/cpu_capacity")), "256").unwrap();
        let root = Root::new(&dir).unwrap();
        let mut cpu = Cpu::default();
        cpu.discover(&root);
        let mut read = |n: i32, lines: &str| {
            fs::write(dir.join("proc/stat"), lines).unwrap();
            let mut s = Sample::default();
            let demand = cpu.sample(&root, i64::from(n) * 2000, 60, &mut s);
            (demand, s.cpu_busy, s.cpu_weighted)
        };
        assert_eq!(read(0, "cpu0 10 0 0 10\ncpu4 10 0 0 10"), (-1, -1, -1));
        assert_eq!(read(1, "cpu0 90 0 0 30\ncpu4 30 0 0 90"), (50, 50, -1));
        fs::write(dir.join(format!("{BASE}/cpu4/cpu_capacity")), "1024").unwrap();
        assert_eq!(read(31, "cpu0 170 0 0 50\ncpu4 50 0 0 170"), (32, 50, 32));
        assert_eq!(read(32, "cpu0 190 0 0 130\ncpu4 130 0 0 190"), (68, 50, 68));
        assert_eq!(read(33, "cpu0 210 0 0 210"), (20, 20, -1));
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn differential_excludes_iowait_offline_and_counter_reset() {
        let (_, first) = Counter::parse("cpu2 10 0 5 80 5").unwrap();
        let (_, next) = Counter::parse("cpu2 90 0 5 90 15 0 0 0 90").unwrap();
        assert_eq!(next.load(first), Some(80));
        assert_eq!(next.load(next), None);
        assert_eq!(first.load(next), None);
        assert!(Counter::parse("cpu2 4 5").is_none());
        assert_eq!(members("0-3,6 7"), Some(207));
        assert_eq!(members("0-17"), None);
    }
}
