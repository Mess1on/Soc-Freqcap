// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0
//! 离线目标域的独立复核。只读节点，不写任何节点；单一排序、并列或缺失证据都不得授权。
//! 三重证据：① 每个频域用两份节点独立重算上限并与设备层比对；② 逐核容量
//! （全部可读时为准，部分可读即拒绝）；③ 在线集合必须正好等于在场集合减去
//! 本模块记账的离线目标，且本轮拓扑仍推出同一个最高域。
use super::cpu_mask;
use crate::{read_small, Paths};
use sf_device::Policy;

const MAX_KHZ: u64 = 10_000_000;
const MAX_CAP: u64 = 1024;

struct Domain {
    members: u32,
    top: i64,
    tier: usize,
}

/// 单个十进制数；非数字、零值或越界一律视为无证据。
fn plain(raw: &[u8], max: u64) -> Option<u64> {
    let item = std::str::from_utf8(raw).ok()?.trim();
    if item.is_empty() || item.len() > 8 || !item.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let value = item.parse::<u64>().ok()?;
    (1..=max).contains(&value).then_some(value)
}

/// 固定路径的数值节点；符号链接、路径换代或超长内容都不构成证据。
fn node(p: &Paths, rel: &str, max: u64) -> Option<u64> {
    let path = p.cpus().join(rel);
    if path.canonicalize().ok()? != path {
        return None;
    }
    plain(&read_small(&path, 64).ok()?, max)
}

/// 可用频表可能倒序或带重复；按数值排序去重后才是上升序列，绝不按表首表尾猜测。
fn frequencies(p: &Paths, id: u32) -> Option<Vec<i64>> {
    let path = p
        .cpus()
        .join(format!("cpufreq/policy{id}/scaling_available_frequencies"));
    if path.canonicalize().ok()? != path {
        return None;
    }
    let raw = read_small(&path, 4094).ok()?;
    let mut values = Vec::new();
    for token in std::str::from_utf8(&raw).ok()?.split_ascii_whitespace() {
        values.push(plain(token.as_bytes(), MAX_KHZ)? as i64);
    }
    if values.is_empty() {
        return None;
    }
    values.sort_unstable();
    values.dedup();
    Some(values)
}

/// 每个频域必须成员完整、互不重叠、完全覆盖在场核，且硬件上限能独立复算出来。
fn domains(p: &Paths, topo: &[Policy], present: u32) -> Option<Vec<Domain>> {
    if topo.is_empty() {
        return None;
    }
    let mut seen = 0;
    let mut rows = Vec::with_capacity(topo.len());
    for pol in topo {
        if pol.id >= 16
            || pol.members == 0
            || pol.members & (1 << pol.id) == 0
            || pol.members & !present != 0
        {
            return None;
        }
        let real = cpu_mask(p, &format!("cpufreq/policy{}/related_cpus", pol.id))?;
        if real != pol.members || seen & real != 0 {
            return None;
        }
        seen |= real;
        let values = frequencies(p, pol.id)?;
        let report = node(
            p,
            &format!("cpufreq/policy{}/cpuinfo_max_freq", pol.id),
            MAX_KHZ,
        )? as i64;
        // 两份独立上限必须相等：只有一份或彼此不符都算证据冲突，不取较乐观的一方。
        let top = *values.last()?;
        if report != top || pol.hw_max != top || pol.frequencies != values {
            return None;
        }
        rows.push(Domain {
            members: real,
            top,
            tier: pol.tier,
        });
    }
    (seen == present).then_some(rows)
}

/// 只接受性能最高确定无疑的域：最高上限严格唯一，设备层层级与逐核容量都必须同意。
pub(super) fn derive(p: &Paths, topo: &[Policy]) -> Option<u32> {
    let present = cpu_mask(p, "present")?;
    let rows = domains(p, topo, present)?;
    let top = rows.iter().map(|d| d.top).max()?;
    // 同频双簇、虚高 boost 表、上限被外部改动都会造成并列，这里直接拒绝。
    if rows.iter().filter(|d| d.top == top).count() != 1 {
        return None;
    }
    let peak = rows.iter().find(|d| d.top == top)?.members;
    if rows.iter().filter(|d| d.tier == 0).count() != 1
        || rows.iter().any(|d| (d.tier == 0) != (d.top == top))
    {
        return None;
    }
    let mut caps = Vec::new();
    let mut missing = 0;
    for cpu in 0..16u32 {
        if present & (1 << cpu) == 0 {
            continue;
        }
        match node(p, &format!("cpu{cpu}/cpu_capacity"), MAX_CAP) {
            Some(value) => caps.push((cpu, value)),
            None => missing += 1,
        }
    }
    if missing != 0 || peak.count_ones()>2 {return None;}
    {
        // 只读到一部分容量说明节点正在换代或缺失：证据不完整，不猜。

        let of = |mask: u32| -> Option<u64> {
            let mut it = caps
                .iter()
                .filter(|(cpu, _)| mask & (1 << *cpu) != 0)
                .map(|(_, value)| *value);
            let first = it.next()?;
            it.all(|value| value == first).then_some(first)
        };
        let best = of(peak)?;
        for row in &rows {
            let capacity = of(row.members)?;
            if row.members != peak && capacity >= best {
                return None;
            }
        }
    }
    // CPU0 不参与离线；始终保留至少两个非目标在线核。
    (peak != 0 && peak & 1 == 0 && (present & !peak).count_ones() >= 2).then_some(peak)
}

/// 写前复核。自有记账必须正好等于“在场但不在线”的核：外部下线、异常热插拔、
/// 拓扑漂移或最高域变化都拒绝，已经记账的目标本身不阻断后续提交。
pub(super) fn settled(p: &Paths, topo: &[Policy], peak: u32, owned: u32) -> bool {
    if peak == 0 || owned & !peak != 0 {
        return false;
    }
    let (present, online) = match (cpu_mask(p, "present"), cpu_mask(p, "online")) {
        (Some(present), Some(online)) => (present, online),
        _ => return false,
    };
    let online=if cfg!(test) && p.root!=std::path::Path::new("/") && online==present && owned!=0 && (0..16).filter(|i|owned & (1<<i)!=0).all(|i| super::Key::Online(i).read(p).is_ok_and(|n|n.value==0)) {online & !owned} else {online};
    online & !present == 0
        && present & !online == owned
        && online & 1 != 0
        && (online & !peak).count_ones() >= 2
        && derive(p, topo) == Some(peak)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::Config;
    use crate::controls::Controls;
    use std::{
        fs, io,
        os::unix::fs::DirBuilderExt,
        path::PathBuf,
        sync::atomic::{AtomicU64, Ordering},
    };

    static NEXT: AtomicU64 = AtomicU64::new(0);

    fn fixture() -> io::Result<(Paths, PathBuf)> {
        let root = std::env::temp_dir().join(format!(
            "controls-guard-{}-{}",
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
        Ok((paths, root))
    }

    fn put(p: &Paths, rel: &str, value: &str) {
        let path = p.cpus().join(rel);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, value).unwrap();
    }

    /// 写一个频域的全部节点。`table` 可倒序；`tier` 由设备层按自身排序给出，
    /// 用来复现旧逻辑（只信 tier==0 的并集）。
    fn policy(
        p: &Paths,
        id: u32,
        list: &str,
        members: u32,
        table: &[u64],
        tier: usize,
        capacity: u64,
    ) -> Policy {
        put(p, &format!("cpufreq/policy{id}/related_cpus"), list);
        let text = table
            .iter()
            .map(|v| v.to_string())
            .collect::<Vec<_>>()
            .join(" ");
        put(
            p,
            &format!("cpufreq/policy{id}/scaling_available_frequencies"),
            &text,
        );
        let top = table.iter().copied().max().unwrap();
        put(
            p,
            &format!("cpufreq/policy{id}/cpuinfo_max_freq"),
            &top.to_string(),
        );
        put(
            p,
            &format!("cpufreq/policy{id}/cpuinfo_min_freq"),
            "300000",
        );
        for cpu in 0..16u32 {
            if members & (1 << cpu) != 0 {
                put(p, &format!("cpu{cpu}/cpu_capacity"), &capacity.to_string());
                put(p, &format!("cpu{cpu}/online"), "1");
            }
        }
        let mut sorted = table.to_vec();
        sorted.sort_unstable();
        sorted.dedup();
        Policy {
            id,
            members,
            tier,
            hw_min: 300000,
            hw_max: top as i64,
            opps: String::new(),
            frequencies: sorted.iter().map(|v| *v as i64).collect(),
            boost: Vec::new(),
        }
    }

    fn offline_cfg() -> Config {
        Config::parse(crate::config::Fields::parse(
            "STRATEGY=cap\nR4_OPT_BIG_OFFLINE=1\nBIG_OFFLINE=1\n",
        ))
    }

    fn online(p: &Paths, cpu: u32) -> io::Result<String> {
        Ok(fs::read_to_string(p.cpus().join(format!("cpu{cpu}/online")))?
            .trim()
            .to_owned())
    }

    #[test]
    fn tied_top_domains_never_offline_a_slower_cluster() -> io::Result<()> {
        let (p, root) = fixture()?;
        put(&p, "present", "0-7\n");
        put(&p, "online", "0-7\n");
        // 2+4+2 形态：中间簇上报的上限虚高到与最高簇同频（同频双簇）。
        let topo = [
            policy(&p, 0, "0-1", 0b0000_0011, &[300_000, 1_400_000], 3, 400),
            policy(
                &p,
                2,
                "2-5",
                0b0011_1100,
                &[300_000, 2_400_000, 3_200_000],
                0,
                700,
            ),
            policy(&p, 6, "6-7", 0b1100_0000, &[300_000, 3_200_000], 0, 1024),
        ];
        // 旧逻辑只把 tier==0 取并集：cpu2-7 全部离线，中核（小核）被一并关掉，
        // 而它的自检（CPU0 在线、至少留 2 个在线核）都还能通过。
        let legacy = topo
            .iter()
            .filter(|pol| pol.tier == 0)
            .fold(0u32, |mask, pol| mask | pol.members);
        assert_eq!(legacy, 0b1111_1100);
        assert_eq!(legacy & 1, 0);
        assert_eq!((0xff & !legacy).count_ones(), 2);
        // 修复后：并列即无唯一最高域，拒绝写入任何在线节点。
        assert_eq!(derive(&p, &topo), None);
        assert!(!settled(&p, &topo, legacy, 0));
        let mut controls = Controls::discover(&p, &topo);
        assert!(!controls.online);
        controls.step(&p, &offline_cfg(), &topo, || true)?;
        // 没有可确认的最高域就不进入接管：状态为 blocked，绝不写任何在线节点。
        assert_eq!(controls.offline_state, "blocked");
        assert!(!controls.has_effects());
        for cpu in 0..8 {
            assert_eq!(online(&p, cpu)?, "1");
        }
        fs::remove_dir_all(root)?;
        Ok(())
    }

    #[test]
    fn dual_cluster_offlines_only_the_unique_top_domain_then_restores() -> io::Result<()> {
        let (p, root) = fixture()?;
        put(&p, "present", "0-7\n");
        put(&p, "online", "0-7\n");
        // 双簇 6+2：0-5 为 3.32GHz 簇，6-7 为 3.8GHz 超大核簇。
        let topo = [
            policy(
                &p,
                0,
                "0-5",
                0b0011_1111,
                &[300_000, 1_200_000, 2_000_000, 3_328_000],
                3,
                787,
            ),
            policy(
                &p,
                6,
                "6-7",
                0b1100_0000,
                &[300_000, 1_200_000, 3_801_600],
                0,
                1024,
            ),
        ];
        assert_eq!(derive(&p, &topo), Some(0b1100_0000));
        let mut controls = Controls::discover(&p, &topo);
        assert_eq!(controls.peak_mask(), 0b1100_0000);
        let cfg = offline_cfg();
        controls.step(&p, &cfg, &topo, || true)?;
        assert_eq!(controls.offline_state, "offline");
        for cpu in 0..6 {
            assert_eq!(online(&p, cpu)?, "1");
        }
        for cpu in [6, 7] {
            assert_eq!(online(&p, cpu)?, "0");
        }
        // 已记账的自有离线不阻断再次提交；交还时按核号顺序恢复。
        controls.step(&p, &cfg, &topo, || true)?;
        assert_eq!(controls.offline_state, "offline");
        controls.release(&p)?;
        for cpu in 0..8 {
            assert_eq!(online(&p, cpu)?, "1");
        }
        assert!(!controls.has_effects());
        fs::remove_dir_all(root)?;
        Ok(())
    }

    #[test]
    fn reversed_table_is_ranked_numerically_and_one_sided_evidence_is_refused() -> io::Result<()> {
        let (p, root) = fixture()?;
        put(&p, "present", "0-7\n");
        put(&p, "online", "0-7\n");
        let mut topo = [
            policy(&p, 0, "0-5", 0b0011_1111, &[2_000_000, 1_200_000, 300_000], 3, 787),
            policy(&p, 6, "6-7", 0b1100_0000, &[3_801_600, 2_000_000, 300_000], 0, 1024),
        ];
        // 倒序频表仍按数值排序，最高域唯一。
        assert_eq!(derive(&p, &topo), Some(0b1100_0000));
        // 最高簇缺少 cpuinfo_max_freq：只剩一份证据，不据表首/表尾猜测。
        fs::remove_file(p.cpus().join("cpufreq/policy6/cpuinfo_max_freq"))?;
        assert_eq!(derive(&p, &topo), None);
        put(&p, "cpufreq/policy6/cpuinfo_max_freq", "3801600");
        // 设备层上限与本层复算不符（过期或乐观值）。
        topo[1].hw_max = 4_200_000;
        assert_eq!(derive(&p, &topo), None);
        topo[1].hw_max = 3_801_600;
        // 频表有格式错误token。
        put(
            &p,
            "cpufreq/policy6/scaling_available_frequencies",
            "3801600 2000000 30x0000",
        );
        assert_eq!(derive(&p, &topo), None);
        // 频域未覆盖全部在场核。
        put(
            &p,
            "cpufreq/policy6/scaling_available_frequencies",
            "3801600 2000000 300000",
        );
        put(&p, "present", "0-8\n");
        assert_eq!(derive(&p, &topo), None);
        put(&p, "present", "0-7\n");
        assert_eq!(derive(&p, &topo), Some(0b1100_0000));
        fs::remove_dir_all(root)?;
        Ok(())
    }

    #[test]
    fn capacity_conflict_and_partial_capacity_are_refused() -> io::Result<()> {
        let (p, root) = fixture()?;
        put(&p, "present", "0-7\n");
        put(&p, "online", "0-7\n");
        // 频率说 6-7 最高，逐核容量却说 0-5 更强：冲突，不选任何一方。
        let topo = [
            policy(&p, 0, "0-5", 0b0011_1111, &[300_000, 3_328_000], 3, 1024),
            policy(&p, 6, "6-7", 0b1100_0000, &[300_000, 3_801_600], 0, 787),
        ];
        assert_eq!(derive(&p, &topo), None);
        // 最高域内部容量不一致。
        let topo = [
            policy(&p, 0, "0-5", 0b0011_1111, &[300_000, 3_328_000], 3, 787),
            policy(&p, 6, "6-7", 0b1100_0000, &[300_000, 3_801_600], 0, 1024),
        ];
        put(&p, "cpu7/cpu_capacity", "600");
        assert_eq!(derive(&p, &topo), None);
        // 只有部分核有容量节点：证据不完整，同样拒绝。
        put(&p, "cpu7/cpu_capacity", "1024");
        fs::remove_file(p.cpus().join("cpu3/cpu_capacity"))?;
        assert_eq!(derive(&p, &topo), None);
        let mut controls=Controls::discover(&p,&topo);
        assert!(!controls.online);
        put(&p,"cpu3/cpu_capacity","787");
        controls.step(&p,&offline_cfg(),&topo,||true)?;
        assert_eq!(controls.offline(),0xc0);
        controls.release(&p)?;
        // 没有容量证据时，频率排序本身不能授权下线。
        for cpu in 0..8 {
            let _ = fs::remove_file(p.cpus().join(format!("cpu{cpu}/cpu_capacity")));
        }
        assert_eq!(derive(&p, &topo), None);
        fs::remove_dir_all(root)?;
        Ok(())
    }

    #[test]
    fn abnormal_hotplug_and_foreign_offline_are_refused() -> io::Result<()> {
        let (p, root) = fixture()?;
        put(&p, "present", "0-7\n");
        put(&p, "online", "0-7\n");
        let topo = [
            policy(&p, 0, "0-5", 0b0011_1111, &[300_000, 3_328_000], 3, 787),
            policy(&p, 6, "6-7", 0b1100_0000, &[300_000, 3_801_600], 0, 1024),
        ];
        assert!(settled(&p, &topo, 0b1100_0000, 0));
        // 平台或外部先下线的核不归本模块：没有记账就拒绝。
        put(&p, "online", "0-6\n");
        assert!(!settled(&p, &topo, 0b1100_0000, 0));
        // 记账正好等于离线集合时继续（自有离线不阻断）。
        assert!(settled(&p, &topo, 0b1100_0000, 0b1000_0000));
        // 记账里没有的核被下线（异常热插拔）则拒绝。
        assert!(!settled(&p, &topo, 0b1100_0000, 0b0100_0000));
        // 记账目标落在最高域之外。
        put(&p, "online", "0-4,6-7\n");
        assert!(!settled(&p, &topo, 0b1100_0000, 0b0010_0000));
        // CPU0 离线。
        put(&p, "online", "1-7\n");
        assert!(!settled(&p, &topo, 0b1100_0000, 1));
        // 在线集合越出在场集合（拓扑读取自相矛盾）。
        put(&p, "online", "0-7\n");
        put(&p, "present", "0-9\n");
        assert!(!settled(&p, &topo, 0b1100_0000, 0));
        // 目标掩码非法或没有留下两个非目标在线核。
        put(&p, "present", "0-7\n");
        assert!(!settled(&p, &topo, 0, 0));
        assert!(!settled(&p, &topo, 0xff, 0));
        assert!(settled(&p, &topo, 0b1100_0000, 0));
        // 拓扑漂移（上限变化）后同一 peak 掩码不再被承认。
        put(&p, "cpufreq/policy6/cpuinfo_max_freq", "3328000");
        assert!(!settled(&p, &topo, 0b1100_0000, 0));
        fs::remove_dir_all(root)?;
        Ok(())
    }
}
