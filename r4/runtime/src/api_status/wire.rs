// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0
//! Pure wire protocol. Preserve source order; never grant authority by last value.
use super::keys::{allowed, numbered, UNKNOWN};
use std::collections::HashMap;
use std::fmt::Write;

#[derive(Default, Clone, Copy)]
pub(super) struct Context {
    pub now_boot_ms: i64,
    pub disabled: bool,
    pub safe: bool,
    pub competitor: bool,
}

#[derive(Debug, PartialEq, Eq)]
pub(super) struct Claim<'a> {
    pub game: &'a str,
    pub policy: u32,
    pub tier: usize,
    pub base: i64,
    pub target: i64,
}

#[derive(Default)]
pub(super) struct Rows<'a> {
    order: Vec<(&'a str, &'a str)>,
    unique: HashMap<&'a str, Option<&'a str>>,
    ambiguous: bool,
}

// Only the export owns these overlapping scalar names. GPU cap has two
// different representations: legacy export first, daemon tuple second.
fn hardware_key(k: &str) -> bool {
    !matches!(
        k,
        "disabled" | "safemode" | "gpu_competitor" | "cap_pending" | "cpu_system"
    ) && !k.starts_with("fas_")
        && !k.starts_with("rnd_policy_")
        && (!allowed(k)
            || matches!(
                k,
                "cpu_downonly"
                    | "ntier"
                    | "gpu_cap"
                    | "capbe"
                    | "health_pid"
                    | "health_state"
                    | "health_age_s"
            ))
}

impl<'a> Rows<'a> {
    pub fn parse(text: &'a str, hardware: bool) -> Option<Self> {
        if !text.ends_with('\n')
            || text.contains(['\0', '\r'])
            || text.len() > if hardware { 512 * 1024 } else { 8191 }
        {
            return None;
        }
        let mut rows = Self::default();
        for line in text.split_terminator('\n') {
            // The daemon separates some groups with a blank line, as did grep.
            if line.is_empty() {
                continue;
            }
            let (k, v) = line.split_once('=')?;
            if k.is_empty() || k.trim() != k {
                return None;
            }
            if hardware && !hardware_key(k) {
                continue;
            }
            // Repeated list rows are data, not scalar grants. Unknown frame
            // fields are not emitted, but some are needed for validation.
            if !hardware
                && !allowed(k)
                && !matches!(k, "cap_pending" | "ver" | "config_failures" | "dc_counts")
                && !numbered(k, "cpucur_")
                && !numbered(k, "cpu_max_khz_")
                && !numbered(k, "cpu_min_khz_")
                && !numbered(k, "cpu_hw_min_khz_")
            {
                continue;
            }
            if !hardware
                && (v.trim() != v
                    || matches!(k, "pid" | "snapshot_ms" | "snapshot_seq" | "tick")
                        && positive(v, 19).is_none())
            {
                return None;
            }
            rows.order.push((k, v));
            if matches!(k, "policy" | "rule" | "white") {
                continue;
            }
            if rows.unique.insert(k, Some(v)).is_some() {
                if !hardware {
                    return None;
                }
                rows.unique.insert(k, None);
                rows.ambiguous = true;
            }
        }
        Some(rows)
    }
    pub fn get(&self, k: &str) -> &'a str {
        self.unique.get(k).copied().flatten().unwrap_or("")
    }
    fn all(&self, pairs: &[(&str, &str)]) -> bool {
        pairs.iter().all(|(k, v)| self.get(k) == *v)
    }
    fn caps(&self) -> impl Iterator<Item = &'a str> + '_ {
        self.order
            .iter()
            .filter_map(|&(k, v)| (numbered(k, "cpu_cap") && v.split(',').nth(4) == Some("fas")).then_some(v))
    }
    fn affinity_clear(&self) -> bool {
        let pending = self.get("ta_pending");
        // A legacy frame cannot establish which package owns a pending row.
        if !self.unique.contains_key("ta_game_clear") {
            return pending == "0";
        }
        let name = self.get("ta_game_clear");
        name == self.get("game_pkg")
            && crate::config::valid_package(name)
            && (pending == "0" || positive(pending, 4)
                .is_some_and(|n| n <= crate::threads::MAX_OWNED as i64))
    }
    fn live(&self, hw: &Rows, ctx: Context) -> bool {
        !hw.ambiguous
            && !ctx.disabled
            && !ctx.safe
            && hw.all(&[
                ("alive", "1"),
                ("paused", "0"),
                ("health_state", "fresh"),
                ("cpu_downonly", "1"),
                ("health_pid", self.get("pid")),
            ])
            && positive(self.get("pid"), 10).is_some_and(|p| (2..=i32::MAX as i64).contains(&p))
            && positive(self.get("snapshot_seq"), 19).is_some()
            && positive(self.get("snapshot_ms"), 19).is_some()
            && self.get("tick") == self.get("snapshot_seq")
            && self.get("game_pkg") != "-"
            && !self.get("game_pkg").is_empty()
            && self.get("fg") == self.get("game_pkg")
            && self.affinity_clear()
            && self.all(&[
                ("state", "game"),
                ("reason", "game"),
                ("screen", "on"),
                ("strat", "0"),
                ("cap_only", "1"),
                ("cpu_downonly", "1"),
                ("cpu_control", "downonly"),
                ("min_control", "system"),
                ("r4_fas", "1"),
                ("fas_api", "2"),
                ("fas_tune_api", "2"),
                ("fas_mode", "1"),
                ("handoff_pending", "0"),
                ("cap_pending", "0"),
                ("walt_cap_pending", "0"),
                ("fas_pending", "0"),
            ])
    }
    fn claim(&self, hw: &Rows, ctx: Context) -> Option<Claim<'a>> {
        if !self.live(hw, ctx)
            || !self.all(&[
                ("fas_effective", "1"),
                ("fas_exclusive", "1"),
                ("game_cap", "1"),
                ("chg", "0"),
                ("stat_power", "handback"),
            ])
            || !fps(self.get("fas_fps"))
        {
            return None;
        }
        let id = self.get("fas_policy").strip_prefix("policy")?;
        let policy = id.parse::<u32>().ok()?;
        if policy >= 16 || policy.to_string() != id {
            return None;
        }
        let t = self.get("fas_target");
        let b = self.get("fas_base");
        let target = positive(t, 10)?;
        let base = positive(b, 10)?;
        if target >= base || self.get("fas_actual") != t || hw.get(&format!("cpu_{id}")) != b {
            return None;
        }
        for key in [format!("cpucur_{id}"), format!("cpu_max_khz_{id}")] {
            if hw.get(&key) != t || (self.unique.contains_key(key.as_str()) && self.get(&key) != t) {
                return None;
            }
        }
        let mut caps = self.caps();
        let row = caps.next()?;
        if caps.next().is_some() {
            return None;
        }
        let (tier, tail) = row.split_once(',')?;
        if !matches!(tier, "0" | "1" | "2" | "3") || tail != format!("{t},{t},{t},fas,0,{b}") {
            return None;
        }
        Some(Claim {
            game: self.get("game_pkg"),
            policy,
            tier: tier.parse().ok()?,
            base,
            target,
        })
    }
}

fn positive(s: &str, digits: usize) -> Option<i64> {
    if s.len() > digits || s.starts_with('0') || !s.bytes().all(|c| c.is_ascii_digit()) {
        return None;
    }
    s.parse().ok()
}
fn fps(s: &str) -> bool {
    matches!(positive(s, 3), Some(24..=240))
}

fn append_frame(
    out: &mut String,
    hw: &Rows,
    frame: &Rows,
    ctx: Context,
    verify: impl FnOnce(&Claim) -> bool,
) {
    let api = frame.get("fas_api") == "2";
    let state = frame.get("fas_state");
    let active = matches!(state, "trial" | "hold");
    let observe = state == "observe";
    let invalid = !matches!(
        state,
        "off"
            | "smart"
            | "waiting"
            | "warmup"
            | "blocked"
            | "baseline"
            | "trial"
            | "hold"
            | "pending"
            | "cooldown"
            | "observe"
    ) || !matches!(frame.get("fas_mode"), "0" | "1")
        || (observe
            && (!frame.live(hw, ctx)
                || frame.caps().next().is_some()
                || !frame.all(&[
                    ("fas_effective", "0"),
                    ("fas_exclusive", "0"),
                    ("fas_policy", "-"),
                    ("fas_base", "0"),
                    ("fas_target", "0"),
                    ("fas_actual", "0"),
                    ("game_cap", "0"),
                ])));
    let stale = (active || observe || matches!(state, "warmup" | "baseline"))
        && !positive(frame.get("fas_at"), 15)
            .is_some_and(|at| ctx.now_boot_ms >= at && ctx.now_boot_ms - at <= 2000);
    let effective = api && active && !invalid && !stale && frame.claim(hw, ctx).is_some_and(|c| verify(&c));
    let blocked = invalid || stale || (active && !effective);
    let reason = if stale { "timeout" } else { "readback" };
    // Long sleeps may have a live PID but an expired sample. Preserve pending
    // and history for the UI, never advertise a fresh grant from such a frame.
    let expired = hw.unique.contains_key("health_state") && hw.get("health_state") != "fresh";
    for &(k, v) in &frame.order {
        if !allowed(k) || k.starts_with("health_") {
            continue;
        }
        if k.starts_with("fas_") && !api {
            continue;
        }
        if api && stale && numbered(k, "cpu_cap") && v.split(',').nth(4) == Some("fas") {
            continue;
        }
        let value = match k {
            "cpu_control" if expired => "pending",
            "kin_fresh" | "standby_active" if expired => "0",
            "kin_tune_axes" | "smart_tuning_protocol" | "fas_tune_api" if expired => continue,
            "fas_tune_api" if v != "2" => continue,
            "fas_effective" if !effective => "0",
            "fas_mode" if v != "1" => "0",
            "fas_fps" | "fas_last_fps" if !fps(v) => "0",
            "fas_state" if blocked => "blocked",
            "fas_reason" if blocked => reason,
            "fas_fps" | "fas_frames" | "fas_base" | "fas_target" | "fas_actual"
                if stale || (invalid && observe) =>
            {
                "0"
            }
            "fas_avg" | "fas_low" | "fas_policy" if stale || (invalid && observe) => "-",
            _ => v,
        };
        let _ = writeln!(out, "{k}={value}");
    }
    if api {
        for (k, v) in [
            ("fas_mode", "0"),
            ("fas_state", "blocked"),
            ("fas_fps", "0"),
            ("fas_last_fps", "0"),
            ("fas_effective", "0"),
            ("fas_reason", reason),
        ] {
            if !frame.unique.contains_key(k) && (k != "fas_reason" || blocked) {
                let _ = writeln!(out, "{k}={v}");
            }
        }
    }
}

pub(super) fn render(
    hw: &Rows,
    frame: Option<&Rows>,
    ctx: Context,
    verify: impl FnOnce(&Claim) -> bool,
) -> Option<String> {
    if !matches!(hw.get("alive"), "0" | "1") || !matches!(hw.get("paused"), "0" | "1") {
        return None;
    }
    let mut out = String::with_capacity(8192);
    for &(k, v) in &hw.order {
        if !matches!(hw.unique.get(k), Some(None)) {
            let _ = writeln!(out, "{k}={v}");
        }
    }
    let _ = writeln!(out, "disabled={}", u8::from(ctx.disabled));
    let valid = frame.filter(|s| {
        hw.get("alive") == "1"
            && s.order.iter().any(|(k, _)| allowed(k))
            && !matches!(hw.unique.get("cpu_downonly"), Some(None))
            && !matches!(hw.unique.get("health_state"), Some(None))
            && (!hw.unique.contains_key("health_pid")
                || (hw.get("health_pid") == s.get("pid") && !s.get("pid").is_empty()))
            && (!s.unique.contains_key("cpu_downonly") || s.get("cpu_downonly") == hw.get("cpu_downonly"))
            && !["health_pid", "health_state", "health_age_s"]
                .iter()
                .any(|k| s.unique.contains_key(k))
    });
    if let Some(s) = valid {
        append_frame(&mut out, hw, s, ctx, verify);
    } else {
        out.push_str(UNKNOWN);
    }
    let _ = writeln!(
        out,
        "gpu_competitor={}\nsafemode={}",
        u8::from(ctx.competitor),
        u8::from(ctx.safe)
    );
    Some(out)
}
