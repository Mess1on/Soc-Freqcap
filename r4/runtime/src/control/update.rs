// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0
//! Validate the entire request against its final values before emitting any bytes.
use super::{error, schema, view::plain, Error};
use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write;

fn retired(key: &str, value: &str) -> bool {
    match key {
        "FAS_MODE" => matches!(value, "0" | "1" | "2"),
        "FAS_MARGIN_60_X10" | "FAS_LOW_FPS" => true,
        "FAS_MARGIN_X10" | "FAS_TRIM_PM" | "FAS_LOW_PCT" | "FAS_COOLDOWN_S" |
        "GPU_MOD_PCT" | "GMU_MIN_PWRLVL" | "GMU_MAX_PWRLVL" | "KT_UM0" | "KT_UM1" | "KT_UM2" => true,
        _ => false,
    }
}

fn field_error(single: bool, k: &str, reason: &str) -> Error {
    if k.starts_with("SCENE_") || (single && !schema::opt_in(k) && k != "CPUMAX_RANDOM_EVIDENCE") {
        error(reason)
    } else {
        Error(7, format!("{reason} {k}"))
    }
}

// Only the pairs affected by this transaction can veto it. Legacy files may
// contain unrelated, obsolete values; do not silently rewrite those on save.
fn pairs(text: &str, edits: &BTreeMap<&str, &str>, single: bool) -> Result<(), Error> {
    let mut current = BTreeMap::new();
    for line in text.split('\n') {
        if let Some((key, raw)) = line.split_once('=') {
            current.entry(key.trim_ascii()).or_insert_with(|| plain(raw));
        }
    }
    let get = |key: &str| edits.get(key).or_else(|| current.get(key)).copied();
    let number = |key: &str| get(key).and_then(|s| s.parse::<u32>().ok());
    for (low, high, reason) in [("TH_LOW", "TH_HIGH", "TH_ORDER"), ("BATT_CRIT", "BATT_LOW", "BATT_ORDER")] {
        if (edits.contains_key(low) || edits.contains_key(high)) && number(low).zip(number(high)).is_some_and(|(l,h)| l>=h) {
            return Err(field_error(single, if edits.contains_key(low) { low } else { high }, reason));
        }
    }
    for (step, bound, default, reason) in [("PSI_STEP", "PSI_GAIN", 10, "PSI_ORDER"), ("TH_STEP", "TH_MAX", 25, "TH_ORDER")] {
        let max = number(bound).unwrap_or(default);
        if (edits.contains_key(step) || edits.contains_key(bound)) && max != 0 && number(step).unwrap_or(5)>max {
            return Err(field_error(single, if edits.contains_key(step) { step } else { bound }, reason));
        }
    }
    Ok(())
}

pub(super) fn plan(text: &str, cmd: &str, args: &[&str]) -> Result<(usize, String), Error> {
    let single = cmd == "conf_set";
    let import = cmd == "conf_import_many";
    if args.is_empty() || args.len() > 512 || (single && args.len() != 2) {
        return Err(error("BAD_ARGS"));
    }
    let names = schema::keys(true);
    let public: BTreeSet<_> = names.iter().map(String::as_str).collect();
    let mut edits = BTreeMap::new();
    let mut order = Vec::new();
    let mut count = 0;
    for item in &args[..if single { 1 } else { args.len() }] {
        let (key, value) = if single { (args[0], args[1]) } else {
            item.split_once('=').ok_or_else(|| error("BAD_KV"))?
        };
        if key.is_empty() { return Err(error("BAD_KV")); }
        if import && (retired(key,value) || schema::legacy_min(key)) {continue;}
        if schema::legacy_min(key) && value!="0" {return Err(error("BAD_KV"));}
        if import && key == "DEEP_SLEEP_FREQ" { continue; }
        if !public.contains(key) { return Err(error("BAD_KEY")); }
        if edits.contains_key(key) && (schema::opt_in(key) || key.starts_with("THREAD_") || key.starts_with("FAS_") ||
            matches!(key, "CPUMAX_RANDOM_EVIDENCE" | "STRATEGY" | "FAS_ENABLED")) {
            return Err(error("BAD_KV"));
        }
        schema::validate(key, value).map_err(|why| field_error(single, key, why))?;
        if edits.insert(key, value).is_none() { order.push(key); }
        count += 1;
    }
    if count == 0 { return Ok((0, String::new())); }
    pairs(text, &edits, single)?;
    // A strategy-only import must not reactivate dormant opt-ins from a
    // previous cap session. Reject the whole import rather than editing keys
    // that were not in the request. An explicit local change remains separate.
    if import && edits.get("STRATEGY")==Some(&"cap") {
        let old=crate::config::Fields::parse(text);
        if old.get("STRATEGY")!=Some("cap") {
            let dormant=|k:&str| old.get(k)==Some("1") && old.get(&format!("R4_OPT_{k}"))==Some("1") && !edits.contains_key(k);
            let active_fas=old.get("FAS_ENABLED")==Some("1") && old.get("FAS_OBSERVE")==Some("0")
                && old.get("R4_OPT_FAS_OBSERVE")==Some("1") && !edits.contains_key("FAS_ENABLED") && !edits.contains_key("FAS_OBSERVE");
            if active_fas || dormant("THREAD_ALLOC") || dormant("THREAD_ALLOC_GAME") {return Err(error("BAD_KV"));}
        }
    }
    // Only a local off -> on action can opt a new installation into automatic
    // control. Imports never activate it or inherit a stale local grant.
    if edits.get("FAS_ENABLED")==Some(&"1") && !edits.contains_key("FAS_OBSERVE") {
        let old=crate::config::Fields::parse(text);
        let pristine=old.get("STRATEGY")==Some("cap") && !edits.contains_key("STRATEGY")
            && (!old.contains("FAS_OBSERVE") || old.get("FAS_OBSERVE")==Some("0"))
            && !old.contains("R4_OPT_FAS_OBSERVE")
            && (!old.contains("FAS_ENABLED") || old.get("FAS_ENABLED")==Some("0"));
        if import || pristine {
            edits.insert("FAS_OBSERVE",if import {"1"} else {"0"});
            order.push("FAS_OBSERVE");
        }
    }
    let manual = order.iter().any(|k| schema::cap(k));
    if manual && !edits.contains_key("PERF_STRENGTH") && text.split('\n').any(|l| {
        l.split_once('=').is_some_and(|(k,v)| k.trim_ascii()=="PERF_STRENGTH" && !matches!(plain(v), "" | "0"))
    }) {
        edits.insert("PERF_STRENGTH", "0");
        order.push("PERF_STRENGTH");
    }

    // This private grant is not importable. A local preset change may retain
    // an already authorized custom cpuset, but must not enable a dormant one.
    let old = crate::config::Fields::parse(text);
    let cpuset_edit = edits.get("KT_CPUSET").copied();
    let retain = !import && cpuset_edit.is_none() && edits.contains_key("KERNEL_TUNE")
        && old.get("KERNEL_TUNE")==Some("3") && old.get("R4_OPT_KERNEL_TUNE")==Some("1")
        && old.get("KT_CPUSET")==Some("1") && old.get("R4_OPT_KT_CPUSET")==Some("1")
        && old.get("STRATEGY")==Some("cap");
    let renew = cpuset_edit.is_some() || retain;
    // Remove every older spelling of a touched field, including indented
    // duplicates. Leave unrelated directives, comments and blank lines intact.
    let mut body = String::with_capacity(text.len());
    for line in text.split_terminator('\n') {
        if let Some((raw, _)) = line.split_once('=') {
            let key = raw.trim_ascii();
            if (key=="R4_OPT_DYNAMIC" && (edits.contains_key("LIMITER") || edits.contains_key("LIMITER_APPS") || edits.contains_key("STRATEGY")))
                || (key=="R4_OPT_GPU_FLOORS" && edits.contains_key("GPU_BOOST_OFF"))
                || (renew && key=="R4_OPT_KT_PRESETS") || edits.contains_key(key)
                || key.strip_prefix("R4_OPT_").is_some_and(|k| schema::opt_in(k) && edits.contains_key(k))
                || key.strip_prefix("AI_CAP_").is_some_and(|k| schema::cap(k) && edits.contains_key(k)) {
                continue;
            }
        }
        body.push_str(line);
        body.push('\n');
    }
    for key in order {
        let _ = writeln!(body, "{key}={}", edits[key]);
        if schema::opt_in(key) { let _ = writeln!(body, "R4_OPT_{key}={}", u8::from(!import)); }
    }
    if !import && edits.get("GPU_BOOST_OFF")==Some(&"1"){body.push_str("R4_OPT_GPU_FLOORS=1\n");}
    if !import && edits.get("LIMITER")==Some(&"1") && !edits.contains_key("STRATEGY") && old.get("STRATEGY")==Some("cap") {
        body.push_str("R4_OPT_DYNAMIC=1\n");
    }
    if retain || (!import && cpuset_edit==Some("1")) { body.push_str("R4_OPT_KT_PRESETS=1\n"); }
    let fields = crate::config::Fields::parse(&body);
    if ["BIG_MIN", "BIG_OFFLINE"].iter().all(|k| fields.get(k)==Some("1") && fields.get(&format!("R4_OPT_{k}"))==Some("1")) {
        return Err(error("BAD_KV"));
    }
    Ok((count, body))
}
