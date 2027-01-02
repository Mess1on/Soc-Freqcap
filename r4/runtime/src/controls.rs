// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0
//! Optional, boot-local requests. The journal holds typed IDs, never paths
//! supplied by a config file. Never take ownership of a pre-existing setting.
use crate::{config::Config, lifecycle, read_small, Paths};
use sf_device::Policy;
use std::{
    collections::{BTreeMap, BTreeSet},
    fmt::Write as _,
    fs::{self, OpenOptions},
    io::{self, Read, Write},
    os::unix::fs::{MetadataExt, OpenOptionsExt},
    path::{Path, PathBuf},
};

mod guard;
mod boost;
const FILE: &str = "controls.saved";
const BOOST: [&str; 11] = [
    "sys/class/kgsl/kgsl-3d0/dcvs_boost",
    "sys/module/ged/parameters/boost_gpu_enable",
    "sys/module/ged/parameters/enable_gpu_boost",
    "sys/class/kgsl/kgsl-3d0/min_pwrlevel",
    "sys/class/kgsl/kgsl-3d0/default_pwrlevel",
    "sys/class/kgsl/kgsl-3d0/min_clock_mhz",
    "sys/class/kgsl/kgsl-3d0/devfreq/min_freq",
    "sys/module/ged/parameters/gpu_bottom_freq",
    "sys/kernel/ged/hal/custom_boost_gpu_freq",
    "sys/class/devfreq/gpufreq_core/min_freq",
    "sys/class/devfreq/gpufreq/min_freq",
];
const GOV: [&str; 3] = ["walt", "sugov_ext", "schedutil"];
const PARAM: [&str; 3] = ["up_rate_limit_us", "down_rate_limit_us", "hispeed_load"];
const CPUSET_GROUPS: [&str; 4] = [
    "foreground",
    "background",
    "system-background",
    "restricted",
];
const CPUSET_MASK_MAX: u32 = (1u32 << 16) - 1;
fn invalid() -> io::Error {
    io::Error::new(
        io::ErrorKind::InvalidData,
        "invalid control journal or node",
    )
}

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
enum Key {
    Boost(usize),
    Kernel(u32, usize, usize),
    Online(u32),
    Cpuset(usize),
}
impl Key {
    fn path(self, p: &Paths) -> PathBuf {
        match self {
            Self::Boost(i) => p.root.join(BOOST[i]),
            Self::Online(i) => p.cpus().join(format!("cpu{i}/online")),
            Self::Kernel(i, g, k) => p
                .cpus()
                .join(format!("cpufreq/policy{i}/{}/{}", GOV[g], PARAM[k])),
            Self::Cpuset(i) => p
                .root
                .join("dev/cpuset")
                .join(CPUSET_GROUPS.get(i).copied().unwrap_or("__invalid__"))
                .join("cpus"),
        }
    }
    fn id(self) -> usize {
        match self {
            Self::Boost(i) => i,
            Self::Online(i) => 16 + i as usize,
            Self::Kernel(i, g, k) => 32 + (i as usize * 3 + g) * 3 + k,
            Self::Cpuset(i) => 176 + i,
        }
    }
    fn decode(n: usize) -> Option<Self> {
        match n {
            0..=10 => Some(Self::Boost(n)),
            // CPU0 永不作为可离线目标；保留专用安全哨兵。
            17..=31 => Some(Self::Online((n - 16) as u32)),
            32..=175 => Some(Self::Kernel(
                ((n - 32) / 9) as u32,
                (n - 32) / 3 % 3,
                (n - 32) % 3,
            )),
            176..=179 => Some(Self::Cpuset(n - 176)),
            _ => None,
        }
    }
    fn limit(self) -> u32 {
        match self {
            Self::Boost(3|4|8)=>255,
            Self::Boost(5)=>4000,
            Self::Boost(6|9|10)=>4_000_000_000,
            Self::Boost(7)=>4_000_000,
            Self::Kernel(_, _, 2) => 100,
            Self::Kernel(..) => 20000,
            Self::Cpuset(..) => CPUSET_MASK_MAX,
            _ => 1,
        }
    }
    fn resolve(self, p: &Paths) -> io::Result<PathBuf> {
        if matches!(self, Self::Cpuset(i) if i >= CPUSET_GROUPS.len()) {
            return Err(invalid());
        }
        let path = self.path(p);
        let real = fs::canonicalize(&path)?;
        if real != path
            && !(p.root == Path::new("/") && matches!(self, Self::Boost(i) if boost::valid_path(i,&real)))
        {
            return Err(invalid());
        }
        Ok(real)
    }
    fn read(self, p: &Paths) -> io::Result<Node> {
        let path = self.resolve(p)?;
        // Bind inode and value to the same descriptor even if a driver
        // recreates the path between metadata lookup and the actual read.
        // The submit path still reopens and checks the live value separately.
        let fd = crate::open_read(&path)?;
        let m = fd.metadata()?;
        if !m.is_file() || m.nlink() != 1 || m.mode() & 0o222 == 0 {
            return Err(invalid());
        }
        let mut raw = [0u8; 513];
        let mut n = 0;
        loop {
            match (&fd).read(&mut raw[n..]) {
                Ok(0) => break,
                Ok(k) => { n += k; if n == raw.len() {return Err(invalid());} },
                Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                Err(e) => return Err(e),
            }
        }
        let raw = &raw[..n];
        let text = std::str::from_utf8(raw).map_err(|_| invalid())?;
        let value = if matches!(self, Self::Cpuset(..)) {
            mask(text).ok_or_else(invalid)?
        } else {
            // GED may append driver debug metadata below the scalar index.
            let raw=if self==Self::Boost(boost::GED){text.lines().next().ok_or_else(invalid)?}else{text};
            match raw.trim_end() {
                "Y" if matches!(self, Self::Boost(0..=2)) => 1,
                "N" if matches!(self, Self::Boost(0..=2)) => 0,
                s => s.parse::<u32>().map_err(|_| invalid())?,
            }
        };
        if value > self.limit() {
            return Err(invalid());
        }
        Ok(Node {
            dev: m.dev(),
            ino: m.ino(),
            value,
        })
    }
    fn write(self,p:&Paths,before:Node,want:u32)->io::Result<()> {
        self.submit(p,before,want,&mut false)
    }
    fn submit(self, p: &Paths, before: Node, want: u32, attempted:&mut bool) -> io::Result<()> {
        let mut f = OpenOptions::new()
            .write(true)
            .custom_flags(libc::O_NOFOLLOW | libc::O_CLOEXEC)
            .open(self.resolve(p)?)?;
        let m = f.metadata()?;
        if want > self.limit()
            || m.dev() != before.dev
            || m.ino() != before.ino
            || self.read(p)? != before
        {
            return Err(invalid());
        }
        let bytes = if matches!(self, Self::Cpuset(..)) {
            format!("{}\n", mask_text(want).ok_or_else(invalid)?)
        } else {
            format!("{want}\n")
        };
        *attempted=true;
        if f.write(bytes.as_bytes())? != bytes.len() {
            return Err(io::ErrorKind::WriteZero.into());
        }
        if p.root != Path::new("/") {
            f.set_len(bytes.len() as u64)?;
        }
        drop(f);
        if self.read(p)?
            != (Node {
                value: want,
                ..before
            })
        {
            return Err(invalid());
        }
        Ok(())
    }
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct Node {
    dev: u64,
    ino: u64,
    value: u32,
}
#[derive(Clone, Copy)]
struct Record {
    base: Node,
    want: u32,
}

pub(crate) fn mask(raw: &str) -> Option<u32> {
    let mut bits = 0;
    let raw = raw.trim();
    if raw.is_empty() {
        return None;
    }
    if raw.split(',').any(|v| v.trim().is_empty()) {
        return None;
    }
    for term in raw
        .split(|c: char| c == ',' || c.is_ascii_whitespace())
        .filter(|s| !s.is_empty())
    {
        let (a, b) = term.split_once('-').unwrap_or((term, term));
        if !a.bytes().chain(b.bytes()).all(|v| v.is_ascii_digit()) {
            return None;
        }
        let (a, b) = (a.parse::<u32>().ok()?, b.parse::<u32>().ok()?);
        if a > b || b >= 16 {
            return None;
        }
        for i in a..=b {
            if bits & (1u32 << i) != 0 {
                return None;
            }
            bits |= 1u32 << i;
        }
    }
    (bits != 0).then_some(bits)
}
fn mask_text(bits: u32) -> Option<String> {
    if bits == 0 || bits & !CPUSET_MASK_MAX != 0 {
        return None;
    }
    let mut out = String::new();
    let mut start = 0u32;
    while start < 16 {
        if bits & (1u32 << start) == 0 {
            start += 1;
            continue;
        }
        let mut end = start;
        while end + 1 < 16 && bits & (1u32 << (end + 1)) != 0 {
            end += 1;
        }
        if !out.is_empty() {
            out.push(',');
        }
        if start == end {
            let _ = write!(out, "{start}");
        } else {
            let _ = write!(out, "{start}-{end}");
        }
        start = end + 1;
    }
    Some(out)
}
fn cpu_mask(p: &Paths, name: &str) -> Option<u32> {
    let path = p.cpus().join(name);
    if path.canonicalize().ok()? != path {
        return None;
    }
    mask(std::str::from_utf8(&read_small(&path, 512).ok()?).ok()?)
}
fn peak(p: &Paths, topo: &[Policy]) -> Option<u32> {
    let mut seen = 0;
    let mut peak = 0;
    for pol in topo {
        let real = cpu_mask(p, &format!("cpufreq/policy{}/related_cpus", pol.id))?;
        if real != pol.members || seen & real != 0 {
            return None;
        }
        seen |= real;
        if pol.tier == 0 {
            peak |= real;
        }
    }
    let present = cpu_mask(p, "present")?;
    (seen == present && peak != 0 && peak & 1 == 0 && (seen & !peak).count_ones() >= 2)
        .then_some(peak)
}

fn take_layered(tiers: &[u32; 4], mut count: u32) -> u32 {
    let mut out = 0;
    for tier in (1..=3).rev() {
        for cpu in 0..16 {
            if count == 0 {
                return out;
            }
            if tiers[tier] & (1u32 << cpu) != 0 {
                out |= 1u32 << cpu;
                count -= 1;
            }
        }
    }
    out
}

fn cpuset_masks(p: &Paths, topo: &[Policy]) -> Option<[u32; 4]> {
    let present = cpu_mask(p, "present")?;
    if topo.is_empty() {
        return None;
    }
    let mut tiers = [0u32; 4];
    let mut seen = 0;
    let first_tier = topo[0].tier;
    let mut distinct = false;
    for pol in topo {
        if pol.tier > 3 || pol.members == 0 || pol.hw_max <= 0 || seen & pol.members != 0 {
            return None;
        }
        if pol.tier != first_tier {
            distinct = true;
        }
        seen |= pol.members;
        tiers[pol.tier] |= pol.members;
    }
    if !distinct || seen != present {
        return None;
    }
    let all = present;
    let mut foreground = all & !tiers[0];
    if foreground == 0 {
        foreground = all;
    }
    let low = tiers[1] | tiers[2] | tiers[3];
    if low == 0 {
        return None;
    }
    let n = all.count_ones();
    let efficient = tiers[3].count_ones();
    let (mut sys_count, mut bg_count) = (n.div_ceil(2), n.div_ceil(3));
    if sys_count < 4 {
        sys_count = 4;
    }
    if bg_count < 3 {
        bg_count = 3;
    }
    if efficient <= 4 {
        sys_count = 4;
        bg_count = 3;
    }
    sys_count = sys_count.min(low.count_ones());
    bg_count = bg_count.min(low.count_ones());
    let background = take_layered(&tiers, bg_count);
    let system_background = take_layered(&tiers, sys_count);
    if background == 0 || system_background == 0 {
        return None;
    }
    Some([foreground, background, system_background, foreground])
}

#[derive(Default)]
pub(crate) struct Controls {
    owned: BTreeMap<Key, Record>,
    // Do not fight the driver if it declined a request or changed a node.
    blocked: BTreeSet<Key>,
    peak: u32,
    boost: boost::Plan,
    boost_applied: bool,
    boost_check:i64,
    boost_blocked: bool,
    boost_skip:bool,
    boost_window:boost::Window,
    boost_now:i64,
    kernel: Vec<Key>,
    cpuset: Vec<Key>,
    cpuset_supported: bool,
    cpuset_active: bool,
    cpuset_state: &'static str,
    online: bool,
    online_retry: i64,
    /// 场景核心覆盖：0 跟随；1 在线；2 离线；3 最低频。由每轮帧设置，不持久化。
    scene_core: u8,
    /// 智能策略仅运行场景核心覆盖时，不连带开启全局 GPU Boost / 内核调优层。
    scene_only: bool,
    pub(crate) min: bool,
    gpu_state: &'static str,
    offline_state: &'static str,
    writes: u64,
}
impl Controls {
    pub(crate) fn discover(p: &Paths, topo: &[Policy]) -> Self {
        let mut s = Self::default();
        s.peak = peak(p, topo).unwrap_or(0);
        s.online = s.peak != 0 && guard::derive(p,topo)==Some(s.peak)
            && (1..16)
                .filter(|i| s.peak & (1 << i) != 0)
                .all(|i| Key::Online(i).read(p).is_ok());
        s.min = s.peak != 0
            && topo
                .iter()
                .filter(|pol| pol.tier == 0)
                .all(|pol| pol.hw_min > 0 && pol.frequencies.first() == Some(&pol.hw_min));
        s.boost=boost::discover(p);
        for i in 0..CPUSET_GROUPS.len() {
            let key = Key::Cpuset(i);
            if key.read(p).is_ok() {
                s.cpuset.push(key);
            }
        }
        s.cpuset_supported = s.cpuset.len() == CPUSET_GROUPS.len()
            && !crate::export::locked()
            && cpuset_masks(p, topo).is_some();
        if !s.cpuset_supported {
            s.cpuset.clear();
        }
        if !crate::export::locked() {
            for pol in topo {
                let name = p
                    .cpus()
                    .join(format!("cpufreq/policy{}/scaling_governor", pol.id));
                let Ok(raw) = read_small(&name, 32) else {
                    continue;
                };
                let Some(g) = GOV
                    .iter()
                    .position(|v| *v == String::from_utf8_lossy(&raw).trim())
                else {
                    continue;
                };
                for k in 0..3 {
                    let key = Key::Kernel(pol.id, g, k);
                    if key.read(p).is_ok() {
                        s.kernel.push(key);
                    }
                }
            }
        }
        s
    }
    fn save(&self, p: &Paths) -> io::Result<()> {
        if self.owned.is_empty() {
            return match fs::remove_file(p.runtime.join(FILE)) {
                Ok(()) => Ok(()),
                Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
                Err(e) => Err(e),
            };
        }
        let mut text = String::new();
        for (key, r) in &self.owned {
            let _ = writeln!(
                text,
                "{} {} {} {} {}",
                key.id(),
                r.base.dev,
                r.base.ino,
                r.base.value,
                r.want
            );
        }
        lifecycle::write_atomic(&p.runtime, FILE, text.as_bytes())
    }
    pub(crate) fn recover(p: &Paths) -> io::Result<()> {
        let path = p.runtime.join(FILE);
        let m = match path.symlink_metadata() {
            Ok(m) => m,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(()),
            Err(e) => return Err(e),
        };
        if !m.is_file()
            || m.nlink() != 1
            || m.uid() != p.runtime.metadata()?.uid()
            || m.mode() & 0o077 != 0
        {
            return Err(invalid());
        }
        let raw = read_small(&path, 8192)?;
        if !raw.ends_with(b"\n") {
            return Err(invalid());
        }
        let mut s = Self::default();
        for line in std::str::from_utf8(&raw).map_err(|_| invalid())?.lines() {
            let mut nums = line
                .split_ascii_whitespace()
                .map(|v| v.parse::<u64>().map_err(|_| invalid()));
            let mut next = || nums.next().ok_or_else(invalid)?;
            let key = Key::decode(next()? as usize).ok_or_else(invalid)?;
            let base = Node {
                dev: next()?,
                ino: next()?,
                value: next()?.try_into().map_err(|_| invalid())?,
            };
            let want = next()?.try_into().map_err(|_| invalid())?;
            if nums.next().is_some()
                || base.value > key.limit()
                || want > key.limit()
                || want == base.value
                || (matches!(key, Key::Cpuset(_)) && (want == 0 || want & !base.value != 0))
                || (matches!(key,Key::Online(_) | Key::Boost(0..=2)) && want!=0)
                || (matches!(key,Key::Boost(3|4|8)) && want<=base.value)
                || (matches!(key,Key::Boost(5..=7|9|10)) && (want==0 || want>=base.value))
                || s.owned.insert(key, Record { base, want }).is_some()
            {
                return Err(invalid());
            }
        }
        s.release(p)
    }
    fn undo(&mut self, p: &Paths, key: Key) -> io::Result<()> {
        let Some(&r) = self.owned.get(&key) else {
            return Ok(());
        };
        let node = key.read(p)?;
        if node
            == (Node {
                value: r.want,
                ..r.base
            })
        {
            if matches!(key,Key::Boost(3..=10)) && !boost::discover(p).valid(key,r.base.value,r.want){
                return Err(invalid());
            }
            key.write(p, node, r.base.value)?;
        } else if node != r.base {
            self.blocked.insert(key);
        }
        self.owned.remove(&key);
        self.save(p)
    }
    pub(crate) fn release(&mut self, p: &Paths) -> io::Result<()> {
        let mut result = Ok(());
        let keys = self.owned.keys().copied().collect::<Vec<_>>();
        // Re-online siblings in CPU number order before touching policy nodes.
        for key in keys
            .iter()
            .filter(|k| matches!(k, Key::Online(_)))
            .chain(keys.iter().rev().filter(|k| matches!(k, Key::Boost(_))))
            .chain(keys.iter().filter(|k| !matches!(k, Key::Online(_)|Key::Boost(_))))
        {
            if let Err(e) = self.undo(p, *key) {
                result = Err(e);
            }
        }
        self.boost_applied=false;
        self.boost_window.boundary();
        self.gpu_state = "off";
        self.offline_state = "off";
        self.cpuset_active = false;
        self.cpuset_state = "off";
        self.scene_core = 0;
        self.scene_only = false;
        result
    }
    fn set(
        &mut self,
        p: &Paths,
        key: Key,
        want: u32,
        permit: &impl Fn() -> bool,
    ) -> io::Result<bool> {
        if self.blocked.contains(&key) {
            return Ok(false);
        }
        if let Some(&r) = self.owned.get(&key) {
            if key.read(p).ok()
                != Some(Node {
                    value: r.want,
                    ..r.base
                })
            {
                self.blocked.insert(key);
                self.undo(p, key)?;
                return Ok(false);
            }
            if want == r.want {
                return Ok(true);
            }
            self.undo(p, key)?;
        }
        let Ok(base) = key.read(p) else {
            return Ok(false);
        };
        if matches!(key, Key::Cpuset(_)) && (want == 0 || want & !base.value != 0) {
            return Ok(false);
        }
        if want == base.value {
            return Ok(true);
        }
        if !permit() {
            return Ok(false);
        }
        self.owned.insert(key, Record { base, want });
        if let Err(e) = self.save(p) {
            self.owned.remove(&key);
            return Err(e);
        }
        if !permit() {
            // No write occurred. A coincident foreign value is never ours to undo.
            self.owned.remove(&key);
            self.save(p)?;
            self.blocked.insert(key);
            return Ok(false);
        }
        let mut attempted=false;
        if key.submit(p,base,want,&mut attempted).is_err() {
            self.blocked.insert(key);
            if attempted {self.undo(p,key)?;}
            else {self.owned.remove(&key);self.save(p)?;}
            return Ok(false);
        }
        if matches!(key, Key::Kernel(..)) {
            self.writes += 1;
        }
        Ok(true)
    }
    pub(crate) fn skip_boost(&mut self,skip:bool,now:i64){self.boost_skip=skip;self.boost_now=now;}
    pub(crate) fn set_scene_core(&mut self, mode: u8, isolated: bool) { self.scene_core = mode; self.scene_only = isolated; }
    pub(crate) fn offline(&self) -> u32 {
        self.owned.keys().fold(0, |bits, k| {
            if let Key::Online(i) = k {
                bits | (1 << i)
            } else {
                bits
            }
        })
    }
    pub(crate) fn reset_conflicts(&mut self) {
        self.blocked.clear();
        self.boost_blocked=false;
        if !self.boost_applied {self.boost_window.clear();}
        else {self.boost_window.boundary();}
    }
    /// Show the same read-only targets used by the current planner, not the
    /// old R3 inventory of potential boolean aliases.
    pub(crate) fn boost_info(p:&Paths)->String {
        let mut result=String::new();let plan=boost::discover(p);
        for &(key,want) in &plan.entries {
            let Ok(n)=key.read(p) else {continue;};
            let target=if plan.valid(key,n.value,want) {i64::from(want)} else {-1};
            let Key::Boost(i)=key else {continue;};
            let _=writeln!(result,"/{} current={} target={target} read=ok",BOOST[i],n.value);
        }
        result
    }
    pub(crate) fn has_effects(&self) -> bool {
        !self.owned.is_empty()
    }
    pub(crate) fn peak_mask(&self) -> u32 {
        self.peak
    }
    fn cpuset_wanted(&self, p: &Paths, topo: &[Policy]) -> Option<BTreeMap<Key, u32>> {
        if !self.cpuset_supported || crate::export::locked() {
            return None;
        }
        // A changed or previously blocked group pauses the whole cpuset layer;
        // do not partially reconfigure its siblings around an external writer.
        for &key in &self.cpuset {
            if self.blocked.contains(&key) {
                return None;
            }
            if let Some(record) = self.owned.get(&key) {
                if key.read(p).ok()
                    != Some(Node {
                        value: record.want,
                        ..record.base
                    })
                {
                    return None;
                }
            }
        }
        let masks = cpuset_masks(p, topo)?;
        let online = cpu_mask(p, "online")?;
        let mut wanted = BTreeMap::new();
        for &key in &self.cpuset {
            let Key::Cpuset(group) = key else {
                return None;
            };
            let current = match self.owned.get(&key) {
                Some(record) => record.base.value,
                None => key.read(p).ok()?.value,
            };
            let want = masks[group] & current & online;
            let total = (current & online).count_ones();
            let need = if group == 0 {
                total.div_ceil(2).max(2)
            } else {
                2
            };
            if want == 0 || want.count_ones() < need {
                return None;
            }
            wanted.insert(key, want);
        }
        Some(wanted)
    }
    fn cpuset_requested(c: &Config) -> bool {
        // Do not awaken a previously inert switch left in a legacy preset.
        c.opted("KERNEL_TUNE") && c.enabled("KT_CPUSET") && match c.fields.get("KERNEL_TUNE") {
            Some("3") => true,
            Some("1" | "2") => c.opted("KT_PRESETS"),
            _ => false,
        }
    }
    pub(crate) fn cpuset_change(&self, p: &Paths, c: &Config, topo: &[Policy]) -> bool {
        let requested = Self::cpuset_requested(c)
            && !self.scene_only && self.scene_core == 0
            && !c.enabled("BIG_OFFLINE")
            && self.offline() == 0;
        let plan = requested.then(|| self.cpuset_wanted(p, topo)).flatten();
        self.cpuset
            .iter()
            .any(|key| match plan.as_ref().and_then(|m| m.get(key)) {
                Some(&target) => key.read(p).is_ok_and(|node| node.value != target),
                None => self.owned.contains_key(key),
            })
    }
    /// 仅判断本帧是否可能触碰 cpuset 层，不读取任何节点；用于决定是否需先交还
    /// 线程亲和性。step() 仍完整执行写前/写后、外部接管与冲突退出检查。
    pub(crate) fn cpuset_scope(&self, c: &Config) -> bool {
        let requested = self.cpuset_supported
            && !self.cpuset.is_empty()
            && Self::cpuset_requested(c)
            && !self.scene_only
            && self.scene_core == 0
            && !c.enabled("BIG_OFFLINE")
            && self.offline() == 0;
        requested || self.owned.keys().any(|k| matches!(k, Key::Cpuset(_)))
    }
    pub(crate) fn step(
        &mut self,
        p: &Paths,
        c: &Config,
        topo: &[Policy],
        permit: impl Fn() -> bool,
    ) -> io::Result<()> {
        let wants_offline = if self.scene_core == 0 { c.enabled("BIG_OFFLINE") && !c.enabled("BIG_MIN") } else { self.scene_core == 2 };
        // A missing capacity node at boot is not a permanent denial. Only
        // probe on demand, without changing a leased mask or clearing conflicts.
        if wants_offline && !self.online && self.offline()==0 && crate::mono_ms()>=self.online_retry {
            self.online_retry=crate::mono_ms().saturating_add(5000);
            if let Some(mask)=guard::derive(p,topo).filter(|&m|peak(p,topo)==Some(m)
                && (self.peak==0 || self.peak==m) && (1..16).filter(|i|m & (1<<i)!=0)
                    .all(|i|Key::Online(i).read(p).is_ok_and(|n|n.value==1))) {
                self.peak=mask;
                self.online=true;
            }
        }
        let park = wants_offline && self.online;
        let mut wanted = BTreeMap::new();
        self.boost_tick(p,!self.boost_skip && c.enabled("GPU_BOOST_OFF"),self.boost_now,&permit)?;
        let mode = if !self.scene_only && c.opted("KERNEL_TUNE") {
            match c.fields.get("KERNEL_TUNE") {
                Some("1") => 1,
                Some("2") => 2,
                Some("3") => 3,
                _ => 0,
            }
        } else {
            0
        };
        if mode != 0 {
            for &key in &self.kernel {
                let Key::Kernel(id, g, k) = key else { continue };
                let Some(pol) = topo.iter().find(|pol| pol.id == id) else {
                    continue;
                };
                if park && pol.members & self.peak != 0 {
                    continue;
                }
                let rank = if mode == 3 {
                    topo.iter()
                        .filter(|v| v.hw_max > pol.hw_max)
                        .map(|v| v.hw_max)
                        .collect::<BTreeSet<_>>()
                        .len()
                } else {
                    0
                };
                let preset = if k != 0 || GOV[g] == "schedutil" {
                    None
                } else if mode != 2 {
                    Some(500)
                } else if g == 0 && pol.tier == 3 {
                    Some(750)
                } else {
                    Some(1000)
                };
                // 先确定是否有目标，只为实际要写入的键核验当前调速器，
                // 避免预设模式下对无目标的 k 读取无关节点。
                let custom = if mode == 3 {
                    let name = match k {
                        0 => format!("KT_UP{rank}"),
                        1 => format!("KT_DN{rank}"),
                        _ => "KT_HISPEED".to_owned(),
                    };
                    c.fields
                        .get(&name)
                        .and_then(|v| v.parse::<u32>().ok())
                        .filter(|v| *v <= key.limit())
                } else {
                    None
                };
                let Some(v) = custom.or(preset) else {
                    continue;
                };
                let dir = p.cpus().join(format!("cpufreq/policy{id}"));
                if !read_small(&dir.join("scaling_governor"), 32)
                    .is_ok_and(|s| String::from_utf8_lossy(&s).trim() == GOV[g])
                {
                    continue;
                }
                wanted.insert(key, v);
            }
        }
        // Use the same decision as the pre-affinity handback check above.
        let cpuset_requested = mode != 0 && Self::cpuset_requested(c);
        // The cpuset layer is mutually exclusive with the offline request;
        // pause it rather than compose two CPU-placement transactions.
        let cpuset_allowed = cpuset_requested && self.scene_core == 0 && !self.scene_only && !c.enabled("BIG_OFFLINE") && self.offline() == 0;
        let cpuset_candidate = cpuset_allowed
            .then(|| self.cpuset_wanted(p, topo))
            .flatten();
        self.cpuset_state = if !cpuset_requested {
            "off"
        } else if !cpuset_allowed || cpuset_candidate.is_none() {
            "blocked"
        } else {
            "pending"
        };
        if let Some(cpuset) = &cpuset_candidate {
            for (&key, &value) in cpuset {
                wanted.insert(key, value);
            }
        }
        if park {
            for id in 1..16 {
                if self.peak & (1 << id) != 0 {
                    wanted.insert(Key::Online(id), 0);
                }
            }
        }
        let stale = self
            .owned
            .keys()
            .filter(|k| !matches!(k,Key::Boost(_)) && !wanted.contains_key(k))
            .copied()
            .collect::<Vec<_>>();
        for key in stale {
            self.undo(p, key)?;
        }
        let mut cpuset_ok = cpuset_candidate.is_some();
        for (&key, &value) in &wanted {
            if matches!(key, Key::Online(_)) {
                continue;
            }
            let ok = self.set(p, key, value, &permit)?;
            if matches!(key, Key::Cpuset(_)) {
                cpuset_ok &= ok;
                if !ok {
                    self.blocked.insert(key);
                }
            }
        }
        // Do not leave a partially applied cpuset layer when one whitelisted
        // group rejected the transaction. undo() still preserves an external
        // change instead of restoring over it.
        if cpuset_requested && !cpuset_ok {
            let cpuset_keys = self.cpuset.clone();
            for key in cpuset_keys {
                self.undo(p, key)?;
            }
        }
        self.cpuset_active = cpuset_requested
            && cpuset_ok
            && self.owned.keys().any(|key| matches!(key, Key::Cpuset(_)));
        self.cpuset_state = if self.cpuset_active {
            "active"
        } else if cpuset_requested {
            "blocked"
        } else {
            "off"
        };
        self.offline_state = if wants_offline {"blocked"} else {"off"};
        if park {
            let mask = self.peak;
            let owned = self.offline();
            let safe = || {
                cpu_mask(p, "online")
                    .is_some_and(|m| m & 1 != 0 && (m & !mask).count_ones() >= 2)
            };
            // 初次接管只允许操作当前全部在线的峰值簇；平台先下线的核不归本模块。
            // 每次写前重新用节点独立复核最高域与在线集合，热插拔或拓扑漂移即停。
            let mut ok = safe()
                && (owned==mask || guard::settled(p, topo, mask, owned))
                && cpu_mask(p, "online").is_some_and(|m| (m | owned) & mask == mask);
            for &key in wanted.keys().rev().filter(|k| matches!(k, Key::Online(_))) {
                if !ok {
                    break;
                }
                // 已记账的自有离线集合在提交前重新读取，不能沿用首次判断。
                let took = self.offline();
                ok = self.set(p, key, 0, &|| {
                    permit()
                        && guard::settled(p, topo, mask, took)
                        && cpu_mask(p, "online")
                            .is_some_and(|m| m & 1 != 0 && (m & !mask).count_ones() >= 2)
                })?;
            }
            ok &= self.offline() == self.peak;
            if p.root == Path::new("/") {
                ok &= cpu_mask(p,"online").zip(cpu_mask(p,"present")).is_some_and(|(on,all)| on == all & !mask);
            }
            if !ok {
                for i in 1..16 {
                    self.undo(p, Key::Online(i))?;
                }
            }
            self.offline_state = if ok { "offline" } else { "blocked" };
        }
        Ok(())
    }
    pub(crate) fn status(&self, out: &mut String, min_state: &str) {
        let kt = self
            .owned
            .keys()
            .any(|k| matches!(k, Key::Kernel(..) | Key::Cpuset(_)));
        let _=writeln!(out,"r4_boost={}\nr4_boost_scene={}\nr4_offline={}\nr4_min={}\nr4_kernel={}\nr4_cpuset={}\nkt_cpuset_presets=1\nr4_limiter=1\nr4_dynamic=1\nr4_threads=1\nr4_fas=1",
            u8::from(!self.boost.entries.is_empty()),u8::from(!self.boost.entries.is_empty()),u8::from(self.online),u8::from(self.min),u8::from(!self.kernel.is_empty()),u8::from(self.cpuset_supported));
        let src=if self.boost.entries.is_empty(){"none"}else{self.boost.source};
        let detail=if self.gpu_state=="blocked" {"conflict"}
            else if self.gpu_state=="checking" {"settling"}
            else if self.gpu_state=="transient" {"temporary_floor"}
            else if self.gpu_state=="yielded" {"external"}
            else if self.boost_applied {
            if self.owned.keys().any(|k|matches!(k,Key::Boost(_))){"held"}else{"already_low"}
        } else {"idle"};
        let _=writeln!(out,"gbo_src={src}\ngbo_detail={detail}");
        let _=writeln!(out,"gbo={}\nr4_offline_state={}\nr4_min_state={min_state}\nkt_active={}\nkt_writes={}\nkt_cpuset_active={}\nkt_cpuset_state={}",
            if self.gpu_state.is_empty(){"off"}else{self.gpu_state},if self.offline_state.is_empty(){"off"}else{self.offline_state},u8::from(kt),self.writes,u8::from(self.cpuset_active),if self.cpuset_state.is_empty(){"off"}else{self.cpuset_state});
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        fs, io,
        os::unix::fs::DirBuilderExt,
        path::PathBuf,
        sync::atomic::{AtomicU64, Ordering},
    };

    fn fixture() -> io::Result<(Paths, PathBuf)> {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let root = std::env::temp_dir().join(format!(
            "controls-cpuset-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::DirBuilder::new()
            .mode(0o700)
            .recursive(true)
            .create(&root)?;
        let root = root.canonicalize()?;
        let paths = Paths::at(&root);
        fs::DirBuilder::new()
            .mode(0o700)
            .recursive(true)
            .create(&paths.runtime)?;
        for group in CPUSET_GROUPS {
            let dir = root.join("dev/cpuset").join(group);
            fs::DirBuilder::new()
                .mode(0o700)
                .recursive(true)
                .create(&dir)?;
            fs::write(dir.join("cpus"), "0-7\n")?;
        }
        let top = root.join("dev/cpuset").join("top-app");
        fs::DirBuilder::new()
            .mode(0o700)
            .recursive(true)
            .create(&top)?;
        fs::write(top.join("cpus"), "0-7\n")?;
        fs::DirBuilder::new()
            .mode(0o700)
            .recursive(true)
            .create(paths.cpus())?;
        fs::write(paths.cpus().join("present"), "0-7\n")?;
        fs::write(paths.cpus().join("online"), "0-7\n")?;
        Ok((paths, root))
    }

    fn policy(id: u32, members: u32, tier: usize, max: i64) -> Policy {
        Policy {
            id,
            members,
            tier,
            hw_min: 100,
            hw_max: max,
            opps: String::new(),
            frequencies: vec![100, max],
            boost: Vec::new(),
        }
    }

    fn put_gpu(p:&Paths,path:&str,val:&str)->io::Result<()> {
        let f=p.root.join(path);fs::create_dir_all(f.parent().unwrap())?;fs::write(f,val)
    }
    fn kg(p:&Paths)->io::Result<()> {
        for (name,v) in [("num_pwrlevels","3"),("gpu_available_frequencies","900000000 500000000 200000000"),
            ("devfreq/available_frequencies","200000000 500000000 900000000"),("devfreq/min_freq","500000000"),
            ("min_pwrlevel","1"),("min_clock_mhz","500"),("default_pwrlevel","0"),("thermal_pwrlevel","1"),
            ("max_gpuclk","500000000"),("dcvs_boost","1")] {
            put_gpu(p,&format!("sys/class/kgsl/kgsl-3d0/{name}"),v)?;
        } Ok(())
    }
    #[test]
    fn kgsl_levels_and_devfreq_restore_without_touching_thermal_max_or_switch()->io::Result<()> {
        let (p,root)=fixture()?;kg(&p)?;
        let mut c=Controls::discover(&p,&[]);
        assert_eq!(c.boost.source,"kgsl");
        c.step_boost(&p,true,&||true)?;
        assert_eq!(c.gpu_state,"active");
        for (i,w) in [(3,2),(4,2),(5,500),(6,200000000),(0,1)] {assert_eq!(Key::Boost(i).read(&p)?.value,w);}
        let path=p.root.join("sys/class/kgsl/kgsl-3d0");
        assert_eq!(fs::read_to_string(path.join("thermal_pwrlevel"))?,"1");
        assert_eq!(fs::read_to_string(path.join("max_gpuclk"))?,"500000000");
        drop(c);Controls::recover(&p)?;
        for (i,w) in [(3,1),(4,0),(6,500000000)] {assert_eq!(Key::Boost(i).read(&p)?.value,w);}
        fs::remove_dir_all(root)
    }
    #[test]
    fn gpu_boost_failure_rolls_back_owned_nodes_and_yields_changes()->io::Result<()> {
        let (p,root)=fixture()?;kg(&p)?;let mut c=Controls::discover(&p,&[]);
        c.step_boost(&p,true,&||true)?;fs::write(p.root.join(BOOST[3]),"0")?;
        c.step_boost(&p,true,&||true)?;
        assert!(!c.has_effects());assert_eq!(c.gpu_state,"blocked");
        for (i,w) in [(3,0),(4,0),(6,500000000)] {assert_eq!(Key::Boost(i).read(&p)?.value,w);}
        c.step_boost(&p,true,&||true)?;assert_eq!(Key::Boost(3).read(&p)?.value,0);
        fs::remove_dir_all(root)
    }
    #[test]
    fn gpu_boost_revocation_and_legacy_journal_are_safe()->io::Result<()> {
        let (p,root)=fixture()?;kg(&p)?;let mut c=Controls::discover(&p,&[]);
        let ok=||Key::Boost(3).read(&p).is_ok_and(|n|n.value==1);
        c.step_boost(&p,true,&ok)?;assert!(!c.has_effects());assert!(ok());
        assert!(c.set(&p,Key::Boost(0),0,&||true)?);drop(c);
        Controls::recover(&p)?;assert_eq!(Key::Boost(0).read(&p)?.value,1);
        for i in 0..BOOST.len(){assert_eq!(Key::decode(i),Some(Key::Boost(i)));}
        fs::remove_dir_all(root)
    }
    #[test]
    fn ged_floor_uses_index_and_khz_but_not_signed_or_clock_indices()->io::Result<()> {
        let (p,root)=fixture()?;
        let t:String=(0..63).map(|i|format!("[{i:02}] freq: {}, volt: 1\n",1820000-26000*i)).collect();
        put_gpu(&p,"proc/gpufreqv2/stack_working_opp_table",&t)?;
        put_gpu(&p,"proc/gpufreqv2/stack_signed_opp_table","[66] freq: 26000")?;
        put_gpu(&p,BOOST[7],"442000")?;put_gpu(&p,BOOST[8],"53\ncommand info\n")?;
        put_gpu(&p,BOOST[1],"1")?;
        let mut c=Controls::discover(&p,&[]);c.step_boost(&p,true,&||true)?;
        assert_eq!(c.gpu_state,"active");assert_eq!(Key::Boost(7).read(&p)?.value,208000);
        assert_eq!(Key::Boost(8).read(&p)?.value,62);assert_eq!(Key::Boost(1).read(&p)?.value,1);
        c.release(&p)?;assert_eq!(Key::Boost(7).read(&p)?.value,442000);assert_eq!(Key::Boost(8).read(&p)?.value,53);
        put_gpu(&p,"sys/kernel/ged/hal/total_gpu_freq_level_count","67")?;
        assert!(boost::discover(&p).entries.is_empty());fs::remove_dir_all(root)
    }
    #[test]
    fn devfreq_floor_precedes_ged_never_writes_max_or_foreign_floor()->io::Result<()> {
        let (p,root)=fixture()?;
        for i in [9,10]{put_gpu(&p,BOOST[i],"500000000")?;put_gpu(&p,&BOOST[i].replace("min_freq","available_frequencies"),"200000000 500000000 900000000")?;}
        let mut c=Controls::discover(&p,&[]);c.step_boost(&p,true,&||true)?;
        assert_eq!(Key::Boost(9).read(&p)?.value,200000000);assert_eq!(Key::Boost(10).read(&p)?.value,500000000);
        c.release(&p)?;assert_eq!(Key::Boost(9).read(&p)?.value,500000000);
        fs::write(p.root.join(BOOST[9]),"0")?;c.step_boost(&p,true,&||true)?;
        assert!(!c.has_effects());assert_eq!(Key::Boost(9).read(&p)?.value,0);
        fs::remove_dir_all(root)
    }

    #[test]
    fn sun_boost_pulse_never_becomes_restore_baseline()->io::Result<()> {
        let (p,root)=fixture()?;
        let kg="sys/class/kgsl/kgsl-3d0";
        let hz="1100000000 1050000000 967000000 900000000 832000000 734000000 660000000 607000000 525000000 443000000 389000000 342000000 222000000 160000000";
        for (k,v) in [("gpu_available_frequencies",hz),("devfreq/available_frequencies",hz),("num_pwrlevels","14"),("min_pwrlevel","8"),("default_pwrlevel","12"),("min_clock_mhz","525"),("max_gpuclk","342000000"),("devfreq/min_freq","160000000"),("dcvs_boost","1"),("thermal_pwrlevel","11"),("devfreq/mod_percent","100")] {
            put_gpu(&p,&format!("{kg}/{k}"),v)?;
        }
        let change=|level:&str,mhz:&str|->io::Result<()>{put_gpu(&p,BOOST[3],level)?;put_gpu(&p,BOOST[5],mhz)};
        let mut c=Controls::discover(&p,&[]);
        for t in [1,450,950] {c.boost_tick(&p,true,t,&||true)?;assert_eq!(c.gpu_state,"transient");assert!(!c.has_effects());}
        change("11","342")?;c.boost_tick(&p,true,1400,&||true)?;assert_eq!(c.gpu_state,"transient");
        change("12","222")?;
        for t in [1500,1800] {c.boost_tick(&p,true,t,&||true)?;assert_eq!(c.gpu_state,"checking");assert!(!c.has_effects());}
        c.boost_tick(&p,true,1900,&||true)?;assert_eq!(c.gpu_state,"active");
        assert_eq!(Key::Boost(3).read(&p)?.value,13);
        assert_eq!(Key::Boost(4).read(&p)?.value,13);
        change("8","525")?;
        c.boost_tick(&p,true,2000,&||true)?;assert_eq!(c.gpu_state,"yielded");assert!(!c.has_effects());
        assert_eq!(Key::Boost(3).read(&p)?.value,8);
        assert_eq!(Key::Boost(4).read(&p)?.value,12);
        change("12","222")?;
        for t in [2600,3600,4400] {c.boost_tick(&p,true,t,&||true)?;assert_eq!(c.gpu_state,"yielded");}
        c.boost_boundary();c.boost_tick(&p,true,4700,&||true)?;
        assert_eq!(c.gpu_state,"checking");c.boost_tick(&p,true,5200,&||true)?;
        assert_eq!(c.gpu_state,"active");c.release(&p)?;
        for (k,v) in [("min_pwrlevel","12"),("default_pwrlevel","12"),("devfreq/min_freq","160000000"),("max_gpuclk","342000000"),("thermal_pwrlevel","11"),("dcvs_boost","1"),("devfreq/mod_percent","100")] {
            assert_eq!(fs::read_to_string(p.root.join(kg).join(k))?.trim(),v);
        }
        fs::remove_dir_all(root)
    }

    #[test]
    fn ged_powerhal_gesture_is_not_a_request_to_overwrite_its_vote()->io::Result<()> {
        let (p,root)=fixture()?;let path="proc/gpufreqv2/gpufreq_status";
        let t:String=(0..63).map(|i|format!("[{i:02}] freq: {}\n",1820000-26000*i)).collect();
        put_gpu(&p,"proc/gpufreqv2/stack_working_opp_table",&t)?;
        put_gpu(&p,BOOST[8],"53")?;
        put_gpu(&p,path,"[PPM Floor] LimitIndex: 48, Limiter: 12, Priority: 2\n")?;
        put_gpu(&p,"proc/gpufreqv2/limit_table","12 POWERHAL 2 0 48 1 1\n")?;
        let mut c=Controls::discover(&p,&[]);
        for t in [100,700]{c.boost_tick(&p,true,t,&||true)?;assert_eq!(c.gpu_state,"transient");}
        assert_eq!(Key::Boost(8).read(&p)?.value,53);
        put_gpu(&p,path,"[PPM Floor] LimitIndex: 62, Limiter: 0, Priority: 9\n")?;
        c.boost_tick(&p,true,800,&||true)?;c.boost_boundary();
        c.boost_tick(&p,true,1200,&||true)?;assert!(!c.has_effects());
        c.boost_tick(&p,true,1600,&||true)?;assert_eq!(Key::Boost(8).read(&p)?.value,62);
        c.boost_tick(&p,false,1800,&||true)?;assert_eq!(Key::Boost(8).read(&p)?.value,53);
        fs::remove_dir_all(root)
    }

    #[test]
    fn late_permit_failure_cannot_raise_a_coincident_external_floor()->io::Result<()> {
        let (p,root)=fixture()?;kg(&p)?;
        let mut c=Controls::discover(&p,&[]);let key=Key::Boost(3);
        let permit=||{
            if p.runtime.join(FILE).exists(){fs::write(p.root.join(BOOST[3]),"2").unwrap();false}else{true}
        };
        assert!(!c.set(&p,key,2,&permit)?);assert_eq!(key.read(&p)?.value,2);
        assert!(!c.has_effects());assert!(!p.runtime.join(FILE).exists());
        // Simulate an external update between final authorization and fd comparison.
        fs::write(p.root.join(BOOST[3]),"1")?;c.reset_conflicts();
        let race=||{if p.runtime.join(FILE).exists(){fs::write(p.root.join(BOOST[3]),"2").unwrap();}true};
        assert!(!c.set(&p,key,2,&race)?);assert_eq!(key.read(&p)?.value,2);
        assert!(!c.has_effects());assert!(!p.runtime.join(FILE).exists());fs::remove_dir_all(root)
    }
    #[test]
    fn repeated_external_gpu_changes_do_not_enable_periodic_rewrites()->io::Result<()> {
        let (p,root)=fixture()?;kg(&p)?;let mut c=Controls::discover(&p,&[]);
        for t in [100,500,1000,2500,2900,3500] {
            if t==1000 || t==3500 {put_gpu(&p,BOOST[3],"1")?;}
            if t==2500 {c.boost_boundary();}
            c.boost_tick(&p,true,t,&||true)?;
            if t==500 || t==2900 {assert_eq!(c.gpu_state,"active");}
        }
        c.boost_boundary();
        for t in [6000,7000,11000] {
            c.boost_tick(&p,true,t,&||true)?;assert_eq!(c.gpu_state,"yielded");assert!(!c.has_effects());
        }
        fs::remove_dir_all(root)
    }
    #[test]
    fn cpuset_mask_is_normalized_and_bounded() {
        assert_eq!(mask("3, 0-1,5-6\n"), Some(0b1101011));
        assert_eq!(mask("6 7\n"), Some(0xc0));
        assert_eq!(mask("0, ,1"), None);
        assert_eq!(mask_text(0b1101011).as_deref(), Some("0-1,3,5-6"));
        assert_eq!(mask("0-1,1"), None);
        assert_eq!(mask("0,,1"), None);
        assert_eq!(mask("0-16"), None);
        assert_eq!(mask_text(0), None);
    }

    #[test]
    fn cpuset_masks_follow_policy_tiers_and_online_intersection() -> io::Result<()> {
        let (p, root) = fixture()?;
        let topo = [
            policy(0, 0b0000_1111, 0, 400),
            policy(4, 0b1111_0000, 3, 100),
        ];
        let masks = cpuset_masks(&p, &topo).ok_or_else(invalid)?;
        assert_eq!(masks[0], 0b1111_0000);
        assert_eq!(masks[1], 0b0111_0000);
        assert_eq!(masks[2], 0b1111_0000);
        assert_eq!(masks[3], 0b1111_0000);
        fs::write(p.cpus().join("online"), "0-3,5-7\n")?;
        let masks = cpuset_masks(&p, &topo).ok_or_else(invalid)?;
        let online = cpu_mask(&p, "online").ok_or_else(invalid)?;
        assert_eq!(masks[0] & online, 0b1110_0000);
        fs::remove_dir_all(root)?;
        Ok(())
    }

    #[test]
    fn legacy_cpuset_requires_mode_three_and_updates_only_whitelisted_groups() -> io::Result<()> {
        let (p, root) = fixture()?;
        let topo = [
            policy(0, 0b0000_1111, 0, 400),
            policy(4, 0b1111_0000, 3, 100),
        ];
        let mut controls = Controls {
            cpuset: (0..CPUSET_GROUPS.len()).map(Key::Cpuset).collect(),
            cpuset_supported: true,
            ..Controls::default()
        };
        let legacy = Config::parse(crate::config::Fields::parse(
            "STRATEGY=cap\nKERNEL_TUNE=3\nKT_CPUSET=1\n",
        ));
        controls.step(&p, &legacy, &topo, || true)?;
        assert!(!controls.cpuset_active);
        assert_eq!(
            fs::read_to_string(p.root.join("dev/cpuset/foreground/cpus"))?.trim(),
            "0-7"
        );

        let explicit = Config::parse(crate::config::Fields::parse(
            "STRATEGY=cap\nR4_OPT_KERNEL_TUNE=1\nKERNEL_TUNE=3\nR4_OPT_KT_CPUSET=1\nKT_CPUSET=1\n",
        ));
        controls.step(&p, &explicit, &topo, || true)?;
        assert!(controls.cpuset_active);
        assert_eq!(
            fs::read_to_string(p.root.join("dev/cpuset/foreground/cpus"))?.trim(),
            "4-7"
        );
        assert_eq!(
            fs::read_to_string(p.root.join("dev/cpuset/background/cpus"))?.trim(),
            "4-6"
        );
        assert_eq!(
            fs::read_to_string(p.root.join("dev/cpuset/top-app/cpus"))?.trim(),
            "0-7"
        );
        let mut status = String::new();
        controls.status(&mut status, "off");
        assert!(status.lines().any(|line| line == "r4_cpuset=1"));
        assert!(status.lines().any(|line| line == "kt_cpuset_active=1"));
        assert!(status.lines().any(|line| line == "kt_cpuset_state=active"));
        let bg = p.root.join("dev/cpuset/background/cpus");
        fs::write(&bg, "0-4\n")?;
        controls.step(&p, &explicit, &topo, || true)?;
        assert!(!controls.cpuset_active && !controls.has_effects());
        assert_eq!(fs::read_to_string(bg)?.trim(), "0-4");
        controls.release(&p)?;
        assert_eq!(
            fs::read_to_string(p.root.join("dev/cpuset/foreground/cpus"))?.trim(),
            "0-7"
        );
        fs::remove_dir_all(root)?;
        Ok(())
    }

    #[test]
    fn authorized_cpuset_does_not_override_kernel_preset_or_top_app() -> io::Result<()> {
        let (p, root) = fixture()?;
        let topo = [policy(0,15,0,400),policy(4,240,3,100)];
        let dir=p.cpus().join("cpufreq/policy4");
        fs::create_dir_all(dir.join("walt"))?;
        fs::write(dir.join("scaling_governor"),"walt")?;
        let up=dir.join("walt/up_rate_limit_us");
        fs::write(&up,"200")?;
        let mut k=Controls {cpuset:(0..CPUSET_GROUPS.len()).map(Key::Cpuset).collect(),
            cpuset_supported:true,kernel:vec![Key::Kernel(4,0,0)],..Default::default()};
        let cfg=|mode,grant|Config::parse(crate::config::Fields::parse(&format!(
            "STRATEGY=cap\nKERNEL_TUNE={mode}\nR4_OPT_KERNEL_TUNE=1\nKT_UP1=635\nKT_CPUSET=1\nR4_OPT_KT_CPUSET=1\nR4_OPT_KT_PRESETS={grant}\n")));
        for (mode,grant,group,rate) in [(1,0,false,"500"),(1,1,true,"500"),(2,1,true,"750"),
            (3,1,true,"635"),(2,0,false,"750"),(0,1,false,"200")] {
            let c=cfg(mode,grant);
            assert_eq!(k.cpuset_change(&p,&c,&topo),group!=k.cpuset_active);
            k.step(&p,&c,&topo,||true)?;
            assert_eq!(k.cpuset_active,group);
            assert_eq!(fs::read_to_string(&up)?.trim(),rate);
            assert_eq!(fs::read_to_string(root.join("dev/cpuset/top-app/cpus"))?.trim(),"0-7");
        }
        k.release(&p)?;
        fs::remove_dir_all(root)
    }

    #[test]
    fn cpuset_mirror_write_recover_preserve_external_and_skip_top_app() -> io::Result<()> {
        let (p, root) = fixture()?;
        let key = Key::Cpuset(0);
        let target = mask("1-3").ok_or_else(invalid)?;
        let mut controls = Controls::default();
        assert!(controls.set(&p, key, target, &|| true)?);
        assert_eq!(fs::read_to_string(key.path(&p))?.trim(), "1-3");
        assert!(p.runtime.join(FILE).is_file());

        // A fresh owner recovers the durable record and restores the image.
        Controls::recover(&p)?;
        assert_eq!(fs::read_to_string(key.path(&p))?.trim(), "0-7");
        assert!(!p.runtime.join(FILE).exists());

        // A new daemon has no stale in-memory ownership after recovery.
        controls = Controls::default();
        // A system change is not mistaken for our value and is retained.
        assert!(controls.set(&p, key, mask("0-3").ok_or_else(invalid)?, &|| true)?);
        fs::write(key.path(&p), "0-4\n")?;
        controls.release(&p)?;
        assert_eq!(fs::read_to_string(key.path(&p))?.trim(), "0-4");

        // The explicit whitelist has no top application entry, and it is untouched.
        assert!(!CPUSET_GROUPS.contains(&"top-app"));
        assert_eq!(
            fs::read_to_string(p.root.join("dev/cpuset/top-app/cpus"))?.trim(),
            "0-7"
        );
        fs::remove_dir_all(root)?;
        Ok(())
    }

    #[test]
    fn key_read_preserves_size_limit_and_rejects_replaced_inode() -> io::Result<()> {
        let (p, root) = fixture()?;
        let key=Key::Cpuset(0);
        let path=key.path(&p);
        let original=key.read(&p)?;
        fs::rename(&path, path.with_extension("old"))?;
        fs::write(&path,"0-7\n")?;
        assert!(key.write(&p,original,7).is_err());
        assert_eq!(fs::read_to_string(&path)?,"0-7\n");
        fs::write(&path,format!("0-7{}", " ".repeat(510)))?;
        assert!(key.read(&p).is_err());
        fs::remove_dir_all(root)
    }
    #[test]
    fn cpuset_scope_covers_request_and_owned_ledger_without_node_reads() -> io::Result<()> {
        let topo = [policy(0, 0b0000_1111, 0, 400), policy(4, 0b1111_0000, 3, 100)];
        let legacy = Config::parse(crate::config::Fields::parse(
            "STRATEGY=cap\nKERNEL_TUNE=3\nKT_CPUSET=1\n",
        ));
        let explicit = Config::parse(crate::config::Fields::parse(
            "STRATEGY=cap\nR4_OPT_KERNEL_TUNE=1\nKERNEL_TUNE=3\nR4_OPT_KT_CPUSET=1\nKT_CPUSET=1\n",
        ));
        let off = Config::parse(crate::config::Fields::parse(
            "STRATEGY=cap\nKERNEL_TUNE=0\nR4_OPT_KT_CPUSET=1\nKT_CPUSET=1\n",
        ));
        let (_p, root) = fixture()?;
        let need = Controls {
            cpuset: (0..CPUSET_GROUPS.len()).map(Key::Cpuset).collect(),
            cpuset_supported: true,
            ..Default::default()
        };
        assert!(!need.cpuset_scope(&legacy));
        assert!(need.cpuset_scope(&explicit));
        fs::remove_dir_all(root.join("dev/cpuset"))?;
        assert!(need.cpuset_scope(&explicit));
        fs::remove_dir_all(root)?;

        let (p, root) = fixture()?;
        let mut controls = Controls {
            cpuset: (0..CPUSET_GROUPS.len()).map(Key::Cpuset).collect(),
            cpuset_supported: true,
            ..Default::default()
        };
        controls.step(&p, &explicit, &topo, || true)?;
        assert!(controls.cpuset_active);
        // 关闭预设后仍须先归还旧亲和性，再由 step() 撤销已记账的 cpuset。
        assert!(controls.cpuset_scope(&off));
        controls.release(&p)?;
        assert!(!controls.cpuset_scope(&off));
        fs::remove_dir_all(root)?;
        Ok(())
    }

    #[test]
    fn preset_targets_do_not_require_governor_reads_for_unused_knobs() -> io::Result<()> {
        let (p, root) = fixture()?;
        let topo = [policy(0, 15, 0, 400), policy(4, 240, 3, 100)];
        let dir = p.cpus().join("cpufreq/policy4");
        fs::create_dir_all(dir.join("walt"))?;
        fs::write(dir.join("scaling_governor"), "walt")?;
        for (name, value) in [
            ("up_rate_limit_us", "200"),
            ("down_rate_limit_us", "200"),
            ("hispeed_load", "90"),
        ] {
            fs::write(dir.join("walt").join(name), value)?;
        }
        let mut controls = Controls {
            kernel: (0..3).map(|k| Key::Kernel(4, 0, k)).collect(),
            ..Default::default()
        };
        // 省电预设只覆盖升频间隔；降频与 hispeed 保持原值，不为无目标键读取 governor。
        let preset = Config::parse(crate::config::Fields::parse(
            "STRATEGY=cap\nR4_OPT_KERNEL_TUNE=1\nKERNEL_TUNE=2\n",
        ));
        controls.step(&p, &preset, &topo, || true)?;
        assert_eq!(
            fs::read_to_string(dir.join("walt/up_rate_limit_us"))?.trim(),
            "750"
        );
        assert_eq!(
            fs::read_to_string(dir.join("walt/down_rate_limit_us"))?.trim(),
            "200"
        );
        assert_eq!(
            fs::read_to_string(dir.join("walt/hispeed_load"))?.trim(),
            "90"
        );
        // 调速器节点缺失时预设也不得写入，行为与原先读取失败一致。
        fs::remove_file(dir.join("scaling_governor"))?;
        controls.step(&p, &preset, &topo, || true)?;
        assert!(!controls.has_effects());
        fs::remove_dir_all(root)?;
        Ok(())
    }
}
