// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0
//! Read-only R3 per-application caps and Kin profile admission.
//!
//! This module deliberately does not write a node, retain foreground evidence,
//! or turn a missing observation into a limit.  The caller still owns scene,
//! focus, game and manual-mode arbitration; this is only the bounded,
//! hardware-aware input for that arbitration.

use crate::config::Config;
use sf_device::{Engine, GpuSnapshot, Policy};
use std::collections::BTreeMap;
use std::fs::{self, File};
use std::io::{self, Read};
use std::os::unix::fs::MetadataExt;
use std::path::Path;

const AI_PKG_LEN: usize = 256;
const AI_MAX_ROWS: usize = 512;
const AI_MAX_FILE: usize = 256 * 1024;
const AI_LINE_LEN: usize = AI_PKG_LEN + 16;
const AI_CPU_MIN: i64 = 35;
const AI_GPU_MIN: i64 = 30;
const GPU_MHZ: i64 = 1_000_000;

const PROFILE_IDS: [&str; 8] = [
    "balance", "performance", "powersave", "fast", "video", "social", "reading", "music",
];

/// A parsed, downward-only overlay.  Zero means "no independently validated
/// override" for that axis, matching the C `struct ai_app_cap` contract.
#[derive(Clone, Debug, Default)]
pub struct Overrides {
    caps: BTreeMap<String, [i64; 3]>,
    profile_valid: bool,
    pub(crate) verified: bool,
}

impl Overrides {
    /// Load only stable regular files and validate a selected Kin profile
    /// against the Engine's read-only topology.  An unavailable optional AI
    /// file or an unusable profile is represented by an empty/false result;
    /// neither case is permission to guess a value or to fail open.
    pub fn load(
        p: &crate::Paths,
        c: &crate::config::Config,
        engine: &Engine,
    ) -> io::Result<Self> {
        let rows = selected_caps_file(c).and_then(|name| {
            let path = p.data.join(name);
            if matches!(path.symlink_metadata(), Err(e) if e.kind() == io::ErrorKind::NotFound) {
                Some(BTreeMap::new())
            } else {
                let bytes = read_stable(&path)?;
                parse_caps(&bytes)
            }
        });
        let verified = rows.is_some();
        let profile_valid = validate_profile(c, engine);
        Ok(Self { caps: rows.unwrap_or_default(), profile_valid, verified })
    }

    /// Return the exact package row in big/other/gpu order.  Package suffixes,
    /// malformed names and absent rows intentionally produce no override.
    pub fn limits(&self, package: &str) -> [i64; 3] {
        if !valid_ai_package(package) {
            return [0; 3];
        }
        self.caps.get(package).copied().unwrap_or([0; 3])
    }

    /// Whether the selected profile is both syntactically selected by Config
    /// and admissible on the currently observed two-domain hardware.
    pub fn profile_ok(&self) -> bool {
        self.profile_valid
    }
}

/// `Config::smart` is not sufficient here: it is intentionally
/// case-insensitive, while the R3 control-key contract accepts only the exact
/// `cap`/`smart` values and rejects duplicate authenticated keys.
fn selected_caps_file(c: &Config) -> Option<&'static str> {
    if !c.fields.contains("STRATEGY") {
        return Some("ai_app_caps_cap.conf");
    }
    match c.fields.get("STRATEGY") {
        Some("cap") => Some("ai_app_caps_cap.conf"),
        Some("smart") => Some("ai_app_caps.conf"),
        _ => None,
    }
}

fn valid_ai_package(s: &str) -> bool {
    let b = s.as_bytes();
    if b.is_empty() || b.len() >= AI_PKG_LEN || b[0] == b'.' || b[b.len() - 1] == b'.' {
        return false;
    }
    let mut dot = false;
    for i in 0..b.len() {
        match b[i] {
            b'.' => {
                if i > 0 && b[i - 1] == b'.' {
                    return false;
                }
                dot = true;
            }
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'_' => {}
            _ => return false,
        }
    }
    dot
}

fn same_stamp(a: &fs::Metadata, b: &fs::Metadata) -> bool {
    a.dev() == b.dev()
        && a.ino() == b.ino()
        && a.size() == b.size()
        && a.mtime() == b.mtime()
        && a.mtime_nsec() == b.mtime_nsec()
        && a.ctime() == b.ctime()
        && a.ctime_nsec() == b.ctime_nsec()
}

/// Read a data file with the same no-follow/stable-snapshot rule as the R3
/// loader.  Optional-file failures are intentionally indistinguishable from
/// an empty table to the caller.
fn read_stable(path: &Path) -> Option<Vec<u8>> {
    let before = fs::symlink_metadata(path).ok()?;
    if !before.is_file() || before.len() > AI_MAX_FILE as u64 {
        return None;
    }

    // `open_read` carries O_NOFOLLOW|O_NONBLOCK|O_CLOEXEC.  It is the same
    // bounded reader used by the rest of the runtime and never follows the
    // final component of a replaced caps file.
    let mut file: File = crate::open_read(path).ok()?;
    let fd_before = file.metadata().ok()?;
    if !fd_before.is_file() || !same_stamp(&before, &fd_before) {
        return None;
    }

    let mut bytes = Vec::new();
    if Read::by_ref(&mut file)
        .take((AI_MAX_FILE + 1) as u64)
        .read_to_end(&mut bytes)
        .is_err()
        || bytes.len() > AI_MAX_FILE
    {
        return None;
    }

    let fd_after = file.metadata().ok()?;
    let path_after = fs::symlink_metadata(path).ok()?;
    if !same_stamp(&before, &fd_after) || !same_stamp(&before, &path_after) {
        return None;
    }
    Some(bytes)
}

#[cfg(test)]
fn read_caps(path: &Path) -> BTreeMap<String, [i64; 3]> {
    let Some(bytes) = read_stable(path) else {
        return BTreeMap::new();
    };
    parse_caps(&bytes).unwrap_or_default()
}

/// `None` means the complete table is unusable (currently only an excess of
/// valid rows); malformed individual lines are ignored exactly as in
/// `ai_app_read`.
fn parse_caps(bytes: &[u8]) -> Option<BTreeMap<String, [i64; 3]>> {
    if bytes.len() > AI_MAX_FILE {
        return Some(BTreeMap::new());
    }
    let mut rows = BTreeMap::new();
    let mut start = 0usize;
    for end in 0..=bytes.len() {
        if end != bytes.len() && bytes[end] != b'\n' {
            continue;
        }
        let line = &bytes[start..end];
        if line.len() <= AI_LINE_LEN {
            if let Some((pkg, cap)) = parse_cap_line(line) {
                if !rows.contains_key(&pkg) && rows.len() >= AI_MAX_ROWS {
                    return None;
                }
                // Last valid row wins, including an explicit 0:0:0 row.
                rows.insert(pkg, cap);
            }
        }
        start = end.saturating_add(1);
    }
    Some(rows)
}

fn parse_cap_line(mut line: &[u8]) -> Option<(String, [i64; 3])> {
    if line.last() == Some(&b'\r') {
        line = &line[..line.len() - 1];
    }
    let eq = line.iter().position(|&b| b == b'=')?;
    let pkg = &line[..eq];
    let pkg = std::str::from_utf8(pkg).ok()?;
    if !valid_ai_package(pkg) { return None; }

    let mut pos = eq + 1;
    let mut out = [0i64; 3];
    for (axis, slot) in out.iter_mut().enumerate() {
        let begin = pos;
        let mut value = 0i64;
        while pos < line.len() && line[pos].is_ascii_digit() {
            // The C parser rejects a fourth digit before consuming it.
            if pos - begin == 3 {
                return None;
            }
            if pos > begin && line[begin] == b'0' {
                return None;
            }
            value = value * 10 + i64::from(line[pos] - b'0');
            pos += 1;
        }
        if pos == begin {
            return None;
        }
        let minimum = if axis == 2 { AI_GPU_MIN } else { AI_CPU_MIN };
        if value != 0 && (value < minimum || value > 100) {
            return None;
        }
        *slot = value;
        if axis < 2 {
            if pos >= line.len() || line[pos] != b':' {
                return None;
            }
            pos += 1;
        }
    }
    if pos != line.len() {
        return None;
    }
    Some((pkg.to_owned(), out))
}

fn profile_id_known(id: &str) -> bool {
    PROFILE_IDS.contains(&id)
}

/// Validate the complete selected profile.  A profile with one bad explicit
/// axis is disabled as a whole; partial activation would make a malformed
/// configuration look successful and could otherwise guess a hardware OPP.
fn validate_profile(c: &Config, engine: &Engine) -> bool {
    if c.profile_id.is_empty() || !profile_id_known(&c.profile_id) {
        return false;
    }
    let Ok(policies) = engine.topology() else {
        return false;
    };
    // A CPU-only profile remains admissible on a device without a GPU
    // snapshot; the C profile_live path simply leaves that axis unchanged.
    // If a GPU value is explicitly selected, failure to obtain its table is a
    // hard denial rather than a guessed MHz value.
    let gpu = if c.profile[2] > 0 {
        match engine.gpu() {
            Ok(Some(gpu)) => Some(gpu),
            _ => return false,
        }
    } else {
        None
    };
    profile_hardware_ok(c, &policies, gpu.as_ref())
}

pub(crate) fn profile_hardware_ok(c: &Config, policies: &[Policy], gpu: Option<&GpuSnapshot>) -> bool {
    // R3 profile_live is deliberately restricted to exactly one LITTLE and one
    // BIG policy.  Do not infer axes from policy numbering or from a missing
    // frequency table.
    if policies.len() != 2 {
        return false;
    }
    let little = policies.iter().find(|p| p.tier == 3);
    let big = policies.iter().find(|p| p.tier == 0);
    let (Some(little), Some(big)) = (little, big) else {
        return false;
    };

    if c.profile[0] > 0 && !valid_cpu_opp(c.profile[0], little) {
        return false;
    }
    if c.profile[1] > 0 && !valid_cpu_opp(c.profile[1], big) {
        return false;
    }
    if c.profile[2] > 0 {
        let Some(gpu) = gpu else { return false };
        let Some(hz) = c.profile[2].checked_mul(GPU_MHZ) else {
            return false;
        };
        let floor = gpu.min_hz.unwrap_or(gpu.hw_min).max(gpu.hw_min);
        if hz <= floor || hz > gpu.hw_max || !gpu.frequencies.contains(&hz) {
            return false;
        }
    }
    true
}

fn valid_cpu_opp(limit: i64, policy: &Policy) -> bool {
    limit > policy.hw_min
        && limit <= policy.hw_max
        && policy.frequencies.contains(&limit)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::Fields;
    use std::fs;
    use std::os::unix::fs::symlink;

    #[test]
    fn ai_parser_matches_strict_r3_rows() {
        let raw = b"com.example.app=35:40:30\r\n\
com.example.app=55:75:45\n\
com.example.app=55:75:29\n\
com.example.ok=0:0:100\n\
com.example..bad=35:35:30\n\
com.example.app:remote=35:35:30\n";
        let rows = parse_caps(raw).unwrap();
        assert_eq!(rows.get("com.example.app"), Some(&[55, 75, 45]));
        assert_eq!(rows.get("com.example.ok"), Some(&[0, 0, 100]));
        assert_eq!(rows.len(), 2);
    }

    #[test]
    fn ai_parser_rejects_oversized_valid_table_and_nofollow() -> io::Result<()> {
        let mut raw = Vec::new();
        for i in 0..=AI_MAX_ROWS {
            raw.extend_from_slice(format!("com.example.p{i}=35:35:30\n").as_bytes());
        }
        assert!(parse_caps(&raw).is_none());

        let dir = std::env::temp_dir().join(format!("sf-overrides-{}", std::process::id()));
        let real = dir.join("real");
        let link = dir.join("caps");
        fs::create_dir_all(&dir)?;
        fs::write(&real, b"com.example.app=35:35:30\n")?;
        symlink(&real, &link)?;
        assert!(read_caps(&link).is_empty());
        fs::remove_file(&link)?;
        fs::remove_file(&real)?;
        fs::remove_dir(&dir)
    }

    fn policy(tier: usize, min: i64, max: i64, freqs: &[i64]) -> Policy {
        Policy {
            id: tier as u32,
            members: 1,
            tier,
            hw_min: min,
            hw_max: max,
            opps: String::new(),
            frequencies: freqs.to_vec(),
            boost: Vec::new(),
        }
    }

    #[test]
    fn kin_profile_requires_two_real_domains_and_exact_opps() {
        let cfg = Config::parse(Fields::parse(
            "KIN_PROFILE_active=fast\nKIN_PROFILE_fast_little=200000\nKIN_PROFILE_fast_big=400000\n",
        ));
        let good = [
            policy(3, 100000, 300000, &[100000, 200000, 300000]),
            policy(0, 100000, 500000, &[100000, 300000, 400000, 500000]),
        ];
        assert!(profile_hardware_ok(&cfg, &good, None));

        let bad_opp = [
            policy(3, 100000, 300000, &[100000, 300000]),
            good[1].clone(),
        ];
        assert!(!profile_hardware_ok(&cfg, &bad_opp, None));

        let extra = [good[0].clone(), good[1].clone(), good[1].clone()];
        assert!(!profile_hardware_ok(&cfg, &extra, None));
    }

    #[test]
    fn invalid_strategy_cannot_authorize_a_caps_file() {
        let duplicate = Config::parse(Fields::parse("STRATEGY=smart\nSTRATEGY=cap\n"));
        assert!(selected_caps_file(&duplicate).is_none());
        let absent = Config::parse(Fields::default());
        assert_eq!(selected_caps_file(&absent), Some("ai_app_caps_cap.conf"));
        assert!(!valid_ai_package("com.example.app:remote"));
        assert!(!valid_ai_package("com..example.app"));
    }
}
