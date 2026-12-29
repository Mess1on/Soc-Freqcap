// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0
//! Read-only v2 and Kin node views. Never infer an OPP from a scaling limit.
use super::{fs, read_small, MetadataExt, OsString, Path, PathBuf, Paths};
use std::collections::BTreeSet;
use std::fmt::Write;

fn node(path: &Path) -> String {
    if !path.is_file() {
        return String::new();
    }
    read_small(path, 16384)
        .ok()
        .and_then(|v| String::from_utf8(v).ok())
        .unwrap_or_default()
}
fn digits(s: &str, len: usize) -> Option<u64> {
    if s.len() > len || !s.bytes().all(|v| v.is_ascii_digit()) {
        return None;
    }
    s.parse().ok()
}
fn single(s: &str, len: usize) -> Option<u64> {
    let row = s.strip_suffix('\n').unwrap_or(s);
    if row.contains('\n') {
        return None;
    }
    digits(row.trim_matches([' ', '\t']), len)
}
fn number(path: &Path, max: u64) -> u64 {
    single(&node(path), 10).filter(|&v| v <= max).unwrap_or(0)
}
fn mhz(path: &Path) -> u64 {
    number(path, 10_000_000_000) / 1_000_000
}
fn cores(s: &str) -> Option<usize> {
    let mut seen = [false; 512];
    for item in s.split([',', ' ', '\t', '\n']).filter(|s| !s.is_empty()) {
        if item.len() > 7 {
            return None;
        }
        let (a, b) = item.split_once('-').unwrap_or((item, item));
        let (a, b) = (digits(a, 7)? as usize, digits(b, 7)? as usize);
        if a > b || b >= seen.len() {
            return None;
        }
        seen[a..=b].fill(true);
    }
    let n = seen.iter().filter(|&&b| b).count();
    (n > 0).then_some(n)
}
fn opps(s: &str, div: u64, lo: u64, hi: u64, kin: bool) -> String {
    let mut points = BTreeSet::new();
    for word in s.split([' ', '\t', '\n']).filter(|s| !s.is_empty()) {
        match digits(word, 10)
            .map(|v| v / div)
            .filter(|v| (lo..=hi).contains(v))
        {
            Some(v) => {
                points.insert(v);
            }
            None if kin => return String::new(),
            None => continue,
        }
        if kin && points.len() > 256 {
            return String::new();
        }
    }
    let table: Vec<_> = points.into_iter().collect();
    let n = table.len();
    let size = if kin { n } else { n.min(12) };
    (0..size)
        .map(|i| table[if size == n { i } else { i * (n - 1) / 11 }].to_string())
        .collect::<Vec<_>>()
        .join(":")
}
fn cpu(p: &Paths, kin: bool) -> Result<String, ()> {
    let dir = p.cpus().join("cpufreq");
    let mut ids = Vec::new();
    if let Ok(entries) = fs::read_dir(&dir) {
        for entry in entries {
            let entry = entry.map_err(|_| ())?;
            let name = entry.file_name();
            let Some(id) = name.to_str().and_then(|v| v.strip_prefix("policy")) else {
                continue;
            };
            if let Some(i) = digits(id, 3) {
                if id == i.to_string() && entry.path().is_dir() {
                    ids.push(i);
                }
            }
        }
    }
    ids.sort_unstable();
    let mut out = String::new();
    let mut count = 0;
    for id in ids {
        let d = dir.join(format!("policy{id}"));
        let read = |k: &str| number(&d.join(k), if kin { 8_000_000 } else { 20_000_000 });
        let lo = read("cpuinfo_min_freq");
        let hi = read("cpuinfo_max_freq");
        let cap = read("scaling_max_freq");
        let table = node(&d.join("scaling_available_frequencies"));
        if kin {
            let floor = read("scaling_min_freq");
            let list = opps(&table, 1, 100_000, 8_000_000, true);
            let _ = writeln!(out, "{id},{lo},{hi},{cap},{floor},{list}");
            // Do not silently truncate a third cluster into a dual-cluster grant.
            if out.len() > 65536 {
                return Err(());
            }
        } else if lo != 0 && lo <= hi {
            let Some(n) = cores(&node(&d.join("related_cpus")))
                .or_else(|| cores(&node(&d.join("affected_cpus"))))
            else {
                continue;
            };
            let list = opps(&table, 1, lo, hi, false);
            let _ = writeln!(out, "cpu_{id}={n},{lo},{hi},{cap},{list}");
            count += 1;
            if count == 8 {
                break;
            }
        }
    }
    Ok(out)
}

#[derive(Default)]
struct Gpu {
    kind: &'static str,
    model: String,
    table: String,
    cap: u64,
    floor: u64,
    locked: bool,
    indexed: bool,
}
fn dirs(base: &Path, filter: impl Fn(&str) -> bool) -> Vec<PathBuf> {
    let mut v: Vec<_> = fs::read_dir(base)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| {
            e.file_name()
                .to_str()
                .is_some_and(|s| !s.starts_with('.') && filter(s))
        })
        .map(|e| e.path())
        .filter(|p| p.is_dir())
        .collect();
    v.sort();
    v
}
fn kgsl(root: &Path, d: &Path, kin: bool) -> Gpu {
    let mut dev = d.join("devfreq");
    if !dev.is_dir() {
        if let Ok(parent) = d.canonicalize() {
            for alias in dirs(&root.join("sys/class/devfreq"), |s| s.ends_with("kgsl-3d0")) {
                if alias
                    .canonicalize()
                    .is_ok_and(|p| p != parent && p.starts_with(&parent))
                {
                    dev = alias;
                    break;
                }
            }
        }
    }
    let mut g = Gpu {
        kind: "kgsl",
        ..Gpu::default()
    };
    for (path, div) in [
        (d.join("gpu_available_frequencies"), 1_000_000),
        (dev.join("available_frequencies"), 1_000_000),
        (d.join("freq_table_mhz"), 1),
    ] {
        g.table = opps(&node(&path), div, 1, 10000, kin);
        if !g.table.is_empty() {
            break;
        }
    }
    g.cap = mhz(&dev.join("max_freq"));
    if g.cap == 0 {
        g.cap = mhz(&d.join("max_gpuclk"));
    }
    if g.cap == 0 {
        g.cap = number(&d.join("max_clock_mhz"), 10000);
    }
    if kin {
        g.locked = ![
            dev.join("max_freq"),
            d.join("max_gpuclk"),
            d.join("max_clock_mhz"),
            d.join("max_pwrlevel"),
        ]
        .iter()
        .any(|p| {
            p.metadata()
                .is_ok_and(|m| m.is_file() && m.mode() & 0o222 != 0)
        });
        g.floor = mhz(&dev.join("min_freq"))
            .max(mhz(&d.join("min_gpuclk")))
            .max(number(&d.join("min_clock_mhz"), 4000));
    } else {
        let raw = node(&d.join("gpu_model"));
        let label = raw.strip_suffix('\n').unwrap_or(&raw);
        if label.len() <= 96
            && label
                .as_bytes()
                .first()
                .is_some_and(u8::is_ascii_alphanumeric)
            && label
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b" ._(),+/-".contains(&b))
        {
            g.model = label.to_owned();
        }
    }
    g
}
fn mtk_row(row: &str) -> Option<(u64, u64)> {
    let trim = |c| c == ' ' || c == '\t';
    let (index, rest) = row
        .trim_start_matches(trim)
        .strip_prefix('[')?
        .split_once(']')?;
    let tail = rest
        .trim_start_matches(trim)
        .strip_prefix("freq")?
        .trim_start_matches(trim)
        .strip_prefix([':', '='])?
        .trim_start_matches(trim);
    let khz = digits(tail.split([',', ' ', '\t']).next()?, 8)?;
    (1000..=10_000_000)
        .contains(&khz)
        .then_some((digits(index, 4)?, khz))
}
fn ceiling(line: &str) -> Option<u64> {
    let s = line.to_ascii_lowercase();
    let s = s.trim_matches([' ', '\t']).strip_prefix("current")?;
    if !s.starts_with([' ', '_']) {
        return None;
    }
    digits(
        s.trim_start_matches([' ', '_'])
            .strip_prefix("ceiling")?
            .trim_start_matches([' ', '\t'])
            .strip_prefix([':', '='])?
            .trim_start_matches([' ', '\t']),
        10,
    )
}
fn indexed(root: &Path, v2: bool, kin: bool) -> Option<Gpu> {
    let (table, limit) = if v2 {
        (
            "proc/gpufreqv2/stack_working_opp_table",
            "proc/gpufreqv2/limit_table",
        )
    } else {
        (
            "proc/gpufreq/gpufreq_opp_dump",
            "sys/kernel/ged/hal/custom_upbound_gpu_freq",
        )
    };
    let limit = root.join(limit);
    if !limit.is_file() {
        return None;
    }
    let rows: Vec<_> = node(&root.join(table))
        .split('\n')
        .filter_map(mtk_row)
        .collect();
    if rows.is_empty() {
        return None;
    }
    let text = node(&limit);
    let id = if v2 {
        text.split('\n').find_map(ceiling)
    } else {
        single(&text, 4)
    };
    let cap = rows
        .iter()
        .find(|(i, _)| Some(*i) == id)
        .map_or(0, |(_, v)| v / 1000);
    let values = rows
        .iter()
        .map(|(_, v)| v.to_string())
        .collect::<Vec<_>>()
        .join(" ");
    Some(Gpu {
        kind: "mtk",
        table: opps(&values, 1000, 1, 10000, kin),
        cap,
        indexed: true,
        ..Gpu::default()
    })
}
fn gpu(root: &Path, kin: bool) -> Gpu {
    if let Some(g) = indexed(root, true, kin) {
        return g;
    }
    let d = root.join("sys/class/kgsl/kgsl-3d0");
    if d.is_dir() {
        return kgsl(root, &d, kin);
    }
    let base = root.join("sys/class/misc/mali0/device/devfreq");
    let class = root.join("sys/class/devfreq");
    let mut paths = vec![base.clone()];
    paths.extend(dirs(&base, |_| true));
    paths.extend(dirs(&class, |s| s.contains("mali")));
    paths.push(class.join("gpufreq"));
    for d in paths {
        let table = opps(
            &node(&d.join("available_frequencies")),
            1_000_000,
            1,
            10000,
            kin,
        );
        let cap = mhz(&d.join("max_freq"));
        if table.is_empty() && cap == 0 {
            continue;
        }
        let name = d.file_name().and_then(|s| s.to_str()).unwrap_or("");
        let kind = if name == "gpufreq" || name.starts_with("mtk-mali") {
            "mtk"
        } else {
            "mali"
        };
        return Gpu {
            kind,
            table,
            cap,
            ..Gpu::default()
        };
    }
    indexed(root, false, kin).unwrap_or_default()
}

pub(super) fn snapshot(p: &Paths, kin: bool) -> Result<String, ()> {
    let mut out = cpu(p, kin)?;
    let g = gpu(&p.root, kin);
    let max = g.table.rsplit(':').next().unwrap_or("");
    let enabled = !g.locked && !max.is_empty() && (g.indexed || g.cap != 0);
    if kin {
        // The only non-CPU line is a fixed-width header, never shell code.
        return Ok(format!(
            "{}|{}|{}|{}|{}|{}|{}\n{out}",
            g.kind,
            u8::from(enabled),
            if max.is_empty() { "0" } else { max },
            g.cap,
            g.floor,
            u8::from(g.locked),
            g.table
        ));
    }
    if !g.kind.is_empty() {
        let _ = writeln!(out, "gpu_kind={}", g.kind);
    }
    if enabled {
        out.push_str("gpu_tunable=1\n");
    }
    if !g.model.is_empty() {
        let _ = writeln!(out, "gpu_model={}", g.model);
    }
    if !max.is_empty() {
        let _ = writeln!(out, "gpu_max_mhz={max}");
    }
    if g.cap != 0 {
        let _ = writeln!(out, "gpu_cap_mhz={}", g.cap);
    }
    if !g.table.is_empty() {
        let _ = writeln!(out, "gpu_opps_mhz={}", g.table);
    }
    Ok(out)
}
pub(crate) fn ai_probe(p: &Paths, args: &[OsString]) -> i32 {
    use std::io::{self, Write};
    let kin = match args {
        [kind] if kind == "kin" => true,
        [kind] if kind == "context" => false,
        _ => {
            eprintln!("E/BAD_ARGS");
            return 1;
        }
    };
    match snapshot(p, kin) {
        Ok(rows) if io::stdout().lock().write_all(rows.as_bytes()).is_ok() => 0,
        _ => {
            eprintln!("E/READ");
            4
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn strict_tables_and_legacy_sampler() {
        assert_eq!(cores("0-3,2,5 5\n"), Some(5));
        assert_eq!(cores("0-512"), None);
        let rows = (1..=257)
            .map(|i| i.to_string())
            .collect::<Vec<_>>()
            .join(" ");
        assert_eq!(
            opps(&rows, 1, 1, 257, false),
            "1:24:47:70:94:117:140:163:187:210:233:257"
        );
        assert!(opps(&rows, 1, 1, 257, true).is_empty());
        assert!(opps("2 3 x", 1, 1, 3, true).is_empty());
        assert_eq!(opps("2 1 x 2", 1, 1, 3, false), "1:2");
        assert_eq!(mtk_row(" [3] freq = 603000, x"), Some((3, 603000)));
        assert_eq!(ceiling("CURRENT_ceiling : 3"), Some(3));
        assert_eq!(ceiling("DEBUG ceiling : 3"), None);
    }
}
