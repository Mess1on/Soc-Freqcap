// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0
use crate::fs::{decimal, invalid, now_ms, optional, Node, Root};
use crate::{Engine, Outcome, Ownership, Row, Status};
use std::io;

mod discovery;
mod telemetry;
pub use discovery::ObservedGpu;

const LIMIT: i64 = 10_000_000_000;
const MHZ: i64 = 1_000_000;
const PWR: &str = "/sys/class/kgsl/kgsl-3d0/max_pwrlevel";
const GED: &str = "/sys/kernel/ged/hal/custom_upbound_gpu_freq";
const OLD: &str = "/proc/gpufreq/gpufreq_opp_dump";
const OPP: &str = "/proc/gpufreqv2/stack_working_opp_table";
const MTK: &str = "/proc/gpufreqv2/limit_table";
const MIN: &str = "/sys/kernel/gpu/gpu_min_clock";
const KGSL: &[&str] = &[
    "/sys/class/devfreq/3d00000.qcom,kgsl-3d0/max_freq",
    "/sys/class/devfreq/5000000.qcom,kgsl-3d0/max_freq",
    "/sys/class/devfreq/2c00000.qcom,kgsl-3d0/max_freq",
    "/sys/class/kgsl/kgsl-3d0/devfreq/max_freq",
    "/sys/class/kgsl/kgsl-3d0/max_gpuclk",
    "/sys/class/kgsl/kgsl-3d0/max_clock_mhz",
];
const MALI: &[&str] = &[
    "/sys/class/devfreq/13000000.mali/max_freq",
    "/sys/class/devfreq/48000000.mali/max_freq",
    "/sys/class/devfreq/mtk-mali/max_freq",
    "/sys/class/devfreq/mali0/max_freq",
    "/sys/class/devfreq/gpufreq/max_freq",
    "/sys/class/misc/mali0/device/devfreq/max_freq",
    "/sys/devices/platform/soc/13000000.mali/devfreq/max_freq",
    "/sys/devices/platform/13000000.mali/devfreq/max_freq",
];
const CLOCK: &str = "/sys/kernel/gpu/gpu_max_clock";
const TABLES: &[&str] = &[
    "/sys/class/kgsl/kgsl-3d0/gpu_available_frequencies",
    "/sys/class/kgsl/kgsl-3d0/devfreq/available_frequencies",
    "/sys/class/devfreq/3d00000.qcom,kgsl-3d0/available_frequencies",
    "/sys/class/devfreq/5000000.qcom,kgsl-3d0/available_frequencies",
    "/sys/class/kgsl/kgsl-3d0/freq_table_mhz",
    "/sys/class/devfreq/3d00000.qcom,kgsl-3d0/freq_table_mhz",
    "/sys/class/devfreq/5000000.qcom,kgsl-3d0/freq_table_mhz",
    "/sys/class/devfreq/2c00000.qcom,kgsl-3d0/available_frequencies",
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GpuAxis {
    Hz,
    Mhz,
    PwrLevel,
    Ged,
    /// Read-only. This command ABI requires supplying a floor as well.
    MtkV2,
}

fn axis(path: &str) -> GpuAxis {
    match path {
        PWR => GpuAxis::PwrLevel,
        GED => GpuAxis::Ged,
        MTK => GpuAxis::MtkV2,
        CLOCK | "/sys/class/kgsl/kgsl-3d0/max_clock_mhz" => GpuAxis::Mhz,
        _ => GpuAxis::Hz,
    }
}

pub(crate) fn allowed(path: &str) -> bool {
    matches!(path, PWR | GED | CLOCK) || KGSL.contains(&path) || MALI.contains(&path)
}

/// Reversed index ordering; raw zero is unlimited for clocks, peak for PWR.
pub(crate) fn down(path: &str, current: i64, want: i64) -> bool {
    if !allowed(path) || current < 0 {
        return false;
    }
    match axis(path) {
        GpuAxis::PwrLevel | GpuAxis::Ged => want > current && want <= i64::from(i32::MAX),
        GpuAxis::MtkV2 => false,
        a => {
            let max = if a == GpuAxis::Mhz { LIMIT / MHZ } else { LIMIT };
            current <= max && (1..=max).contains(&want) && (current == 0 || want < current)
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GpuSnapshot {
    pub path: &'static str,
    pub axis: GpuAxis,
    pub hw_min: i64,
    pub hw_max: i64,
    /// Descending Hz, indices alongside (GED may have gaps).
    pub frequencies: Vec<i64>,
    pub indices: Vec<i64>,
    pub raw: i64,
    pub min_hz: Option<i64>,
    /// Selected limit axis, not an instantaneous clock or combined QoS vote.
    pub max_hz: Option<i64>,
}

pub struct GpuUi {
    pub gpu:GpuSnapshot,
    pub limit_hz:Option<i64>,
    pub current_hz:Option<i64>,
    pub hint:Option<String>,
    pub asleep:bool,
    pub inactive:bool,
}

impl GpuSnapshot {
    pub fn snap(&self, target_hz: i64) -> Option<i64> {
        self.frequencies.iter().copied().find(|&f| f <= target_hz)
    }

    fn decode(&self, v: i64) -> Option<i64> {
        self.decode_axis(self.axis, v)
    }

    fn decode_axis(&self, axis: GpuAxis, v: i64) -> Option<i64> {
        match axis {
            GpuAxis::Hz | GpuAxis::Mhz if v == 0 => Some(self.hw_max),
            GpuAxis::Hz => (1..=LIMIT).contains(&v).then_some(v),
            GpuAxis::Mhz => v.checked_mul(MHZ).filter(|n| (1..=LIMIT).contains(n)),
            _ => self.indices.iter().position(|&i| i == v).map(|i| self.frequencies[i]),
        }
    }

    fn encode(&self, hz: i64) -> Option<i64> {
        match self.axis {
            GpuAxis::Hz => Some(hz),
            GpuAxis::Mhz => (hz % MHZ == 0).then_some(hz / MHZ),
            _ => self.frequencies.iter().position(|&f| f == hz).map(|i| self.indices[i]),
        }
    }
}

fn clocks(text: &str, mhz: bool) -> io::Result<Vec<i64>> {
    let mut values = Vec::new();
    for v in text.split(|c: char| c == ',' || c.is_ascii_whitespace()).filter(|s| !s.is_empty()) {
        let n = decimal(v)?;
        if !(1..=LIMIT).contains(&n) || values.len() == 64 {
            return Err(invalid());
        }
        values.push(n);
    }
    values.sort_unstable_by(|a, b| b.cmp(a));
    let peak = *values.first().ok_or_else(invalid)?;
    if mhz || peak < 10_000 {
        if peak > LIMIT / MHZ {
            return Err(invalid());
        }
        for value in &mut values {
            *value *= MHZ;
        }
    } else if values.last().is_some_and(|&v| v < 10_000) {
        return Err(invalid());
    }
    if values.windows(2).any(|w| w[0] == w[1]) {
        return Err(invalid());
    }
    Ok(values)
}

fn mtk_table(text: &str, old: bool) -> io::Result<(Vec<i64>, Vec<i64>)> {
    let mut pairs = Vec::new();
    for line in text.lines().filter(|line| line.contains("freq")) {
        let (_, rest) = line.split_once('[').ok_or_else(invalid)?;
        let (id, rest) = rest.split_once(']').ok_or_else(invalid)?;
        let index = decimal(id.trim())?;
        let (_, freq) = rest.split_once("freq").ok_or_else(invalid)?;
        let value = freq.trim_start().strip_prefix(if old { '=' } else { ':' }).ok_or_else(invalid)?;
        let mut hz = decimal(value.split(',').next().ok_or_else(invalid)?.trim())?;
        if hz < 10_000_000 {
            hz *= 1000;
        }
        if !(1..=LIMIT).contains(&hz) || index > i64::from(i32::MAX) || pairs.len() == 64 {
            return Err(invalid());
        }
        pairs.push((hz, index));
    }
    pairs.sort_unstable_by(|a, b| b.cmp(a));
    if pairs.is_empty() || pairs.windows(2).any(|w| w[0].0 == w[1].0 || w[0].1 >= w[1].1) {
        return Err(invalid());
    }
    Ok(pairs.into_iter().unzip())
}

fn mtk_row(text: &str) -> io::Result<(i64, i64)> {
    let mut row = None;
    for line in text.lines() {
        let t: Vec<_> = line.split_ascii_whitespace().collect();
        if t.first().and_then(|s| s.parse::<i32>().ok()) != Some(1) {
            continue;
        }
        if row.is_some() || t.len() < 7 {
            return Err(invalid());
        }
        for i in [2, 5, 6] {
            t[i].parse::<i32>().map_err(|_| invalid())?;
        }
        row = Some((t[3].parse().map_err(|_| invalid())?, t[4].parse().map_err(|_| invalid())?));
    }
    row.ok_or_else(invalid)
}

/// Newer gpufreqv2 kernels print one combined ceiling in the same `limit_table`
/// we read (`current_ceiling: <opp index>`). It is the driver's own statement
/// of the cap it enforces now; a single request layer can be unset while that
/// combined ceiling is still active, so it is the only per-frame evidence of
/// the effective limit on those kernels.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Ceiling {
    /// This kernel prints no combined ceiling line at all.
    Absent,
    /// The line exists but is not one usable OPP index.
    Unusable,
    Index(i64),
}

fn mtk_ceiling(text: &str) -> Ceiling {
    let mut found = None;
    for line in text.lines() {
        let lower = line.to_ascii_lowercase();
        let Some(rest) = lower.trim_matches([' ', '\t']).strip_prefix("current") else { continue };
        if !rest.starts_with([' ', '_']) {
            continue;
        }
        let Some(rest) = rest.trim_start_matches([' ', '_']).strip_prefix("ceiling") else {
            continue;
        };
        if rest.starts_with(|c: char| c.is_ascii_alphanumeric() || c == '_') {
            // A sibling key that merely shares the prefix, e.g. ceiling_enable.
            continue;
        }
        let rest = rest.trim_start_matches([' ', '\t']);
        let value = rest.strip_prefix(':').or_else(|| rest.strip_prefix('=')).unwrap_or(rest);
        let value = value.trim_matches([' ', '\t']);
        let Ok(index) = decimal(value) else { return Ceiling::Unusable };
        if index > i64::from(i32::MAX) {
            return Ceiling::Unusable;
        }
        match found {
            None => found = Some(index),
            Some(seen) if seen == index => {}
            Some(_) => return Ceiling::Unusable,
        }
    }
    found.map_or(Ceiling::Absent, Ceiling::Index)
}

fn min_clock(root: &Root, path: &str) -> io::Result<Option<i64>> {
    let read = |path: &str, mhz| -> io::Result<Option<i64>> {
        let Some(raw) = optional(root.number(path))? else { return Ok(None) };
        let hz = raw.checked_mul(if mhz { MHZ } else { 1 }).ok_or_else(invalid)?;
        if hz > LIMIT { Err(invalid()) } else { Ok(Some(hz)) }
    };
    if let Some(min) = read(MIN, true)? {
        return Ok(Some(min));
    }
    if matches!(path, CLOCK | PWR | GED) {
        return Ok(None);
    }
    read(&path.replace("max_", "min_"), axis(path) == GpuAxis::Mhz)
}

fn snapshot(
    path: &'static str, frequencies: Vec<i64>, indices: Vec<i64>, raw: i64, min_hz: Option<i64>,
) -> io::Result<GpuSnapshot> {
    let mut gpu = GpuSnapshot {
        path, axis: axis(path), hw_max: *frequencies.first().ok_or_else(invalid)?,
        hw_min: *frequencies.last().ok_or_else(invalid)?, frequencies, indices,
        raw, min_hz, max_hz: None,
    };
    gpu.max_hz = gpu.decode(raw);
    Ok(gpu)
}

fn common_table(root: &Root) -> io::Result<Option<(Vec<i64>, bool)>> {
    for path in TABLES {
        if let Some(text) = optional(root.text(path, 8191))? {
            return Ok(Some((clocks(&text, path.ends_with("_mhz"))?, true)));
        }
    }
    for path in MALI {
        let table = path.replace("max_freq", "available_frequencies");
        if let Some(text) = optional(root.text(&table, 8191))? {
            return Ok(Some((clocks(&text, false)?, false)));
        }
    }
    Ok(None)
}

/// Select a single axis only. A confirmed secondary request pins selection
/// until release. A read failure is not permission to bypass a lower cap.
struct Device {
    gpu: GpuSnapshot,
    node: Option<Node>,
    other: Option<(Node, i64)>,
}

fn probe(root: &Root, pinned: Option<&str>) -> io::Result<Option<Device>> {
    if root.exists(MTK)? && root.exists(OPP)? {
        let (freq, idx) = mtk_table(&root.text(OPP, 16383)?, false)?;
        let (raw, floor) = mtk_row(&root.text(MTK, 4095)?)?;
        let mut gpu = snapshot(MTK, freq, idx, raw, None)?;
        gpu.min_hz = gpu.decode(floor);
        return Ok(Some(Device { gpu, node: None, other: None }));
    }
    let Some((freq, kgsl)) = common_table(root)? else {
        if !root.exists(OLD)? || !root.exists(GED)? {
            return Ok(None);
        }
        let (freq, idx) = mtk_table(&root.text(OLD, 16383)?, true)?;
        let node = root.node(GED)?;
        let gpu = snapshot(GED, freq, idx, node.raw, None)?;
        return Ok(Some(Device { gpu, node: Some(node), other: None }));
    };
    let mut primary = None;
    let family = if kgsl { KGSL } else { MALI };
    for &path in family.iter() {
        if let Some(node) = optional(root.node(path))? {
            primary = Some((path, node));
            break;
        }
    }
    let clock = optional(root.node(CLOCK))?;
    if primary.is_none() {
        if let Some(node) = clock {
            primary = Some((CLOCK, node));
        }
    }
    let secondary = if kgsl { optional(root.node(PWR))? } else { None };
    let primary_usable = primary.is_some_and(|(_, n)| n.writable());
    let secondary_usable = secondary.is_some_and(|n| n.writable());
    let use_pwr = secondary.is_some() && (pinned == Some(PWR)
        || primary.is_none() || (pinned.is_none() && !primary_usable));
    // KGSL's max_gpuclk / max_pwrlevel are read-only on some vendor kernels,
    // while the legacy max_clock node remains writable and drives max_gpuclk.
    // Only use that fallback when the preferred writable KGSL axes are absent.
    let use_clock = pinned == Some(CLOCK)
        || (pinned.is_none() && clock.is_some_and(|n| n.writable())
            && !primary_usable && !secondary_usable);
    let (path, node, other) = if use_clock {
        let other = primary.filter(|(path, _)| *path != CLOCK)
            .or_else(|| secondary.map(|n| (PWR, n)));
        (CLOCK, clock.ok_or_else(invalid)?, other)
    } else if use_pwr {
        (PWR, secondary.ok_or_else(invalid)?, primary)
    } else if let Some((path, node)) = primary {
        (path, node, secondary.map(|n| (PWR, n)))
    } else {
        return Ok(None);
    };
    let min_path = if path == PWR { primary.map_or(PWR, |(path, _)| path) } else { path };
    let min = min_clock(root, min_path)?;
    let indices = (0..freq.len() as i64).collect();
    let gpu = snapshot(path, freq, indices, node.raw, min)?;
    let other = if let Some((other_path, n)) = other {
        Some((n, gpu.decode_axis(axis(other_path), n.raw).ok_or_else(invalid)?))
    } else {
        None
    };
    Ok(Some(Device { gpu, node: Some(node), other }))
}

fn floor(gpu: &GpuSnapshot, target: i64) -> bool {
    match gpu.min_hz {
        Some(lo) => lo <= gpu.hw_min || target > lo,
        None => true,
    }
}

pub(crate) fn release_check(root: &Root, row: &Row, node: Node) -> io::Result<()> {
    let device = probe(root, Some(&row.path))?.ok_or_else(invalid)?;
    let g = device.gpu;
    let target = g.decode(row.before).ok_or_else(invalid)?;
    let current = g.max_hz.ok_or_else(invalid)?;
    if g.path != row.path || device.node != Some(node) || !floor(&g, target)
        || device.other.is_some_and(|(_, hz)| hz < current)
        || (row.before != 0 && target <= current) || g.snap(current) != Some(current) {
        return Err(invalid());
    }
    Ok(())
}

impl Engine {
    fn probe_gpu(&self) -> io::Result<Option<Device>> {
        let mut owned = self.journal.rows.iter().filter(|r| !r.cpu && !r.obsolete());
        let pinned = owned.next().map(|r| r.path.as_str());
        if owned.next().is_some() {
            return Err(invalid());
        }
        let device = probe(&self.root, pinned)?;
        if let (Some(pinned), Some(device)) = (pinned, &device) {
            if pinned != device.gpu.path {
                return Err(invalid());
            }
        }
        Ok(device)
    }

    /// Bind the displayed control-layer value to the very node already read.
    pub fn measured_gpu(&self) -> io::Result<Option<(GpuSnapshot,bool)>> {
        Ok(self.probe_gpu()?.map(|d| {
            let held=d.node.is_some_and(|n|self.settled(d.gpu.path,n));
            (d.gpu,held)
        }))
    }

    pub fn gpu(&self) -> io::Result<Option<GpuSnapshot>> {
        Ok(self.probe_gpu()?.map(|d| d.gpu))
    }

    /// Diagnostics only. Never substitute the selected ceiling for Cur.
    pub fn gpu_cur_hz(&self, g: &GpuSnapshot) -> Option<i64> {
        let current = g.path.strip_suffix("/max_freq").and_then(|dir| {
            self.root.number(&format!("{dir}/cur_freq")).ok()
                .filter(|v| (MHZ..=g.hw_max).contains(v))
        });
        current.or_else(|| {
            if g.path.contains("kgsl") || (g.path == CLOCK && self.root.exists(PWR).unwrap_or(false)) {
                self.adreno_live_hz(g.hw_max)
            } else { None }
        })
    }

    /// UI only. Read both MediaTek limits from one frame. The DEBUG row is
    /// optional for display, not for probing control capability. No table or
    /// index guess, and no competing fallback when a combined line is invalid.
    pub fn gpu_display(&self) -> io::Result<Option<(GpuSnapshot, Option<i64>)>> {
        Ok(self.gpu_ui("none")?.map(|v|(v.gpu,v.limit_hz)))
    }

    /// Foreground display only. Never expose PPM or a peer as an actuator.
    pub fn gpu_ui(&self,hint:&str)->io::Result<Option<GpuUi>> {
        if !self.journal.rows.iter().any(|r| !r.cpu && !r.obsolete())
            && self.root.exists(MTK)? && self.root.exists(OPP)? {
            let (freq, idx) = mtk_table(&self.root.text(OPP, 16383)?, false)?;
            let text = self.root.text(MTK, 16383)?;
            let live=self.mtk_readings(OPP,&freq,&idx,&text);
            let (raw, floor) = match mtk_row(&text) {
                Ok(row) => row,
                Err(_) if live.limit.is_some() => (-1, -1),
                Err(e) => return Err(e),
            };
            let mut gpu = snapshot(MTK, freq, idx, raw, None)?;
            gpu.min_hz = gpu.decode(floor);
            let peer=self.gpu_peer(hint,&gpu.frequencies);
            let clock=peer.as_ref().and_then(|v|v.current_hz).filter(|v|gpu.frequencies.contains(v));
            let asleep=live.asleep && clock.is_none();
            let current_hz=if live.suppress_clock {None} else {clock.or(live.current)};
            let limit_hz=if live.no_summary {peer.as_ref().and_then(|v|v.limit_hz).or(gpu.max_hz)} else {live.limit};
            return Ok(Some(GpuUi{gpu,limit_hz,current_hz,hint:peer.map(|v|v.hint),asleep,inactive:live.inactive && clock.is_none()}));
        }
        Ok(self.gpu()?.map(|gpu| {
            let mut limit_hz = gpu.max_hz.filter(|hz| (1..=gpu.hw_max).contains(hz));
            if gpu.path.contains("kgsl") || (gpu.path==CLOCK && self.root.exists(PWR).unwrap_or(false)) {
                limit_hz=self.kgsl_visible(&gpu,limit_hz);
            }
            let peer=if gpu.axis==GpuAxis::Ged {self.gpu_peer(hint,&gpu.frequencies)} else {None};
            let current_hz=if gpu.axis==GpuAxis::Ged {peer.as_ref().and_then(|v|v.current_hz)} else {self.gpu_cur_hz(&gpu)};
            GpuUi{gpu,limit_hz,current_hz,hint:peer.map(|v|v.hint),asleep:false,inactive:false}
        }))
    }

    /// Use the pinned axis and its native units. A missing floor, foreign
    /// limit, read-only backend or a changed OPP table is not permission to write.
    pub fn sleep_gpu(&mut self, expected: &GpuSnapshot, goal: i64, permit: impl Fn() -> bool) -> io::Result<Option<Outcome>> {
        if !self.screen_off || !self.owns_gpu_request() { return Ok(None); }
        let Ok(Some(device)) = self.probe_gpu() else { return Ok(None) };
        let g = &device.gpu;
        let (Some(node), Some(current), Some(min)) = (device.node, g.max_hz, g.min_hz) else { return Ok(None) };
        if !self.journal.get(g.path).is_some_and(|r| r.id == node.id && r.wanted == node.raw && r.valid() && r.until == 0)
            || device.other.is_some_and(|(_, hz)| hz < current) || g.snap(current) != Some(current) { return Ok(None); }
        if g != expected || g.snap(goal) != Some(goal) || goal >= current || goal <= min || !permit() { return Ok(None); }
        self.apply_probed(device, goal, permit).map(Some)
    }

    pub fn apply_gpu(&mut self, target_hz: i64) -> io::Result<Outcome> {
        let Some(device) = self.probe_gpu()? else {
            return Ok(Outcome::new(Status::Unsupported, 0, None));
        };
        self.apply_probed(device, target_hz, || true)
    }

    /// Plan and act on one private read. A potential write still probes both
    /// axes, table, floor and node identity again inside journal.submit().
    pub fn plan_gpu(&mut self, plan: impl FnOnce(&GpuSnapshot) -> Option<i64>) -> io::Result<Option<Outcome>> {
        let Ok(Some(device)) = self.probe_gpu() else { return Ok(None) };
        plan(&device.gpu).map(|hz| self.apply_probed(device, hz, || true)).transpose()
    }

    fn apply_probed(&mut self, device: Device, target_hz: i64, permit: impl Fn() -> bool) -> io::Result<Outcome> {
        let g = device.gpu;
        let target = g.snap(target_hz).unwrap_or(0);
        let result = |s| Ok(Outcome::new(s, target, g.max_hz));
        let Some(node) = device.node else { return result(Status::Unsupported) };
        let Some(current) = g.max_hz else { return result(Status::Unconfirmed) };
        if target == 0 || target_hz > LIMIT || !floor(&g, target) {
            return result(Status::Floor);
        }
        if !self.can_apply()? || matches!(self.sync(g.path, node)?, Ownership::Pending) {
            return result(Status::Pending);
        }
        let other = device.other.map_or(current, |(_, hz)| hz.min(current));
        let unlimited = node.raw == 0 && matches!(g.axis, GpuAxis::Hz | GpuAxis::Mhz);
        if other < target || (other == target && !unlimited) {
            self.gpu_errors = 0;
            return Ok(Outcome::new(if other == target { Status::Matched } else { Status::Lower }, target, Some(other)));
        }
        if !node.writable() {
            return result(Status::Locked);
        }
        if now_ms() < self.gpu_retry {
            return result(Status::Pending);
        }
        let raw = g.encode(target).ok_or_else(invalid)?;
        let root = &self.root;
        let submitted = self.journal.submit(root, g.path, node, raw, || {
            let check = probe(root, Some(g.path))?.ok_or_else(invalid)?;
            if check.node != Some(node) || check.gpu != g || check.other != device.other || !permit() {
                return Err(invalid());
            }
            Ok(())
        })?;
        let outcome = self.outcome(g.path, node, target, submitted, |v| g.decode(v))?;
        match outcome.status {
            Status::Applied => {
                self.gpu_errors = 0;
                self.gpu_retry = now_ms() + 150;
            }
            Status::Pending => {}
            _ => {
                self.gpu_errors = (self.gpu_errors + 1).min(4);
                self.gpu_retry = now_ms() + (140 << self.gpu_errors);
            }
        }
        Ok(outcome)
    }
}
