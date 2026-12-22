// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0
//! Readers for a trusted absolute root or a stable isolated mirror. No paths
//! are supplied by configuration. /sys/class aliases resolve under /sys.
use std::fs::{self, File, OpenOptions};
use std::io::Read;
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Component, Path, PathBuf};

pub(crate) struct Root<'a>(&'a Path);

impl<'a> Root<'a> {
    pub fn new(path: &'a Path) -> Option<Self> {
        if !path.is_absolute() || path.canonicalize().ok()? != path || !path.is_dir() {
            return None;
        }
        Some(Self(path))
    }

    fn resolve(&self, rel: &str) -> Option<PathBuf> {
        let mut parts = Path::new(rel).components();
        let top = parts.next()?.as_os_str();
        if !matches!(top.to_str()?, "sys" | "proc" | "data")
            || !parts.all(|c| matches!(c, Component::Normal(_)))
        {
            return None;
        }
        let path = self.0.join(rel);
        // Permit kernel-owned aliases in real sysfs. Fixtures may contain
        // relative aliases, but must never redirect a read to the host.
        if self.0 == Path::new("/") && rel.starts_with("sys/") {
            return Some(path);
        }
        let resolved = path.canonicalize().ok()?;
        (resolved.starts_with(self.0.join(top)) && (top == "sys" || resolved == path))
            .then_some(resolved)
    }

    fn open(&self, rel: &str) -> Option<File> {
        let file = OpenOptions::new().read(true)
            .custom_flags(libc::O_NONBLOCK | libc::O_CLOEXEC | libc::O_NOFOLLOW)
            .open(self.resolve(rel)?).ok()?;
        file.metadata().ok()?.is_file().then_some(file)
    }

    fn bounded(file: File, limit: usize) -> Option<String> {
        let mut text = String::with_capacity(limit.min(64));
        file.take(limit as u64 + 1).read_to_string(&mut text).ok()?;
        (text.len() <= limit && !text.contains('\0')).then_some(text)
    }

    pub fn read(&self, rel: &str, limit: usize) -> Option<String> {
        Self::bounded(self.open(rel)?, limit)
    }

    pub fn num(&self, rel: &str) -> Option<i64> {
        let text = self.read(rel, 63)?;
        let digits = text.trim_end();
        if !digits.bytes().all(|b| b.is_ascii_digit()) { return None; }
        digits.parse().ok()
    }

    // Optional MSM headroom input. A non-MSM system has no such vote;
    // a present but unreadable/ambiguous table is not evidence of safety.
    pub fn vendor_caps(&self) -> Option<[i64; 16]> {
        let mut limits = [0; 16];
        for path in ["sys/module/msm_performance/parameters/cpu_max_freq",
                     "sys/kernel/msm_performance/parameters/cpu_max_freq"] {
            if matches!(self.0.join(path).symlink_metadata(), Err(e) if e.kind() == std::io::ErrorKind::NotFound) {
                continue;
            }
            let text = self.read(path, 1023)?;
            let mut mask = 0_u32;
            for pair in text.split_ascii_whitespace() {
                let (cpu, vote) = pair.split_once(':')?;
                if !cpu.bytes().chain(vote.bytes()).all(|b| b.is_ascii_digit()) { return None; }
                let id = cpu.parse::<usize>().ok().filter(|&v| v < 16)?;
                if mask & (1 << id) != 0 { return None; }
                mask |= 1 << id;
                limits[id] = i64::from(vote.parse::<u32>().ok()?);
            }
            return (mask != 0).then_some(limits);
        }
        Some(limits)
    }

    pub fn adpf(&self) -> i32 {
        let read = || {
            let file = self.open("data/adb/soc_freqcap/adpf")?;
            if file.metadata().ok()?.modified().ok()?.elapsed().ok()?.as_secs() > 30 {
                return None;
            }
            Self::bounded(file, 32)?.trim_end().parse().ok().filter(|n| (0..=100).contains(n))
        };
        read().unwrap_or(-1)
    }

    pub fn policy_link(&self, cpu: usize) -> Option<usize> {
        let parent = self.resolve(&format!("sys/devices/system/cpu/cpu{cpu}"))?;
        let target = fs::read_link(parent.join("cpufreq")).ok()?;
        // Read only the name. Never follow an input-controlled link as a path.
        target.file_name()?.to_str()?.strip_prefix("policy")?.parse().ok().filter(|&n| n < 16)
    }

    pub fn zones(&self) -> Vec<u32> {
        let Some(entries) = self.resolve("sys/class/thermal").and_then(|d| fs::read_dir(d).ok())
        else { return Vec::new() };
        let mut ids: Vec<_> = entries.take(1024).filter_map(|entry| {
            let name = entry.ok()?.file_name();
            let id = name.to_str()?.strip_prefix("thermal_zone")?;
            if !id.bytes().all(|b| b.is_ascii_digit()) { return None; }
            id.parse::<u32>().ok()
        }).collect();
        ids.sort_unstable();
        ids.dedup();
        ids
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Pressure {
    pub avg: i32, // hundredths, truncated as in adapt.c
    pub total: Option<i64>,
}

impl Pressure {
    pub fn parse(text: &str) -> Option<Self> {
        let mut avg = None;
        let mut total = None;
        let line = text.lines().next()?.strip_prefix("some ")?;
        for term in line.split_ascii_whitespace() {
            if let Some(v) = term.strip_prefix("avg10=") {
                if avg.is_some() { return None; }
                let (whole, fraction) = v.split_once('.').unwrap_or((v, ""));
                if !whole.bytes().chain(fraction.bytes()).all(|b| b.is_ascii_digit()) {
                    return None;
                }
                let whole: i32 = whole.parse().ok()?;
                if whole > 100 || (whole == 100 && fraction.bytes().any(|b| b != b'0')) {
                    return None;
                }
                let mut digits = fraction.bytes().map(|b| i32::from(b - b'0'));
                avg = Some(whole * 100 + digits.next().unwrap_or(0) * 10 + digits.next().unwrap_or(0));
            }
            if let Some(v) = term.strip_prefix("total=") {
                if total.is_some() { return None; }
                if v.bytes().all(|b| b.is_ascii_digit()) { total = v.parse().ok(); }
            }
        }
        Some(Self { avg: avg?, total })
    }

    pub fn percent(self) -> i32 { (self.avg + 50) / 100 }
}

fn gpu_value(raw: &str, pair: bool, ged: bool) -> Option<i32> {
    let decimal = |s: &str| {
        if s.bytes().all(|b| b.is_ascii_digit()) { s.parse::<u64>().ok() } else { None }
    };
    if pair {
        let mut fields = raw.split_ascii_whitespace();
        let busy = decimal(fields.next()?)?;
        let total = decimal(fields.next()?)?;
        if fields.next().is_some() || total == 0 || busy > total { return None; }
        return Some((u128::from(busy) * 100 / u128::from(total)) as i32);
    }
    let percent = |s: &str| decimal(s).filter(|&v| v <= 100).map(|v| v as i32);
    if ged {
        let mut fields = raw.split_ascii_whitespace();
        if let (Some(a), Some(b), Some(c), None) = (fields.next(), fields.next(), fields.next(), fields.next()) {
            percent(b)?;
            percent(c)?;
            return percent(a);
        }
    }
    let text = raw.trim();
    percent(text.strip_suffix('%').unwrap_or(text).trim_end())
}

impl Root<'_> {
    pub fn gpu_busy(&self) -> i32 {
        for (path, pair, ged) in [
            ("sys/class/kgsl/kgsl-3d0/gpu_busy_percentage", false, false),
            ("sys/class/kgsl/kgsl-3d0/gpubusy", true, false),
            ("sys/kernel/ged/hal/gpu_utilization", false, true),
        ] {
            if let Some(text) = self.read(path, 95) {
                return gpu_value(&text, pair, ged).unwrap_or(-1);
            }
        }
        -1
    }

    pub fn load(&self) -> i32 {
        self.read("proc/loadavg", 128).and_then(|s| {
            s.split_ascii_whitespace().next()?.parse::<f64>().ok()
        }).filter(|v| v.is_finite() && *v >= 0.0)
            .map_or(-1, |v| (v * 100.0 + 0.5) as i32)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn never_mix_some_and_full() {
        let p = Pressure::parse("some avg10=5.4999 avg60=0\nfull avg10=90 total=21").unwrap();
        assert_eq!((p.avg, p.percent(), p.total), (549, 5, None));
        let p = Pressure::parse("some avg10=99.5 total=4321\nfull avg10=1 total=2").unwrap();
        assert_eq!((p.percent(), p.total), (100, Some(4321)));
        for bad in ["full avg10=0 total=1", "some avg10=100.001", "some avg10=1.2.3", "some avg10=-1"] {
            assert_eq!(Pressure::parse(bad), None);
        }
    }

    #[test]
    fn independent_kgsl_windows_and_ged() {
        assert_eq!(gpu_value(" 53 %\n", false, false), Some(53));
        assert_eq!(gpu_value("4 7", true, false), Some(57));
        assert_eq!(gpu_value("8 7", true, false), None);
        assert_eq!(gpu_value("7 0", true, false), None);
        assert_eq!(gpu_value("91 0 9", false, true), Some(91));
        assert_eq!(gpu_value("91 0 900", false, true), None);
        assert_eq!(gpu_value("45someth", false, false), None);
    }
}
