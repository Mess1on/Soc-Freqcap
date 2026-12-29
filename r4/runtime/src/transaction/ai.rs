// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0
//! Typed AI edits only. No generic replacement body or filename is accepted.
//! The caller validates the rendered plan and renews the Kin grant between
//! calls. Publication rebuilds that plan from the same locked destination.
use super::{ai_probe, error, invalid, io, lifecycle, write_error, Error, Kind, Paths, Target};
use crate::config::Config;
use std::fmt::Write;
use std::io::Read;
use std::os::unix::fs::MetadataExt;

fn number(s: &str, min: i64, max: i64) -> bool {
    s.parse::<i64>()
        .is_ok_and(|n| (min..=max).contains(&n) && n.to_string() == s)
}
fn caps(s: &str) -> bool {
    let mut fields = s.split(':');
    [35, 35, 30].into_iter().all(|min| {
        fields
            .next()
            .is_some_and(|n| n == "0" || number(n, min, 100))
    }) && fields.next().is_none()
}
fn app(raw: &str, pkg: &str, expected: &str, value: &str) -> Result<String, Error> {
    if !crate::scene_tx::package_ok(pkg) || !caps(expected) || !caps(value) {
        return Err(error(1, "BAD_ARGS"));
    }
    if expected.rsplit_once(':').map(|v| v.0) != value.rsplit_once(':').map(|v| v.0) {
        return Err(error(8, "AI_CPU"));
    }
    let mut found = false;
    let mut out = String::new();
    let prefix = format!("{pkg}=");
    for row in raw.split_inclusive('\n') {
        if let Some(rest) = row.strip_prefix(&prefix) {
            let s = rest.strip_suffix('\n').unwrap_or(rest);
            let old = s.strip_suffix('\r').unwrap_or(s);
            if found || old != expected {
                return Err(error(8, "AI_STALE"));
            }
            found = true;
            if value != "0:0:0" {
                out.push_str(&prefix);
                out.push_str(value);
                out.push_str(&rest[old.len()..]);
            }
        } else {
            out.push_str(row);
        }
    }
    if !found {
        if expected != "0:0:0" {
            return Err(error(8, "AI_STALE"));
        }
        if value != "0:0:0" {
            if !out.is_empty() && !out.ends_with('\n') {
                out.push('\n');
            }
            let _ = writeln!(out, "{prefix}{value}");
        }
    }
    Ok(out)
}

fn allowed(op: &str, target: &str, key: &str, val: &str, only: bool) -> bool {
    match op {
        "gpu" => {
            only && key == "AI_CAP_GPU_PCT"
                && val
                    .split_once(':')
                    .is_some_and(|(a, b)| number(a, 1, 100) && number(b, 30, 100))
        }
        "learning" => match key {
            "FSM_BATTERY_BIAS" | "FSM_LEARN_RATE" => number(val, 0, 1000),
            "FSM_LEARN_PROGRESS" => number(val, -1, 1000),
            _ => false,
        },
        "state" => {
            let suffix = match target {
                "deep_idle" => "DEEP",
                "light_idle" => "LIGHT",
                "moderate" => "MOD",
                "heavy" => "HEAVY",
                "sustained" => "SUSTAIN",
                _ => return false,
            };
            let gpu = key == format!("FSM_GPU_{suffix}");
            (gpu || key == format!("FSM_CPU_{suffix}_OTHER")
                || key == format!("FSM_CPU_{suffix}_BIG"))
                && ((val == "0" && target != "sustained")
                    || number(val, if gpu { 1 } else { 10 }, 100))
        }
        "category" => {
            matches!(target, "video" | "social" | "news" | "reading" | "audio")
                && match key.strip_prefix(target) {
                    Some("_cpu_little" | "_cpu_big") => number(val, 10, 100),
                    Some("_gpu") => number(val, 0, 100),
                    _ => false,
                }
        }
        "profile" => {
            if !matches!(
                target,
                "balance"
                    | "performance"
                    | "powersave"
                    | "fast"
                    | "video"
                    | "social"
                    | "reading"
                    | "music"
            ) {
                return false;
            }
            if key == "KIN_PROFILE_active" {
                return only && (val == "off" || val == target);
            }
            matches!(
                key.strip_prefix(&format!("KIN_PROFILE_{target}_")),
                Some("little" | "big" | "gpu")
            ) && number(val, 1, 9_999_999)
        }
        _ => false,
    }
}
fn rewrite(raw: &str, op: &str, args: &[&str]) -> Result<String, Error> {
    let fixed = matches!(op, "learning" | "gpu");
    let (target, pairs) = if fixed {
        ("", args)
    } else {
        let (name, rest) = args.split_first().ok_or_else(|| error(1, "BAD_ARGS"))?;
        (*name, rest)
    };
    if !(1..=3).contains(&pairs.len()) {
        return Err(error(1, "BAD_ARGS"));
    }
    let mut keys = Vec::new();
    for kv in pairs {
        let (k, v) = kv.split_once('=').ok_or_else(|| error(1, "BAD_ARGS"))?;
        if keys.contains(&k) || !allowed(op, target, k, v, pairs.len() == 1) {
            return Err(error(1, "BAD_KEY"));
        }
        keys.push(k);
    }
    let mut out = String::new();
    let mut seen = [false; 3];
    for line in raw.split_terminator('\n') {
        let field = line.split_once('=').map_or("", |(k, _)| k);
        let mut key = if fixed {
            field.trim_start_matches([' ', '\t'])
        } else if op == "profile" {
            field
        } else {
            field.trim_matches([' ', '\t'])
        }
        .to_string();
        if op == "category" {
            if let Some(idx) = key.find('_') {
                key[..idx].make_ascii_lowercase();
            }
        }
        if let Some(i) = keys.iter().position(|k| *k == key) {
            if fixed && !seen[i] {
                let _ = writeln!(out, "{}", pairs[i]);
                seen[i] = true;
            }
        } else {
            let _ = writeln!(out, "{line}");
        }
    }
    for (i, kv) in pairs.iter().enumerate() {
        if !seen[i] {
            let _ = writeln!(out, "{kv}");
        }
    }
    Ok(out)
}

// Repeat the native liveness check after staging. A frame may advance during
// the second Shell authorization but a different owner or generation cannot.
fn live(
    p: &Paths,
    probe: &str,
    generation: &str,
    hw: &str,
    mode: &str,
    gpu: bool,
    status: &str,
) -> bool {
    if lifecycle::paused(p)
        || lifecycle::blocked(p)
        || !ai_probe::snapshot(p, true).is_ok_and(|s| s.trim_end_matches('\n') == hw)
    {
        return false;
    }
    // Mirrors also have a synthetic owner and must pass the production checks.
    let path = p.status();
    let Ok(meta) = path.symlink_metadata() else {
        return false;
    };
    let Ok(now) = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH) else {
        return false;
    };
    let age = (now.as_secs() as i64).saturating_sub(meta.mtime());
    if !(0..=15).contains(&age) || !meta.is_file() {
        return false;
    }
    let unique = |name: &str| {
        let mut it = status.split('\n').filter_map(|l| l.strip_prefix(name));
        let first = it.next()?;
        it.next().is_none().then_some(first)
    };
    let stamp = format!(
        "{mode} {} {}",
        unique("pid=").unwrap_or(""),
        unique("kin_loaded=").unwrap_or("")
    );
    stamp == probe
        && unique("kin_protocol=") == Some("3")
        && unique("telemetry_ms=").is_some_and(|n| number(n, 0, 15_000 - age * 1000))
        && unique("kin_tune_axes=") == Some("1")
        && unique("kin_fresh=") == Some("1")
        && unique("screen=") == Some("on")
        && unique("state=") == Some("normal")
        && unique("kin_external=") == Some("0")
        && unique("handoff_pending=") == Some("0")
        && (mode != "smart" || unique("smart_tuning_protocol=") == Some("2"))
        && (generation.is_empty() || unique("learn_gen=") == Some(generation))
        && (!gpu || unique("gpu_result=") == Some("matched"))
        && crate::active(p, true).is_some_and(|s| s.trim_end() == probe)
        && crate::read_small(&path, 8192).is_ok_and(|bytes| bytes == status.as_bytes())
        && path
            .symlink_metadata()
            .is_ok_and(|m| super::token(&m) == super::token(&meta))
}

pub(super) fn edit(
    p: &Paths,
    args: &[&str],
    plan: bool,
    input: impl Read,
    guard: impl Fn() -> io::Result<()>,
) -> Result<String, Error> {
    let [ticket, mode, stamp, generation, probe, hw, op, items @ ..] = args else {
        return Err(error(1, "BAD_ARGS"));
    };
    let kin = matches!(*op, "state" | "profile" | "category");
    let stale = || error(8, if kin { "KIN_STALE" } else { "AI_STALE" });
    if !matches!(*mode, "smart" | "cap")
        || !probe.starts_with(&format!("{mode} "))
        || stamp.len() != 64
        || !stamp
            .bytes()
            .all(|v| v.is_ascii_digit() || (b'a'..=b'f').contains(&v))
        || ((kin || !generation.is_empty()) && !number(generation, 0, 9_999_999_999))
    {
        return Err(stale());
    }
    let kind = match *op {
        "app" => {
            if *mode == "smart" {
                Kind::AiSmart
            } else {
                Kind::AiCap
            }
        }
        "gpu" if *mode == "cap" => Kind::Config,
        "learning" | "state" if *mode == "smart" => Kind::Config,
        "category" if *mode == "smart" => Kind::Categories,
        "profile" => Kind::Config,
        _ => return Err(error(1, "BAD_ARGS")),
    };
    let ids = Config::identity(p);
    if ids[0] == 0 {
        return Err(stale());
    }
    let mut dest = Target::new(p, kind).map_err(write_error)?;
    dest.mode = 0o600; // match private mktemp siblings, including category edits
    let old = dest.load().map_err(write_error)?;
    if old.token == "absent" && *op != "app" {
        return Err(stale());
    }
    let text = std::str::from_utf8(&old.bytes).map_err(|_| error(5, "WRITE"))?;
    if text.contains('\0') {
        return Err(error(5, "WRITE"));
    }
    let new = match (*op, items) {
        ("app", [pkg, expected, value]) => app(text, pkg, expected, value)?,
        ("app", _) => return Err(error(1, "BAD_ARGS")),
        _ => rewrite(text, op, items)?,
    };
    if new.len() > dest.limit {
        return Err(error(5, "WRITE"));
    }
    // All operation fields have been allowlisted; no newline can be injected
    // into the first line of the preview. Never accept staged bytes over stdin.
    let witness = format!(
        "{}:{ids:x?}:{mode}:{stamp}:{generation}:{op}:{}",
        old.token,
        items.join(";")
    );
    if plan {
        if *ticket != "-" {
            return Err(error(1, "BAD_ARGS"));
        }
        return Ok(if kin {
            format!("{witness}\n{new}")
        } else {
            format!("{witness}\n")
        });
    }
    if *ticket != witness {
        return Err(stale());
    }
    let mut frame = String::new();
    input
        .take(8193)
        .read_to_string(&mut frame)
        .map_err(|_| stale())?;
    if frame.is_empty() || frame.len() > 8192 || frame.contains('\0') {
        return Err(stale());
    }
    if *op == "app" && text == new {
        return Ok(String::new());
    }
    let gpu = matches!(*op, "gpu" | "app")
        || items
            .iter()
            .any(|v| v.starts_with("FSM_GPU_") || v.contains("_gpu="));
    let before = std::cell::Cell::new(true);
    let check = || {
        guard()?;
        if before.replace(false)
            && (!live(p, probe, generation, hw, mode, gpu, &frame) || ids != Config::identity(p))
        {
            return Err(invalid());
        }
        Ok(())
    };
    dest.publish(&old, Some(new.as_bytes()), check)
        .map_err(|e| if e.0 == 8 { stale() } else { e })?;
    Ok(String::new())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn app_cas_and_line_endings() {
        let row = "# head\r\n\np.q=0:0:50\r\nz.z=0:0:45";
        assert_eq!(
            app(row, "p.q", "0:0:50", "0:0:60").unwrap(),
            row.replace("50", "60")
        );
        assert_eq!(
            app(row, "p.q", "0:0:50", "0:0:0").unwrap(),
            "# head\r\n\nz.z=0:0:45"
        );
        assert_eq!(
            app("# a", "p.q", "0:0:0", "0:0:40").unwrap(),
            "# a\np.q=0:0:40\n"
        );
        assert!(app(row, "p.q", "0:0:50", "40:0:60").is_err());
        assert!(app(row, "p.q", "0:0:40", "0:0:60").is_err());
    }
    #[test]
    fn sparse_and_fixed_scope() {
        assert_eq!(
            rewrite(
                " Video_gpu =33\nvideo_cpu=40\nvideo=p.q",
                "category",
                &["video", "video_gpu=50"]
            )
            .unwrap(),
            "video_cpu=40\nvideo=p.q\nvideo_gpu=50\n"
        );
        assert_eq!(
            rewrite(
                " AI_CAP_GPU_PCT=30:40\n# x\r\nAI_CAP_GPU_PCT=32:41",
                "gpu",
                &["AI_CAP_GPU_PCT=35:50"]
            )
            .unwrap(),
            "AI_CAP_GPU_PCT=35:50\n# x\r\n"
        );
        assert!(rewrite("", "state", &["heavy", "FSM_CPU_MOD_BIG=50"]).is_err());
        assert!(rewrite("", "gpu", &["AI_CAP_CPU_PCT_BIG=50:50"]).is_err());
        assert!(rewrite("", "profile", &["fast", "KIN_PROFILE_active=video"]).is_err());
        assert!(rewrite("", "learning", &["FSM_LEARN_RATE=50\nSTRATEGY=cap"]).is_err());
    }
}
