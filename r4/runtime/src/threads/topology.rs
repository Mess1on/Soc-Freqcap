// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0
//! 线程选区独立读取硬件成员，不复用频控域的索引或推测位。
#[cfg(test)]
use super::Role;
use super::{text, Paths};
use std::{collections::BTreeMap, fs, io, path::Path};

pub(super) type Mask = u64;

pub(super) fn cpulist(raw: &[u8]) -> Option<Mask> {
    let mut mask = 0;
    for part in std::str::from_utf8(raw).ok()?.trim().split(',') {
        if part.trim().is_empty() {
            return None;
        }
        for item in part.split_ascii_whitespace() {
            let (a, b) = item.split_once('-').unwrap_or((item, item));
            let id = |s: &str| super::parse_num(s.as_bytes()).filter(|&n| n < 64);
            let (first, last) = (id(a)?, id(b)?);
            if first > last {
                return None;
            }
            let bits = (Mask::MAX << first) & (Mask::MAX >> (63 - last));
            if bits & mask != 0 {
                return None;
            }
            mask |= bits;
        }
    }
    (mask != 0).then_some(mask)
}

pub(super) fn online_mask(p: &Paths) -> Option<Mask> {
    cpulist(&text(&p.cpus().join("online"), 512).ok()?)
}
fn number(path: &Path) -> Option<u64> {
    let raw = text(path, 64).ok()?;
    super::parse_num(raw.trim_ascii()).filter(|&v| v > 0)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Plan {
    pub online: Mask,
    low: Mask,
    peak: Mask,
    levels: [u8; 8],
    level_count: u8,
}
impl Plan {
    // 按算力升序核验完整成员，而不是将各层核数重新排序。
    pub(super) fn from_levels(online: Mask, levels: &[Mask]) -> Option<Self> {
        if !(2..=8).contains(&levels.len()) {
            return None;
        }
        let mut covered = 0;
        let mut counts = [0u8; 8];
        for (i, &set) in levels.iter().enumerate() {
            if set == 0 || covered & set != 0 {
                return None;
            }
            covered |= set;
            let n = set.count_ones();
            if n == 0 || n > 63 {
                return None;
            }
            counts[i] = n as u8;
        }
        if covered != online {
            return None;
        }
        // 同布局共用一份内置策略。核号、簇数、每簇核心数量都来自本轮拓扑。
        Some(Self {
            online,
            low: levels[0],
            peak: *levels.last()?,
            levels: counts,
            level_count: levels.len() as u8,
        })
    }
    /// 以容量从低到高写出核心簇形状，例如 `6+2`、`4+3+1`。
    pub(super) fn layout_key(&self) -> String {
        let mut key = String::new();
        for (i, count) in self.levels[..self.level_count as usize].iter().enumerate() {
            if i > 0 {
                key.push('+');
            }
            key.push_str(&count.to_string());
        }
        key
    }
    // 指定核号不依赖异构性能分层；同构设备也允许用户显式选择物理核。
    pub fn physical(online: Mask) -> Self {
        Self {
            online,
            low: 0,
            peak: 0,
            levels: [0; 8],
            level_count: 0,
        }
    }
    pub fn resolve(self, target: super::rules::Target) -> Option<Mask> {
        use super::rules::Target::*;
        let mask = match target {
            System => return None,
            Cpus(m) => m,
            _ if self.low == 0 || self.peak == 0 => return None,
            Low => self.low,
            NonPeak => self.online & !self.peak,
            Middle => self.online & !(self.peak | self.low),
            High => self.online & !self.low,
            Peak => self.peak,
        };
        Some(mask & self.online)
    }
    #[cfg(test)]
    pub fn target(self, role: Role, mode: i32, before: Mask, live: Mask) -> Option<Mask> {
        if self.low == 0 || self.peak == 0 {
            return None;
        }
        if before != live || live & !self.online != 0 {
            return None;
        }
        // 内置方案只表达偏好，不把缺少中间层的双簇或单颗峰值核当成无效机型。
        // 自定义规则走 Rules::target；不对用户点选的分区或单核做替换。
        use super::rules::Target::{High, Low, Middle, NonPeak, Peak};
        let order = match (role, mode) {
            (Role::Maint, 0) | (Role::Io, 1) => [Low, NonPeak],
            (Role::Maint, 1) | (Role::Io | Role::Work, 0) => [NonPeak, Low],
            (Role::Work, 1) => [Middle, NonPeak],
            (Role::Render, 0) => [High, Peak],
            (Role::Render, 1) => [Peak, High],
            _ => return None,
        };
        order
            .into_iter()
            .find_map(|zone| {
                let mask = self.resolve(zone)? & live;
                (mask.count_ones() >= 2).then_some(mask)
            })
            .filter(|&mask| mask != before)
    }
}

pub(super) fn topology(p: &Paths) -> Option<Plan> {
    let online = online_mask(p)?;
    let base = p.cpus();
    let mut seen = 0;
    let mut domains = Vec::new();
    // 没有 cpufreq 驱动时，仍可按完整的逐核 capacity 分区。
    // 已存在但无法验证的目录不能当作空目录放过。
    let policies = match fs::read_dir(base.join("cpufreq")) {
        Ok(entries) => Some(entries),
        Err(e) if e.kind() == io::ErrorKind::NotFound => None,
        Err(_) => return None,
    };
    for entry in policies.into_iter().flatten() {
        let entry = entry.ok()?;
        let name = entry.file_name();
        let Some(id) = name.to_str()?.strip_prefix("policy") else {
            continue;
        };
        if id.is_empty() || !id.bytes().all(|b| b.is_ascii_digit()) {
            continue;
        }
        if !entry.file_type().ok()?.is_dir() {
            return None;
        }
        let dir = entry.path();
        let list = match text(&dir.join("related_cpus"), 512) {
            Ok(raw) => raw,
            Err(e) if e.kind() == io::ErrorKind::NotFound => {
                text(&dir.join("affected_cpus"), 512).ok()?
            }
            Err(_) => return None,
        };
        let members = cpulist(&list)?;
        if members & seen != 0 {
            return None;
        }
        seen |= members;
        if members & online != 0 {
            domains.push((members & online, dir));
        }
    }
    if seen != 0 && seen & online != online {
        return None;
    }
    // 逐核收集，避免同一频域内不同能力的核被最高值合并。
    let mut levels = BTreeMap::<u64, Mask>::new();
    let mut todo = online;
    while todo != 0 {
        let cpu = todo.trailing_zeros();
        let Some(cap) = number(&base.join(format!("cpu{cpu}/cpu_capacity"))) else {
            break;
        };
        *levels.entry(cap).or_default() |= 1 << cpu;
        todo &= todo - 1;
    }
    if todo != 0 {
        levels.clear();
        for (members, dir) in domains {
            let hz = number(&dir.join("cpuinfo_max_freq")).filter(|&n| n <= 10_000_000)?;
            *levels.entry(hz).or_default() |= members;
        }
    }
    if online_mask(p)? != online {
        return None;
    }
    Plan::from_levels(online, &levels.into_values().collect::<Vec<_>>())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn actual_members_drive_every_role() {
        for groups in [
            &[0x3f, 0xc0][..],
            &[0xf, 0xf0],
            &[0xfc, 3],
            &[3, 0xfc],
            &[0xf, 0x70, 0x80],
            &[0xf0, 0xe, 1],
            &[7, 0x78, 0x80],
            &[3, 0x1c, 0x60, 0x80],
            &[3, 0xc, 0x70, 0x80],
            &[3, 12, 48, 192, 768],
            &[0x1f, 0x60],
            &[0x300000000, 0x8000000000000001],
        ] {
            let online = groups.iter().fold(0, |m, g| m | g);
            let p = Plan::from_levels(online, groups).unwrap();
            let peak = *groups.last().unwrap();
            assert_eq!(p.target(Role::Maint, 0, online, online), Some(groups[0]));
            assert_eq!(p.target(Role::Io, 0, online, online), Some(online & !peak));
            assert_eq!(
                p.target(Role::Render, 0, online, online),
                Some(online & !groups[0])
            );
            assert_eq!(
                p.target(Role::Render, 1, online, online),
                Some(if peak.count_ones() >= 2 {
                    peak
                } else {
                    online & !groups[0]
                })
            );
            let mid = online & !peak & !groups[0];
            assert_eq!(
                p.target(Role::Work, 1, online, online),
                Some(if mid.count_ones() >= 2 {
                    mid
                } else {
                    online & !peak
                })
            );
            for role in [Role::Maint, Role::Io, Role::Work, Role::Render] {
                assert_eq!(p.target(role, 2, online, online), None);
                assert_eq!(p.target(role, 0, groups[0], online), None);
                assert_eq!(p.target(role, 0, online, groups[0]), None);
            }
        }
        assert!(Plan::from_levels(255, &[255]).is_none());
        assert!(Plan::from_levels(255, &[7, 252]).is_none());
        assert!(Plan::from_levels(255, &[7, 240]).is_none());
    }
    #[test]
    fn layout_key_reports_real_cluster_counts() {
        for (levels, key) in [
            (&[0x3f, 0xc0][..], "6+2"),
            (&[0xf, 0xf0], "4+4"),
            (&[0xf, 0x70, 0x80], "4+3+1"),
            (&[0x7, 0x78, 0x80], "3+4+1"),
            (&[3, 0x1c, 0x60, 0x80], "2+3+2+1"),
        ] {
            let online = levels.iter().fold(0, |m, g| m | g);
            assert_eq!(Plan::from_levels(online, levels).unwrap().layout_key(), key);
        }
        assert!(Plan::from_levels(255, &[0xff; 9]).is_none());
    }
    #[test]
    fn builtins_never_invent_a_cluster_or_rewrite_a_user_target() {
        use super::super::rules::Target;
        let dual = Plan::from_levels(255, &[63, 192]).unwrap();
        assert_eq!(dual.target(Role::Work, 1, 255, 255), Some(63));
        assert_eq!(dual.resolve(Target::Middle), Some(0));
        let tri = Plan::from_levels(255, &[15, 112, 128]).unwrap();
        assert_eq!(tri.target(Role::Render, 1, 255, 255), Some(240));
        assert_eq!(tri.resolve(Target::Peak), Some(128));
        assert_eq!(tri.target(Role::Work, 1, 255, 255), Some(112));
        assert_eq!(tri.target(Role::Render, 1, 143, 143), None);
        let asymmetric = Plan::from_levels(255, &[1, 126, 128]).unwrap();
        assert_eq!(asymmetric.target(Role::Io, 1, 255, 255), Some(127));
        assert_eq!(asymmetric.target(Role::Maint, 0, 255, 255), Some(127));
        let single = Plan::physical(255);
        assert_eq!(single.target(Role::Render, 0, 255, 255), None);
        assert_eq!(single.resolve(Target::Cpus(128)), Some(128));
    }
    #[test]
    fn capacity_only_requires_complete_evidence() -> io::Result<()> {
        let root = std::env::temp_dir().join(format!("cpu-cap-only-{}", std::process::id()));
        fs::create_dir(&root)?;
        let p = Paths::at(&root);
        let sys = p.cpus();
        fs::create_dir_all(&sys)?;
        fs::write(sys.join("online"), "0-3")?;
        for i in 0..4 {
            let cpu = sys.join(format!("cpu{i}"));
            fs::create_dir(&cpu)?;
            fs::write(
                cpu.join("cpu_capacity"),
                if i % 2 == 0 { "1024" } else { "700" },
            )?;
            if i < 3 {
                assert!(topology(&p).is_none());
            }
        }
        let plan = topology(&p).unwrap();
        assert_eq!(plan.target(Role::Render, 0, 15, 15), Some(5));
        assert_eq!(plan.target(Role::Io, 0, 15, 15), Some(10));
        fs::remove_dir_all(root)
    }
    #[test]
    fn read_real_members_and_never_mix_scores() -> io::Result<()> {
        let root = std::env::temp_dir().join(format!("cpu-shape-{}", std::process::id()));
        fs::create_dir(&root)?;
        let p = Paths::at(&root);
        let sys = p.cpus();
        let a = sys.join("cpufreq/policy41");
        let b = sys.join("cpufreq/policy2");
        fs::create_dir_all(&a)?;
        fs::create_dir_all(&b)?;
        fs::write(sys.join("online"), "1,3,33,63")?;
        fs::write(a.join("related_cpus"), "1 3 5")?;
        fs::write(b.join("affected_cpus"), "33 63")?;
        fs::write(a.join("cpuinfo_max_freq"), "3000000")?;
        fs::write(b.join("cpuinfo_max_freq"), "2000000")?;
        let high = (1 << 33) | (1 << 63);
        assert_eq!(topology(&p).unwrap().low, high);
        for i in [1, 3, 33, 63] {
            let cpu = sys.join(format!("cpu{i}"));
            fs::create_dir(&cpu)?;
            fs::write(cpu.join("cpu_capacity"), if i > 3 { "1024" } else { "792" })?;
            assert_eq!(topology(&p).unwrap().low, if i == 63 { 10 } else { high });
        }
        fs::write(sys.join("cpu1/cpu_capacity"), "1024")?;
        assert_eq!(topology(&p).unwrap().low, 8);
        fs::write(sys.join("cpu3/cpu_capacity"), "1024")?;
        assert!(topology(&p).is_none());
        fs::remove_file(sys.join("cpu1/cpu_capacity"))?;
        fs::write(sys.join("online"), "1,3,33")?;
        assert_eq!(topology(&p).unwrap().online, 10 | (1 << 33));
        fs::write(b.join("related_cpus"), "1,33")?;
        assert!(topology(&p).is_none());
        for bad in ["33-1", "63", "1,,3", "0-64", "1,1", "", "bad"] {
            fs::write(b.join("related_cpus"), bad)?;
            assert!(topology(&p).is_none(), "{bad}");
        }
        fs::remove_file(b.join("related_cpus"))?;
        fs::remove_file(b.join("affected_cpus"))?;
        assert!(topology(&p).is_none());
        fs::remove_dir_all(root)
    }
}
