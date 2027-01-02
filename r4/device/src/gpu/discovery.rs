// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0
//! Fallback telemetry only. No Node, write path, control ID or journal row is
//! constructed here. Reopen each scalar on every sample, including cache hits.
use super::{mtk_table, Engine, LIMIT, MHZ, MTK, OLD, OPP};
use crate::fs::{decimal, invalid, Id, Reader};
use std::io;

const DF: &str = "/sys/class/devfreq";
const KG: &str = "/sys/class/kgsl/kgsl-3d0";
const MTK_GPU: &str = "/proc/gpufreqv2/gpu_working_opp_table";
const MTK_DUMP: &str = "/proc/gpufreqv2/gpufreq_opp_dump";
const MIN_HZ: i64 = 10 * MHZ;

/// Separate from GpuSnapshot by construction: this cannot be passed to apply_gpu.
#[derive(Debug)]
pub struct ObservedGpu {
    pub hint: String,
    pub steps: Vec<i64>,
    pub limit_hz: Option<i64>,
    pub current_hz: Option<i64>,
    pub asleep: bool,
    pub inactive: bool,
}

fn gpu_name(s: &str) -> bool {
    if s.is_empty() || s.len() > 80 || !s.is_ascii() {
        return false;
    }
    let lower = s.to_ascii_lowercase();
    let leaf = match lower.split_once('.') {
        Some((addr, leaf))
            if (4..=16).contains(&addr.len()) && addr.bytes().all(|c| c.is_ascii_hexdigit()) =>
        {
            leaf
        }
        Some(_) => return false,
        None => lower.as_str(),
    };
    let leaf = leaf
        .strip_prefix("qcom,")
        .or_else(|| leaf.strip_prefix("arm,"))
        .or_else(|| leaf.strip_prefix("mediatek,"))
        .unwrap_or(leaf);
    matches!(
        leaf,
        "gpu"
            | "gpu0"
            | "gpu1"
            | "gpufreq"
            | "mtk-mali"
            | "mtk-gpu"
            | "mali"
            | "mali0"
            | "mali1"
            | "kgsl-3d0"
            | "adreno"
            | "immortalis"
            | "mali-gpu"
            | "panfrost" | "panthor" | "pvr" | "pvrsrvkm" | "vivante"
            | "etnaviv" | "lima" | "g3d" | "mfg"
    )
}

// The entire table has to fit one plausible unit. Mixed values, bandwidth
// counters, truncated tables and a lone clock do not constitute a GPU OPP table.
fn table(raw: &str, mhz: bool) -> Option<(Vec<i64>, i64)> {
    let mut v = Vec::new();
    for field in raw
        .split(|c: char| c == ',' || c.is_ascii_whitespace())
        .filter(|s| !s.is_empty())
    {
        if v.len() >= 256 {
            return None;
        }
        v.push(decimal(field).ok()?);
    }
    v.sort_unstable_by(|a, b| b.cmp(a));
    v.dedup();
    if v.len() < 2 || v.len() > 128 {
        return None;
    }
    if v[0] > v.last()?.saturating_mul(128) {
        return None;
    }
    let scale = if mhz || v[0] < 10_000 {
        MHZ
    } else if v[0] < MIN_HZ {
        1000
    } else {
        1
    };
    for n in &mut v {
        *n = n.checked_mul(scale)?;
        if !(MIN_HZ..=LIMIT).contains(n) {
            return None;
        }
    }
    Some((v, scale))
}

fn clock(d: &Reader, name: &str, scale: i64, peak: i64) -> Option<i64> {
    d.number(name)
        .ok()?
        .checked_mul(scale)
        .filter(|v| (MIN_HZ..=peak).contains(v))
}

// Like KTU, also check the driver's exact name attribute for generic aliases.
// Do not open arbitrary hint paths or accept interconnect/bus monitors.
fn safe_leaf(name:&str)->bool {
    let lower=name.to_ascii_lowercase();
    !name.is_empty() && name.len()<=80 && name.as_bytes()[0].is_ascii_alphanumeric()
        && !name.contains("..") && name.bytes().all(|b|b.is_ascii_alphanumeric()||b"-_.,".contains(&b))
        && !["bus","ddr","memlat","bwmon","gpubw","gpu_bw","llcc","ufshci","interconnect","gpu-bw"].iter()
            .any(|v|lower.contains(v))
}
fn devfreq(d: Reader, name: &str) -> Option<(Id, ObservedGpu)> {
    let identity=d.text("name",127).ok();
    if let Some(id)=identity.as_deref().map(str::trim) {
        if !safe_leaf(id) || (!gpu_name(name) && !gpu_name(id)){return None;}
    } else if !gpu_name(name) {return None;}
    let (steps, scale) = table(&d.text("available_frequencies", 8192).ok()?, false)?;
    let current_hz = clock(&d, "cur_freq", scale, steps[0]);
    let limit_hz = clock(&d, "max_freq", scale, steps[0]);
    let id = d.identity().ok()?;
    Some((
        id,
        ObservedGpu {
            hint: name.into(),
            asleep:false,inactive:false,
            steps,
            current_hz,
            limit_hz,
        },
    ))
}

impl Engine {
    fn discover_devfreq(&self, hint: &str) -> io::Result<Option<ObservedGpu>> {
        let open = |name: &str| devfreq(self.root.reader(&format!("{DF}/{name}")).ok()?, name);
        if safe_leaf(hint) && !matches!(hint,"none"|"opp"|"kgsl") {
            if let Some((_, v)) = open(hint) {
                return Ok(Some(v));
            }
        }
        let mut unique: Option<(Id, ObservedGpu)> = None;
        for name in self.root.reader(DF)?.entry_names(128)? {
            if !safe_leaf(&name) {
                continue;
            }
            let Some((id, v)) = open(&name) else {
                continue;
            };
            if let Some((prev, _)) = &unique {
                // Multiple genuine GPUs cannot be disambiguated by clock speed.
                if *prev != id {
                    return Err(invalid());
                }
            } else {
                unique = Some((id, v));
            }
        }
        Ok(unique.map(|(_, v)| v))
    }

    fn indexed_display(&self,cached:&str) -> Option<ObservedGpu> {
        // STACK and GPU may be different domains. Never apply the stack limit
        // index to a GPU-domain table or to an unlabelled vendor dump.
        for path in [OPP, MTK_GPU, MTK_DUMP, OLD] {
            let Ok(text) = self.root.text(path, 32768) else {
                continue;
            };
            let Ok((steps, ids)) = mtk_table(&text, false).or_else(|_| mtk_table(&text, true))
            else {
                continue;
            };
            if steps.len() < 2 || steps.last().is_none_or(|v| *v < MIN_HZ) {
                continue;
            }
            let mut live=if path==OPP || path==MTK_GPU {
                let limits=if path==OPP {self.root.text(MTK,16384).unwrap_or_default()} else {String::new()};
                self.mtk_readings(path,&steps,&ids,&limits)
            } else {Default::default()};
            let mut hint="opp".to_owned();
            if cached!="opp" {
                if let Some(peer)=self.gpu_peer(cached,&steps) {
                    hint=peer.hint;
                    if let Some(hz)=peer.current_hz.filter(|v|steps.contains(v)) {
                        if !live.suppress_clock {live.current=Some(hz);}
                        live.asleep=false;live.inactive=false;
                    }
                    if path!=OPP || live.no_summary {live.limit=live.limit.or(peer.limit_hz);}
                }
            }
            return Some(ObservedGpu {hint,steps,limit_hz:live.limit,current_hz:live.current,asleep:live.asleep,inactive:live.inactive});
        }
        None
    }

    fn kgsl_table(&self) -> Option<ObservedGpu> {
        let kg = self.root.reader(KG).ok()?;
        for (key, mhz) in [
            ("gpu_available_frequencies", false),
            ("freq_table_mhz", true),
        ] {
            let Some((steps, _)) = kg.text(key, 8192).ok().and_then(|s| table(&s, mhz)) else {
                continue;
            };
            let limit_hz = clock(&kg, "max_gpuclk", 1, steps[0])
                .or_else(|| clock(&kg, "max_clock_mhz", MHZ, steps[0]));
            let current_hz = self.adreno_live_hz(steps[0]);
            return Some(ObservedGpu {
                hint: "kgsl".into(),
                asleep:false,inactive:false,
                steps,
                limit_hz,
                current_hz,
            });
        }
        None
    }

    // Read-only cross-check. A level index is meaningful only if the original
    // KGSL frequency list is strictly descending with the advertised count.
    pub(super) fn kgsl_visible(&self,g:&super::GpuSnapshot,limit:Option<i64>)->Option<i64>{
        let Some(d)=self.root.reader(KG).ok() else {return limit;};
        let Ok(count)=d.number("num_pwrlevels") else {return limit;};
        let raw=d.text("gpu_available_frequencies",8192).ok()?;
        let exact=count==g.frequencies.len() as i64 && count>=2 && raw.split_ascii_whitespace()
            .map(|v|decimal(v).ok()).eq(g.frequencies.iter().copied().map(Some));
        if !exact {return if g.axis==super::GpuAxis::PwrLevel {None} else {limit};}
        let mut cap=limit?;
        for k in ["thermal_pwrlevel","max_pwrlevel"] {
            if let Some(id)=crate::fs::optional(d.number(k)).ok()? {
                cap=cap.min(*g.frequencies.get(usize::try_from(id).ok()?)?);
            }
        }
        if let Ok(hz)=self.root.number(&format!("{KG}/gmu/dcvs/aggregated_max_gpuclk")) {
            if g.frequencies.contains(&hz) {cap=cap.min(hz);}
        }
        Some(cap)
    }

    pub(super) fn adreno_live_hz(&self, peak: i64) -> Option<i64> {
        self.root
            .reader(KG)
            .ok()
            .and_then(|d| {
                clock(&d, "gpuclk", 1, peak).or_else(|| clock(&d, "gpu_cur_freq", 1, peak))
            })
            .or_else(|| {
                clock(
                    &self.root.reader(&format!("{KG}/devfreq")).ok()?,
                    "cur_freq",
                    1,
                    peak,
                )
            })
    }

    /// Some MTK kernels expose the same clock through devfreq. Only combine
    /// two readings when the entire normalized OPP domain is identical.
    pub fn gpu_peer(&self, hint: &str, steps: &[i64]) -> Option<ObservedGpu> {
        if hint == "none" {
            return None;
        }
        let v = self.discover_devfreq(hint).ok().flatten()?;
        (v.steps == steps).then_some(v)
    }

    /// Only for the foreground status CLI when normal discovery returned no
    /// GPU. Hints are bounded leaf names, never paths, and carry no authority.
    pub fn gpu_observe(&self, hint: &str) -> Option<ObservedGpu> {
        if hint == "none" || self.journal.rows.iter().any(|r| !r.cpu && !r.obsolete()) {
            return None;
        }
        if let Some(v) = self.indexed_display(hint) {return Some(v);}
        if hint!="kgsl" {
            if let Some(v)=self.discover_devfreq(hint).ok().flatten(){return Some(v);}
        }
        if let Some(mut v) = self.kgsl_table() {
            if (v.limit_hz.is_none() || v.current_hz.is_none()) && hint != "kgsl" {
                if let Some(peer) = self
                    .gpu_peer(hint, &v.steps)
                    .filter(|p| p.hint.ends_with("kgsl-3d0"))
                {
                    v.limit_hz = v.limit_hz.or(peer.limit_hz);
                    v.current_hz = v.current_hz.or(peer.current_hz);
                    v.hint = peer.hint;
                }
            }
            return Some(v);
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn identities_and_units_are_bounded() {
        for s in [
            "gpu",
            "8ABC0000.mali",
            "mali0",
            "deadbeef.qcom,kgsl-3d0",
            "immortalis",
        ] {
            assert!(gpu_name(s));
        }
        for s in [
            "../gpu",
            "gpu/cur_freq",
            "kgsl-busmon",
            "soc.gpu",
            "gpu_bw",
            "memlat",
            "gpu-llcc",
            "mali-ufshci",
            "e0000.gpu-bwmon",
        ] {
            assert!(!gpu_name(s));
        }
        for v in ["300 600 300", "300000 600000", "600000000,300000000"] {
            assert_eq!(table(v, false).unwrap().0, [600_000_000, 300_000_000]);
        }
        for v in [
            "0 600",
            "42 42",
            "-2 888",
            "600 300000000",
            "300 bad 600",
            "18446744073709551616 300",
        ] {
            assert!(table(v, false).is_none());
        }
    }
}
