// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0
//! App-facing readback. The raw `status` and `export` CLI contracts are separate.
mod keys;
pub(crate) mod log_now;
#[cfg(test)]
mod tests;
mod wire;

use crate::{config::Config, current_owner, export, read_small, service, stamp, Paths};
use sf_device::{Engine, Pending, Policy};
use std::{
    fs, io,
    path::{Path, PathBuf},
};
use wire::{Claim, Context, Rows};

fn invalid() -> io::Error {
    io::ErrorKind::InvalidData.into()
}

// The argument identifies an installed module, never a test root or arbitrary
// status file. Mirrors always get their filesystem root from Paths::at().
fn module_dir(p: &Paths, arg: &Path) -> io::Result<PathBuf> {
    let name = arg.file_name().ok_or_else(invalid)?;
    for prefix in ["data/adb/modules", "data/adb/ap/modules", "data/adb/ksu/modules"] {
        let dir = p.root.join(prefix).join(name);
        if arg != dir {
            continue;
        }
        if p.root == Path::new("/") {
            let bin = dir.join("socfreqd").symlink_metadata()?;
            if !bin.is_file() || !crate::same_object(&bin, &fs::metadata("/proc/self/exe")?) {
                return Err(invalid());
            }
        }
        if name == "soc_freqcap"
            || read_small(&dir.join("module.prop"), 8192)
                .is_ok_and(|b| b.split(|&c| c == b'\n').any(|s| s == b"id=soc_freqcap"))
        {
            return Ok(dir);
        }
    }
    Err(invalid())
}

fn competitor(p: &Paths) -> bool {
    let matches = |pid: &str| {
        !pid.is_empty()
            && pid.bytes().all(|c| c.is_ascii_digit())
            && fs::read_link(p.root.join("proc").join(pid).join("exe"))
                .is_ok_and(|exe| exe == Path::new("/data/adb/modules/powerd_freqcap/bin/powerd"))
    };
    if p.root == Path::new("/") {
        // Keep the fixed platform query instead of walking every app's procfs.
        #[cfg(all(target_os = "android", not(test)))]
        return std::process::Command::new("/system/bin/pidof")
            .arg("powerd")
            .output()
            .is_ok_and(|o| {
                String::from_utf8_lossy(&o.stdout)
                    .split_ascii_whitespace()
                    .any(matches)
            });
        #[cfg(not(all(target_os = "android", not(test))))]
        return false;
    }
    fs::read_dir(p.root.join("proc")).is_ok_and(|entries| {
        entries
            .flatten()
            .any(|e| e.file_name().to_str().is_some_and(matches))
    })
}

fn marker(path: PathBuf) -> bool {
    !matches!(path.symlink_metadata(),Err(e) if e.kind()==io::ErrorKind::NotFound)
}

// Canonical runtime first. The compatibility link D/run/status normally points
// exactly here. Never follow an arbitrary link or rescue a torn live frame with
// a second sample from a different instant. Legacy copies are display-only.
fn snapshot(p: &Paths, module: &Path) -> (Vec<u8>, bool) {
    for (path, live) in [
        (p.status(), true),
        (p.data.join("run/status"), false),
        (module.join("run/status"), false),
    ] {
        if !live && fs::read_link(&path).is_ok_and(|t| t == p.status()) {
            continue;
        }
        if path.symlink_metadata().is_ok_and(|m| !m.is_file()) {
            break;
        }
        match read_small(&path, 8191) {
            Ok(b) if !b.is_empty() => return (b, live),
            Ok(_) => continue,
            Err(e) if e.kind() == io::ErrorKind::NotFound => continue,
            Err(_) => break,
        }
    }
    (Vec::new(), false)
}

pub(crate) fn usage_report(p:&Paths)->Option<Vec<u8>> {
    use std::os::unix::fs::MetadataExt;
    if crate::lifecycle::paused(p) || crate::lifecycle::blocked(p) {return None;}
    let before=owner(p)?;
    let dir=crate::lifecycle::runtime_identity(&p.runtime).ok()?;
    let path=p.runtime.join("usage.frame");
    let meta=path.symlink_metadata().ok()?;
    if !meta.is_file() || meta.nlink()!=1 || meta.mode()&0o077!=0 || meta.uid()!=p.runtime.metadata().ok()?.uid() {return None;}
    let bytes=read_small(&path,48_256).ok()?;
    let text=std::str::from_utf8(&bytes).ok()?;
    let mut lines=text.lines();
    if lines.next()?!=format!("usage_token={},{}",before.0,before.2) {return None;}
    let t=lines.next()?.strip_prefix("usage_time=")?.parse::<i64>().ok()?;
    if t<=0 || !(0..=45000).contains(&service::elapsed_ms().saturating_sub(t)) || !text.ends_with('\n') || text.contains('\0') || !lines.all(|l|l.starts_with("usage_")) {return None;}
    (owner(p)==Some(before) && dir==crate::lifecycle::runtime_identity(&p.runtime).ok()?).then_some(bytes)
}

fn owner(p: &Paths) -> Option<(i32, u64, u64)> {
    let generation = stamp(&p.lock());
    let pid = current_owner(p)?;
    let proc = p.root.join(format!("proc/{pid}"));
    if read_small(&proc.join("comm"), 32).ok()? != b"socfreqd\n" {
        return None;
    }
    let stat = String::from_utf8(read_small(&proc.join("stat"), 4096).ok()?).ok()?;
    let rest = stat.strip_prefix(&format!("{pid} (socfreqd) "))?;
    if rest.starts_with(['Z', 'X']) {
        return None;
    }
    let birth = rest.split_ascii_whitespace().nth(19)?.parse().ok()?;
    (birth > 0 && generation != 0 && generation == stamp(&p.lock())).then_some((pid, birth, generation))
}

fn authorized(p: &Paths, frame: &Rows, cfg: &Config, id: [u64; 9], claim: &Claim) -> bool {
    cfg.enabled("FAS_ENABLED")
        && cfg.opted("FAS_OBSERVE")
        && cfg.fields.get("FAS_OBSERVE") == Some("0")
        && cfg.is_game(claim.game)
        && !cfg.has_app_mode(claim.game)
        && frame.get("kin_protocol") == "3"
        && frame.get("config_failures") == "0"
        && cfg.kin_loaded(id).as_deref() == Some(frame.get("kin_loaded"))
        && format!("{:x}", cfg.overlay_stamp(id)) == frame.get("kin_overlay")
        && cfg.fas.permits_report(&p.root, claim.game)
        && Config::identity(p) == id
}

fn held(p: &Paths, engine: &Engine, policies: &[Policy], claim: &Claim) -> bool {
    let Some(pol) = policies.iter().find(|pol| pol.id == claim.policy) else {
        return false;
    };
    let max = p
        .cpus()
        .join(format!("cpufreq/policy{}/cpuinfo_max_freq", pol.id));
    pol.tier == claim.tier
        && pol.hw_max == claim.base
        && pol.frequencies.last() == Some(&claim.base)
        && pol.hw_min > 0
        && !pol.boost.contains(&claim.base)
        && pol.frequencies.contains(&claim.target)
        && !pol.boost.contains(&claim.target)
        && read_small(&max, 63)
            .ok()
            .and_then(|b| std::str::from_utf8(&b).ok()?.trim_end().parse().ok())
            == Some(claim.base)
        && engine
            .cpu_min(pol.id)
            .is_some_and(|min| (pol.hw_min..claim.target).contains(&min))
        && engine.pending()
            == (Pending {
                records: 1,
                ..Pending::default()
            })
        && engine.frame_receipt(pol.id, claim.base, claim.target)
}

pub(crate) fn report(p: &Paths, arg: &Path, hint: &str) -> io::Result<String> {
    render_at(p, arg, service::elapsed_ms, hint)
}

#[cfg(test)]
pub(super) fn report_at(p: &Paths, arg: &Path, now: impl FnOnce() -> i64) -> io::Result<String> {
    render_at(p, arg, now, "")
}

fn render_at(p: &Paths, arg: &Path, now: impl FnOnce() -> i64, hint: &str) -> io::Result<String> {
    let module = module_dir(p, arg)?;
    let before = owner(p);
    let status_generation = stamp(&p.status());
    let (bytes, canonical) = snapshot(p, &module);
    let raw = std::str::from_utf8(&bytes).unwrap_or_default();
    let frame = Rows::parse(raw, false);
    let id = Config::identity(p);
    let cfg = Config::cli_snapshot(p)?;
    let journal = p.runtime.join("caps.saved");
    let generation = stamp(&journal);
    let engine = Engine::new(&p.root)?;
    let policies = engine.topology()?;
    // Don't use malformed daemon fields to construct the legacy GPU projection.
    let sample = if frame.is_some() && canonical {
        bytes.as_slice()
    } else {
        &[]
    };
    let export = export::render(p, &cfg, &engine, &policies, sample, false, Some(hint));
    let hw = Rows::parse(&export, true).ok_or_else(invalid)?;
    let disabled = marker(module.join("disable")) || marker(module.join("remove"));
    let safe = marker(p.data.join("safemode"));
    let competitor = competitor(p);
    let ctx = Context {
        disabled,
        safe,
        competitor,
        now_boot_ms: now(),
    };
    let after = owner(p);
    let frame = frame.as_ref().filter(|s| {
        before.is_some()
            && before == after
            && before.is_some_and(|(pid, _, _)| s.get("pid") == pid.to_string())
            && (!canonical || s.get("ver") == crate::VERSION)
    });
    wire::render(&hw, frame, ctx, |claim| {
        canonical
            && frame.is_some_and(|s| authorized(p, s, &cfg, id, claim))
            && held(p, &engine, &policies, claim)
            && generation != 0
            && stamp(&journal) == generation
            && !marker(p.data.join("pause"))
            && !marker(p.data.join("safemode"))
            && !marker(module.join("disable"))
            && !marker(module.join("remove"))
            && owner(p) == before
            && status_generation != 0
            && stamp(&p.status()) == status_generation
    })
    .ok_or_else(invalid)
}
