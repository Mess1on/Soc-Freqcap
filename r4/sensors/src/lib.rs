// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0
//! Read-only R3 sensor and smart policy state. Supply one stable absolute
//! filesystem root (`/` or an isolated mirror), never one from configuration.
//! This crate owns no writer, thread, device handles or persisted state.
#![forbid(unsafe_code)]

mod adapt;
mod thermal_type;
mod config;
mod cpu;
mod energy;
mod model;
mod read;
mod smart;
mod acquire;

pub use model::kin_curves;
pub use energy::{charging_now, MeterSummary};
use config::Config;
use read::{Pressure, Root};
use std::path::{Path, PathBuf};

/// One snapshot from the actual policy model, not a second config reader.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Tuning {
    pub bounds: bool,
    pub learn: bool,
    pub bias: i32,
    pub progress: i32,
    pub rate: i32,
    pub weight: i32,
    pub confidence: i32,
    pub generation: u32,
    /// In-memory only. `env_change` retains a weakened prior, not a disk model.
    pub origin: &'static str,
    /// Completed sessions since the last observation environment change.
    pub sessions: i32,
    /// Decayed evidence weight (0..=4000), not a raw sample count.
    pub observations: i32,
    pub note: &'static str,
    pub low_battery: bool,
    pub hot: bool,
}

/// Invalid observations use -1 except missing junction temperature (0).
/// Percentages are suggestions, not authorization to change hardware state.
/// On handback ignore the entire projection, including the zero sentinels.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Sample {
    /// Oldest source time in CLOCK_BOOTTIME milliseconds. None is not fresh.
    pub measured_ms: Option<i64>,
    pub tuning: Option<Tuning>,
    /// The actual model's (policy, min kHz, max kHz) in LITTLE, BIG order.
    pub domains: Option<[(u32, i64, i64); 2]>,
    /// Per-core vendor ceilings. Zero means no vote, None means unverified.
    pub vendor: Option<[i64; 16]>,
    pub temperature_milli: i32,
    pub capacity: i32,
    pub charging: bool,
    /// Charging battery temperature in tenths of a degree Celsius, or -1.
    pub battery_temp_deci_c: i64,
    pub thermal_steps: i32,
    pub battery_cut: i32,
    /// Nonpositive CPU delta; apply once to global, not explicit app, caps.
    pub delta: i32,
    /// Unclipped-by-manual R3 dlt for diagnostics only. Never add to a cap.
    pub raw_delta: i32,
    /// BIG / MID2 / MID / LITTLE. Add `delta` once. Zero means not smart.
    pub smart_cpu: [i32; 4],
    /// More precise alternative to the rounded percentages, indexed by
    /// policy ID. Already includes delta. Zero = no hardware model available.
    /// Still intersect with manual, app, category and vendor caps before OPP selection.
    pub smart_max_khz: [i64; 16],
    /// Global-bounded GPU percentage before the consumer's battery rule.
    pub smart_gpu: i32,
    pub fsm: i32,
    pub psi_steps: i32,
    pub stall: i32,
    pub psi_base: i32,
    pub psi_frozen: i32,
    pub avg10x100: i32,
    pub psi_pct: i32,
    pub psi_total_us: Option<i64>,
    pub skin_c: i32,
    pub adpf: i32,
    pub smart_temp: i32,
    pub cpu_busy: i32,
    pub cpu_weighted: i32,
    pub peak: i32,
    pub prime: i32,
    pub gpu_busy: i32,
    pub wait: i32,
    pub alpha: i32,
    pub relief_mask: u32,
    pub current_ma: i64,
    pub power_mw: i64,
    /// Passive battery-accounting samples, never control inputs.
    pub daily_mw: Option<i64>,
    pub pack_temp: Option<i64>,
    pub pack_uv: Option<i64>,
    pub pack_full: Option<i64>,
    pub daily_gauge: Option<(i64,i64)>,
    pub energy_mj: u64,
    pub covered_ms: i64,
    pub off_ms: i64,
    pub off_uah: i64,
    pub meter: i32,
    pub stat_power: &'static str,
}

impl Default for Sample {
    fn default() -> Self {
        Self {
            measured_ms: None, tuning: None, domains: None, vendor: None,
            temperature_milli: 0, capacity: -1, charging: false, battery_temp_deci_c: -1,
            thermal_steps: 0,
            battery_cut: 0, delta: 0, raw_delta: 0, smart_cpu: [0; 4], smart_gpu: 0,
            smart_max_khz: [0; 16],
            fsm: 0, psi_steps: 0, stall: -1, psi_base: 0, psi_frozen: 0, avg10x100: 0,
            psi_pct: -1, psi_total_us:None, skin_c: -1, adpf: -1, smart_temp: -1, cpu_busy: -1,
            cpu_weighted: -1, peak: -1, prime: -1, gpu_busy: -1, wait: 0, alpha: 0,
            relief_mask: 0, current_ma: -1, power_mw: -1, daily_mw:None, pack_temp:None, pack_uv:None, pack_full:None, daily_gauge:None, energy_mj: 0,
            covered_ms: 0, off_ms: 0, off_uah: 0, meter: -1, stat_power: "unknown",
        }
    }
}

impl Sample {
    fn charging_hot(&self) -> bool {
        self.charging && self.battery_temp_deci_c >= 415
    }

    /// R3 eff_pct for one CPU target. Explicit app caps opt out of battery
    /// steps. The caller must still intersect the result with all hard caps.
    pub fn eff_pct(&self, base: i32, explicit: bool) -> i32 {
        let delta = if explicit { 0 } else { self.delta.min(0) };
        (base.clamp(1, 100) + delta).max(1)
    }
}

/// Parsed once per accepted config generation. No sampled values or
/// permissions are cached. The caller must invalidate on any input change.
#[derive(Clone)]
pub struct Prepared(Config, energy::MeterUnit);
impl Prepared {
    pub fn parse(raw:&str)->Option<Self> {
        Config::parse(raw).map(|config| Self(config, energy::MeterUnit::parse(raw)))
    }
}

/// One instance per daemon. Replacing the root starts an independent session.
#[derive(Default)]
pub struct Monitor {
    path: PathBuf,
    config: Option<Config>,
    last: i64,
    off: bool,
    last_c: i32,
    thermal_ms: Option<i64>,
    thermal: adapt::Thermal,
    adapt: adapt::Adapt,
    energy: energy::Energy,
    meter: energy::Meter,
    smart: smart::Smart,
    sampler: acquire::Sampler,
    category: Option<bool>,
}

impl Monitor {
    /// Optional caller-owned category evidence for the next step. Without it
    /// APP_PROFILE's R3 catch-all classifies a daily foreground as non-game.
    pub fn set_classified(&mut self, classified: bool) {
        self.category = Some(classified);
    }

    /// Independent passive meter view; never feeds policy inputs.
    pub fn interrupt_meter(&mut self) { self.meter.gap(); }
    pub fn discard_meter_interval(&mut self, previous:MeterSummary) { self.meter.reject(previous); }
    /// Only during a short extra step. Reuse the enumerated zones, not a cached temperature.
    pub fn ceiling_safe(&mut self,root:&Path,ms:i64)->bool {
        if self.path!=root || self.off || ms<self.last || ms<=0 {return false;}
        let Some(fs)=Root::new(root) else{return false;};
        let t=self.thermal.hottest(&fs,ms/1000,true);
        (1000..75000).contains(&t) && self.thermal.skin(&fs,ms/1000)<40 && fs.adpf()<=0
    }
    pub fn meter_summary(&self) -> MeterSummary {
        self.meter.summary()
    }

    /// Handback normally caches temperature and skips vendor ceilings. An
    /// authorized game needs fresh readings without activating daily controls.
    pub fn game_guards(&mut self, root: &Path, now_ms: i64, s: &mut Sample) {
        s.temperature_milli = 0;
        s.vendor = None;
        if self.path != root || self.last != now_ms || self.off || s.stat_power != "handback" { return; }
        let Some(fs) = Root::new(root) else { return };
        s.temperature_milli = self.thermal.hottest(&fs, now_ms / 1000, true);
        self.thermal_ms = Some(now_ms);
        self.last_c = s.temperature_milli / 1000;
        s.vendor = fs.vendor_caps();
        s.gpu_busy = fs.gpu_busy();
    }

    /// `now_ms` is monotonic elapsed time (include suspend for standby stats).
    /// `daily=false` is game/full/handback, not an inference from GPU load.
    pub fn step(&mut self, root: &Path, cfg: &str, now_ms: i64, screen_off: bool,
                daily: bool, fg_changed: bool) -> Sample {
        self.step_prepared(root,Prepared::parse(cfg).as_ref(),now_ms,screen_off,daily,fg_changed)
    }

    pub fn step_prepared(&mut self, root:&Path, prepared:Option<&Prepared>, now_ms:i64,
                         screen_off:bool, daily:bool, fg_changed:bool)->Sample {
        let mut s = Sample::default();
        let (fs, c, unit) = match (Root::new(root), prepared) {
            (Some(fs), Some(Prepared(c, unit))) => (fs, c, *unit),
            _ => {
                let same = self.path == root;
                let meter = std::mem::take(&mut self.meter);
                *self = if same { Self { path: root.to_owned(), ..Self::default() } }
                    else { Self::default() };
                if same {
                    let mut meter = meter;
                    meter.gap();
                    self.meter = meter;
                }
                return s;
            }
        };
        let classified = self.category.take().unwrap_or(c.app_profile);
        if self.path != root || now_ms < self.last {
            let same = self.path == root;
            let meter = std::mem::take(&mut self.meter);
            *self = Self { path: root.to_owned(), ..Self::default() };
            if same {
                let mut meter = meter;
                meter.gap();
                self.meter = meter;
            }
        }
        if now_ms < 0 { return s; }
        let now = now_ms / 1000;
        let active = daily && !screen_off;
        let changed = self.config.as_ref() != Some(c);
        // Startup with the screen on is not DEEP_IDLE. Initialize the same
        // LIGHT baseline as an explicit cap -> smart transition.
        let edge = self.config.as_ref().is_some_and(|prev| prev.smart) != c.smart;
        if changed && self.config.as_ref().is_some_and(|old| !old.same_environment(c)) {
            self.smart.model.adopt();
        }
        let live = changed || (active && (fg_changed || self.off || c.smart || c.th_protect > 0 || self.last_c >= c.th_high - 8
            || self.thermal_ms.is_none_or(|at| now_ms - at >= 5000)));
        s.temperature_milli = self.thermal.hottest(&fs, now, live);
        if live { self.thermal_ms = Some(now_ms); }
        self.last_c = s.temperature_milli / 1000;
        let pressure = if active {
            s.skin_c = self.thermal.skin(&fs, now);
            s.adpf = fs.adpf();
            fs.read("proc/pressure/cpu", 1024).and_then(|v| Pressure::parse(&v))
        } else { None };
        // Keep the exact kernel hundredths even for smart mode or PSI_ADAPT=0.
        // psi_pct remains the validity marker (-1) and the legacy rounded metric.
        s.avg10x100 = pressure.map_or(0, |p| p.avg);
        s.psi_pct = pressure.map_or(-1, Pressure::percent);
        s.psi_total_us = pressure.and_then(|p|p.total);
        self.energy.tick(&fs, c, now_ms, (screen_off,daily), &mut s, (&mut self.meter,unit));
        self.adapt.tick(c, now, active, pressure, &mut s);
        if edge { self.smart.strategy(c.smart); self.sampler = acquire::Sampler::default(); }
        let input = smart::Context {
            now_ms, screen_off, daily, fg_changed, classified, changed,
            waking: self.off && !screen_off,
        };
        self.smart.model.battery(c, &s);
        if c.smart { self.sampler.step(&fs, c, input, &mut s, &mut self.smart); }
        if active {
            s.vendor = fs.vendor_caps();
            if c.smart { s.domains = self.sampler.domains(); }
            s.measured_ms = if c.smart { self.smart.last_measurement() } else { self.thermal_ms };
        }
        if c.tuning_valid { s.tuning = Some(self.smart.model.snapshot(c, &s)); }
        self.last = now_ms;
        self.off = screen_off;
        if changed { self.config = Some(c.clone()); }
        s
    }
}
