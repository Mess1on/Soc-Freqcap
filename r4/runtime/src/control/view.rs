// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0
//! App/backup wire format, distinct from the daemon's effective values.
use super::schema;
use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write;

pub(super) fn plain(raw: &str) -> &str {
    let value = raw.split('#').next().unwrap_or_default().trim_ascii();
    for quote in ['\'', '"'] {
        if let Some(inner) = value.strip_prefix(quote).and_then(|v| v.strip_suffix(quote)) {
            if !inner.contains(quote) { return inner; }
        }
    }
    value
}

pub(super) fn render(text: &str, export: bool) -> String {
    const EVIDENCE: &str = "CPUMAX_RANDOM_EVIDENCE";
    let keys = schema::keys(true);
    let public: BTreeSet<_> = keys.iter().map(String::as_str).collect();
    let mut values = BTreeMap::new();
    let mut invalid = BTreeSet::new();
    for line in text.split('\n') {
        let Some((raw, value)) = line.split_once('=') else { continue; };
        let name = raw.trim_ascii_start();
        let key = name.trim_ascii_end();
        if let Some(target) = key.strip_prefix("R4_OPT_") {
            if !public.contains(target) || !schema::opt_in(target) { continue; }
        } else if !public.contains(key) { continue; }
        let switch = matches!(key, EVIDENCE | "FAS_ENABLED" | "FAS_OBSERVE" | "THREAD_ALLOC" | "THREAD_ALLOC_GAME");
        if key.starts_with("SCENE_") || key.starts_with("R4_OPT_") || switch || key == "STRATEGY" {
            if key != name && !matches!(key, EVIDENCE | "FAS_OBSERVE") && !key.contains("SCENE_") { continue; }
            if values.contains_key(key) || key != name || (switch && !matches!(value, "0" | "1"))
                || (key == "STRATEGY" && !matches!(value, "cap" | "smart")) {
                invalid.insert(key);
            }
            values.entry(key).or_insert(if key == "STRATEGY" { plain(value) } else { value });
        } else if schema::tuning(name, value).is_some() {
            if !value.is_empty() { values.entry(name).or_insert(value); }
        } else if raw == key {
            values.entry(key).or_insert(plain(value));
        }
    }
    if invalid.contains("STRATEGY") {
        invalid.extend(["FAS_ENABLED", "THREAD_ALLOC", "THREAD_ALLOC_GAME"]);
    }
    if invalid.contains("FAS_OBSERVE") { values.insert("FAS_OBSERVE", "1"); }
    if !values.contains_key("STRATEGY") || invalid.contains("FAS_OBSERVE") || values.get("FAS_ENABLED") != Some(&"1") {
        values.insert("FAS_ENABLED", "0");
    }
    for key in ["FAS_ENABLED", "THREAD_ALLOC", "THREAD_ALLOC_GAME"] {
        if invalid.contains(key) { values.insert(key, "0"); }
    }
    if invalid.contains(EVIDENCE) { values.remove(EVIDENCE); }
    else if !export { values.entry(EVIDENCE).or_insert("0"); }
    if !export { values.entry("CHG_UNCAP").or_insert("1"); }

    if !export {
        let f=crate::config::Fields::parse(text);
        if f.get("R4_OPT_DYNAMIC")!=Some("1") || f.get("LIMITER")!=Some("1") || f.get("R4_OPT_LIMITER")!=Some("1")
            || (f.contains("LIMITER_APPS") && f.get("LIMITER_APPS")!=Some("1")) {values.insert("LIMITER","0");}
    }
    if !export && crate::config::Fields::parse(text).get("R4_OPT_GPU_FLOORS")!=Some("1") {
        values.insert("GPU_BOOST_OFF","0");
    }
    // A dormant legacy switch is not enabled in a preset without a local grant.
    if !export && matches!(values.get("KERNEL_TUNE"), Some(&"1" | &"2"))
        && crate::config::Fields::parse(text).get("R4_OPT_KT_PRESETS") != Some("1") {
        values.insert("KT_CPUSET", "0");
    }
    let mut output = String::new();
    for key in &keys {
        let k = key.as_str();
        let mut value = values.get(k).copied();
        if schema::legacy_min(k) {
            if export {continue;}
            value=Some("0");
        }
        if let Some((default, false)) = schema::tuning(k, value.unwrap_or_default()) { value = Some(default); }
        let scene = k.starts_with("SCENE_");
        if export && scene && value.is_none() { continue; }
        // A backup does not grant authority. Scene values without a unique
        // affirmative marker are unusable even for export.
        if schema::opt_in(k) && (scene || !export) {
            let opt = format!("R4_OPT_{k}");
            if invalid.contains(opt.as_str()) || values.get(opt.as_str()) != Some(&"1")
                || (scene && (invalid.contains(k) || !schema::scene_value(k, value.unwrap_or_default()))) {
                // Preview the first manual activation accurately without granting a write.
                let first = k=="FAS_OBSERVE" && values.get("STRATEGY")==Some(&"cap")
                    && values.get("FAS_ENABLED")==Some(&"0") && !invalid.contains("FAS_ENABLED")
                    && !invalid.contains(k) && !values.contains_key(opt.as_str()) && value==Some("0");
                value = Some(if k == "FAS_OBSERVE" && !first { "1" } else { "0" });
            }
        }
        if export && (value.is_none() || (value == Some("") && !matches!(k,
            "CPU_GOVERNOR" | "SCREEN_STATE_PATH" | "BATT_CURRENT_PATH" | "CAMERA_HOLD_PKGS"))) { continue; }
        let _ = writeln!(output, "{k}={}", value.unwrap_or_default());
    }
    output
}
