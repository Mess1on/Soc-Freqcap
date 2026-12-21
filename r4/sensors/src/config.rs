// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0
//! Subset of the R3 post-load configuration. No paths, Min settings, obsolete
//! FSM thresholds/timers, active thermal control or charging floor are inputs.
use std::collections::BTreeMap;

const STATES: [&str; 6] = ["DEEP", "LIGHT", "MOD", "HEAVY", "SUSTAIN", "GAME"];
const TIERS: [&str; 4] = ["BIG", "MID2", "MID", "LITTLE"];

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Config {
    pub smart: bool,
    pub tuning_valid: bool,
    pub interval: i64,
    pub cpu: [i32; 4],
    pub gpu: i32,
    pub cpu_curve: [[i32; 2]; 6],
    pub gpu_curve: [i32; 6],
    pub app_profile: bool,
    pub switch_tier: i32,
    pub bounds: bool,
    pub alpha: i32,
    pub learn: bool,
    pub bias: i32,
    pub progress: i32,
    pub rate: i32,
    pub charge_saver: bool,
    pub cool_perf: bool,
    pub temp_in: i32,
    pub temp_out: i32,
    pub psi_mod: i32,
    pub psi_hi: i32,
    pub warm: i32,
    pub cool: i32,
    pub hot: i32,
    pub very_hot: i32,
    pub veto: i32,
    pub th_high: i32,
    pub th_protect: i32,
    pub psi: bool,
    pub gain: i32,
    pub step: i32,
    pub hold: i64,
    pub back: i64,
    pub up: i32,
    pub down: i32,
    pub batt: bool,
    pub auto_batt: bool,
    pub low: i32,
    pub crit: i32,
    pub low_cut: i32,
    pub crit_cut: i32,
    pub microamps: bool,
}

// Match the runtime's bounded atoi for ordinary keys; learning controls
// instead require the entire, unsigned decimal (or the progress sentinel).
fn number(s: &str) -> i32 {
    let s = s.trim_start_matches(|c: char| c.is_ascii_whitespace());
    let sign = usize::from(s.starts_with(['+', '-']));
    let n = s.as_bytes()[sign..].iter().take_while(|b| b.is_ascii_digit()).count();
    s[..sign + n].parse().unwrap_or(0)
}

// Tolerant defaults are useful for the legacy controller, but must never
// count as proof that a malformed or duplicate Kin preference was loaded.
fn tuning_value(key: &str, value: &str) -> Option<bool> {
    let (lo, hi) = match key {
        "STRATEGY" => return Some(matches!(value, "cap" | "smart")),
        "FSM_BOUNDS" | "FSM_LEARN" | "APP_PROFILE" => return Some(matches!(value, "0" | "1")),
        "FSM_LEARN_PROGRESS" => (-1, 1000),
        "FSM_BATTERY_BIAS" | "FSM_LEARN_RATE" => (0, 1000),
        "CPU_PCT_LITTLE" | "CPU_PCT_BIG" | "GPU_PCT" => (1, 100),
        _ => {
            let cpu = key.strip_prefix("FSM_CPU_").and_then(|s| s.rsplit_once('_'))
                .is_some_and(|(s, g)| STATES.contains(&s) && matches!(g, "BIG" | "OTHER"));
            if !cpu && !key.strip_prefix("FSM_GPU_").is_some_and(|s| STATES.contains(&s)) {
                return None;
            }
            if value.is_empty() || value == "0" { return Some(true); }
            (if cpu { 10 } else { 1 }, 100)
        }
    };
    let text = value.split('#').next().unwrap_or_default().trim();
    Some(text.parse::<i32>().is_ok_and(|n| (lo..=hi).contains(&n) && text == n.to_string()))
}

impl Config {
    /// Kin preferences only change the evidence weight and future learning
    /// speed. They do not create evidence or a new observation environment.
    pub fn same_environment(&self, next: &Self) -> bool {
        let mut old = self.clone();
        old.bias = next.bias;
        old.progress = next.progress;
        old.rate = next.rate;
        old.tuning_valid = next.tuning_valid;
        old.smart = next.smart;
        old == *next
    }

    pub fn parse(raw: &str) -> Option<Self> {
        if raw.len() > 256 * 1024 || raw.contains('\0') {
            return None;
        }
        let mut map = BTreeMap::new();
        let mut tuning_valid = true;
        let mut controls = std::collections::BTreeSet::new();
        for line in raw.split('\n') {
            let line = line.trim_start_matches(|c: char| c.is_ascii_whitespace());
            let Some((key, value)) = line.split_once('=') else { continue };
            if key.starts_with('#') || key.len() > 40 {
                continue;
            }
            if let Some(valid) = tuning_value(key.trim_end(), value) {
                tuning_valid &= valid && key == key.trim_end() && line.len() < 512 && controls.insert(key);
            }
            if key == "STRATEGY" && map.contains_key(key) {
                map.insert(key, None); // authoritative: duplicates select fixed caps
            } else if !value.is_empty() || key == "STRATEGY" {
                map.entry(key).or_insert((value.len() < 512).then_some(value));
            }
        }
        let get = |k: &str| map.get(k).copied().flatten();
        let on = |k: &str| get(k).is_none_or(|s| s != "0" && !s.eq_ignore_ascii_case("false"));
        let yes = |k: &str| get(k).is_some_and(|s| s == "1" || s.eq_ignore_ascii_case("true"));
        let n = |k: &str, lo, hi, fallback| {
            get(k).map(number).filter(|v| (lo..=hi).contains(v)).unwrap_or(fallback)
        };
        let decimal = |k: &str, lo, fallback| {
            get(k).and_then(|s| s.split('#').next()).map(str::trim)
                .filter(|s| *s == "-1" || s.bytes().all(|b| b.is_ascii_digit()))
                .and_then(|s| s.parse::<i32>().ok())
                .filter(|v| (lo..=1000).contains(v)).unwrap_or(fallback)
        };
        let low = n("BATT_LOW", 5, 95, 20);
        let crit = n("BATT_CRIT", 1, 95, 10);
        let gain = n("PSI_GAIN", 0, 30, 5);
        let step = n("PSI_STEP", 1, 10, 5);
        let temp_in = n("FSM_TEMP_IN", 40, 100, 54);
        let temp_out = n("FSM_TEMP_OUT", 35, 99, 48);
        Some(Self {
            tuning_valid,
            smart: get("STRATEGY").is_some_and(|s| s.eq_ignore_ascii_case("smart")),
            interval: i64::from(n("INTERVAL", 2, 60, 5)),
            cpu: std::array::from_fn(|i| n(&format!("CPU_PCT_{}", TIERS[i]), 1, 100, [62, 67, 70, 80][i])),
            gpu: n("GPU_PCT", 1, 100, 49),
            cpu_curve: STATES.map(|s| ["BIG", "OTHER"].map(|g| n(&format!("FSM_CPU_{s}_{g}"), 0, 100, 0))),
            gpu_curve: STATES.map(|s| n(&format!("FSM_GPU_{s}"), 0, 100, 0)),
            app_profile: on("APP_PROFILE"),
            switch_tier: get("APP_SWITCH_TIER").map_or(0, |_| n("APP_SWITCH_TIER", 0, 3, 2)),
            bounds: on("FSM_BOUNDS"),
            alpha: n("FSM_ALPHA", 0, 1000, 0),
            learn: on("FSM_LEARN"),
            bias: decimal("FSM_BATTERY_BIAS", 0, 0),
            progress: decimal("FSM_LEARN_PROGRESS", -1, -1),
            rate: decimal("FSM_LEARN_RATE", 0, 80),
            charge_saver: yes("CHARGE_SAVER"),
            cool_perf: on("COOL_PERF"),
            temp_in,
            temp_out: temp_out.min(temp_in - 1),
            psi_mod: n("FSM_PSI_MOD", 0, 100, 30),
            psi_hi: n("FSM_PSI_HI", 0, 100, 50),
            warm: n("WARM_TEMP", 30, 90, 45),
            cool: n("COOL_TEMP", 30, 100, 55),
            hot: n("HOT_TEMP", 40, 100, 70),
            very_hot: n("VHOT_TEMP", 40, 110, 80),
            veto: n("VETO_TEMP", 30, 110, 60),
            th_high: n("TH_HIGH", 35, 110, 75),
            th_protect: n("TH_PROTECT", 0, 110, 0),
            psi: on("PSI_ADAPT"),
            gain: if gain < step { 0 } else { gain },
            step,
            hold: i64::from(n("PSI_HOLD", 5, 600, 30)),
            back: i64::from(n("PSI_BACK", 5, 600, 15)),
            up: n("ADAPT_UP_MAX", 0, 100, 15),
            down: n("ADAPT_DOWN_MAX", 0, 100, 30),
            // Keep the factory opt-out. AUTO_BATT also gates legacy fixed caps.
            batt: yes("BATT_STEP") && on("AUTO_BATT"),
            auto_batt: on("AUTO_BATT"),
            low,
            crit: if crit >= low { (low - 5).max(1) } else { crit },
            low_cut: n("BATT_LOW_CUT", 0, 30, 5),
            crit_cut: n("BATT_CRIT_CUT", 0, 30, 10),
            microamps: get("BATT_CURRENT_UNIT").is_some_and(|v| v.eq_ignore_ascii_case("ua")),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn asymmetric_duplicates_and_removed_options() {
        let c = Config::parse("STRATEGY=smart\nSTRATEGY=smart\nCPU_PCT_BIG=17\nCPU_PCT_BIG=99\n\
            BATT_CRIT=25\nPSI_GAIN=3\nFSM_LEARN_RATE=0.0\nFSM_TEMP_OUT=90").unwrap();
        assert!(!c.smart);
        assert_eq!((c.cpu[0], c.crit, c.gain, c.rate, c.temp_out), (17, 15, 0, 80, 53));
        let removed = "TH_CAP=1\nCHG_UNCAP=1\nBATT_CURRENT_PATH=/other\nFSM_CPU_HI_IN=5\n\
            FSM_SKIN_HI=7\nFSM_CUR_HEAVY=3000\nFSM_UP_S=8\nFSM_WARMUP_S=600\nFSM_MIN_GAME_BIG=93";
        assert_eq!(Config::parse(removed), Config::parse(""));
        assert!(Config::parse("BAD=\0").is_none());
    }
}
