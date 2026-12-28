// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0
//! R3 smart_tick / rust/smart transitions, specialized to enabled paths.
//! App-list games hand back before this point. No current veto, no Min.
use crate::{config::Config, cpu::Policy, model::Model, Sample};

pub(crate) struct Topology<'a> {
    pub policies: &'a [Policy],
    pub clusters: usize,
}

/// One real sample. None means reuse the previous measurement without
/// advancing the FSM, the model's training window or the freshness clock.
pub(crate) struct Demand {
    pub busy: i32,
    pub prime: i32,
    pub pressure: u32,
    pub fallback: i32,
    pub below: bool,
}

const DEEP: i32 = 0;
const LIGHT: i32 = 1;
const MOD: i32 = 2;
const HEAVY: i32 = 3;
const SUSTAIN: i32 = 4;
// Inferred GPU load only: retain normal caps; the caller owns handback.
const GAME: i32 = 5;

#[derive(Clone, Copy, Default)]
pub(crate) struct Context {
    pub now_ms: i64,
    pub screen_off: bool,
    pub daily: bool,
    pub fg_changed: bool,
    pub classified: bool,
    pub changed: bool,
    pub waking: bool,
}

#[derive(Default)]
struct Fsm {
    state: i32,
    pending: i32,
    count: i32,
    fast: i32,
    streak: i32,
    estimate: i32,
    wait: i32,
    // BOOTTIME, not observation counts. Foreground notifications and sampler
    // cadence must not stretch or shorten Kin's real-time safety windows.
    now_ms: i64,
    session_ms: Option<i64>,
    entered_ms: i64,
}

#[derive(Default)]
struct Load {
    busy: i32,
    fallback: i32,
    below: bool,
    disputed: bool,
}

impl Fsm {
    fn enter(&mut self, state: i32) {
        self.state = state;
        self.pending = state;
        self.count = 0;
        self.fast = 0;
        self.wait = 0;
        self.entered_ms = self.now_ms;
    }

    fn desired(&mut self, c: &Config, x: Context, v: &Load, s: &Sample) -> i32 {
        if x.fg_changed { self.streak = 0; }
        let high = self.state >= HEAVY;
        let (heavy, moderate, some) = if v.busy < 0 {
            (v.fallback >= 2200, v.fallback >= 1600, v.fallback >= 1600)
        } else {
            self.estimate = if v.busy >= self.estimate { v.busy } else { (self.estimate + v.busy) / 2 };
            (self.estimate >= if high { 70 } else { 80 },
             self.estimate >= if self.state >= MOD { 45 } else { 60 }, self.estimate >= 50)
        };
        // PSI measures relative contention, not absolute CPU demand. A single
        // saturated thread still gets MOD via peak; it must not fake this floor.
        let queued = v.busy >= 45;
        let heavy = heavy || (queued && c.psi_hi > 0 && s.psi_pct >= c.psi_hi);
        let moderate = moderate || (queued && c.psi_mod > 0 && s.psi_pct >= c.psi_mod);
        let gpu_heavy = s.gpu_busy >= if high { 65 } else { 80 };
        let by_gpu = !x.classified && s.gpu_busy >= 90;
        if by_gpu {
            self.streak = (self.streak + 1).min(6);
        } else if x.classified || s.gpu_busy < 78 || self.state != GAME {
            self.streak = 0;
        }
        if by_gpu && self.streak >= 6 { return GAME; }
        if by_gpu || heavy || (gpu_heavy && some) {
            let warm = self.session_ms.is_some_and(|start| (0..45_000).contains(&(x.now_ms - start)))
                && s.smart_temp < 60 && s.smart_temp < c.veto;
            if !warm && s.smart_temp >= c.temp_in { SUSTAIN } else { HEAVY }
        } else if moderate || gpu_heavy || (v.busy >= 0 && s.peak >= 85) {
            MOD
        } else { LIGHT }
    }

    fn step(&mut self, c: &Config, x: Context, v: Load, s: &Sample) {
        self.now_ms = x.now_ms;
        self.session_ms.get_or_insert(x.now_ms);
        self.wait = 0;
        let want = self.desired(c, x, &v, s);
        let exit = x.classified && self.state == GAME;
        if x.fg_changed && c.switch_tier > 0 {
            let target = c.switch_tier.max(want);
            let current = if exit { want } else { self.state };
            if target > current {
                self.enter(target);
                return;
            }
        }
        if exit {
            self.enter(want);
            return;
        }
        if want <= LIGHT && (MOD..SUSTAIN).contains(&self.state) && v.below {
            self.fast += 1;
            if self.fast >= 2 && (self.state != HEAVY || self.now_ms - self.entered_ms >= 8_000) {
                self.enter(want);
                return;
            }
        } else { self.fast = 0; }
        if v.busy >= 0 && s.peak >= 85 && self.state < MOD && want == MOD {
            self.enter(MOD);
            return;
        }
        // First observation establishes pending with n=0. A two-tick
        // confirmation window therefore enters on the third observation.
        self.count = if self.pending == want { self.count.saturating_add(1) } else { 0 };
        self.pending = want;
        if want == self.state { return; }
        let up = want > self.state;
        let mut window = if up { 2 } else { 5 };
        if want != SUSTAIN {
            if matches!((self.state, want), (MOD, HEAVY) | (HEAVY | SUSTAIN, MOD)) {
                window = window.max(3);
            }
            window += i32::from(v.disputed);
        }
        let dwell = match self.state {
            HEAVY => 8_000,
            GAME => 25_000,
            SUSTAIN if s.smart_temp >= c.temp_out => 180_000,
            SUSTAIN => 24_000,
            _ => 0,
        };
        if (!up && self.now_ms - self.entered_ms < dwell) || self.count < window {
            self.wait = (window - self.count).max(1);
        } else {
            self.enter(want);
        }
    }
}

fn effective_temp(s: &Sample) -> i32 {
    let junction = if s.temperature_milli > 0 { s.temperature_milli / 1000 } else { -1 };
    if junction < 80 && s.skin_c > 5 { s.skin_c + 13 } else { junction }
}

// Kin scheduler: distinguish a queue from an isolated utilization spike.
// Without PSI, require BOTH high weighted load and load1 >= 4.00.
fn contended(s: &Sample, load1: i32) -> bool {
    if s.psi_pct < 0 { return s.cpu_weighted >= 85 && load1 >= 400; }
    s.psi_pct >= 20 && if s.cpu_weighted >= 0 { s.cpu_weighted >= 45 } else { load1 >= 400 }
}

fn safe_relief(c: &Config, s: &Sample, model: &Model) -> bool {
    s.cpu_busy >= 0 && s.stat_power == "on" && (1..7_500).contains(&s.power_mw)
        && (0..c.temp_in.min(c.veto)).contains(&s.smart_temp) && s.adpf < 85
        && s.temperature_milli < c.th_high * 1000 && s.capacity >= 0
        && (c.th_protect == 0 || s.temperature_milli < c.th_protect * 1000)
        && model.battery_floor(c, s) == 0
}

fn prime_step(previous: i32, busy: i32) -> i32 {
    if busy < 0 { return previous; }
    let state = if previous < 0 { HEAVY } else { previous };
    let want = match busy { 0..=7 => DEEP, 8..=29 => LIGHT, 30..=59 => MOD, _ => HEAVY };
    let exit = match state { HEAVY => 55, MOD => 25, _ => 4 };
    if want < state && busy > exit { state } else { want }
}

#[derive(Default)]
pub(crate) struct Smart {
    fsm: Fsm,
    pub(super) model: Model,
    prime: Option<i32>,
    last: Option<i64>,
    previous: Sample,
    until: i64,
    cooldown: i64,
    mask: u32,
}

impl Smart {
    pub fn last_measurement(&self) -> Option<i64> { self.last }

    fn invalidate(&mut self) {
        self.last = None;
        self.prime = None;
        self.mask = 0;
        self.until = 0;
        self.previous = Sample::default();
    }

    pub fn strategy(&mut self, smart: bool) {
        self.invalidate();
        self.fsm = Fsm::default();
        self.fsm.enter(if smart { LIGHT } else { DEEP });
        self.model.cancel();
    }

    fn advance(&mut self, d: Demand, c: &Config, x: Context, s: &mut Sample) {
        let now = x.now_ms;
        let busy = d.busy;
        let preheat = x.fg_changed && c.switch_tier > 0;
        if preheat || s.peak >= 85 {
            self.prime = None;
        } else if busy >= 0 {
            self.prime = Some(prime_step(self.prime.unwrap_or(-1), d.prime));
        }
        let junction = s.temperature_milli / 1000;
        s.smart_temp = effective_temp(s);
        let load = Load {
            busy,
            fallback: d.fallback,
            below: d.below,
            disputed: junction >= 100 && (6..47).contains(&s.skin_c),
        };
        self.fsm.step(c, x, load, s);
        let pressure = if contended(s, d.fallback) { d.pressure } else { 0 };
        let request = if preheat { u32::MAX } else { pressure };
        let safe = matches!(self.fsm.state, MOD | HEAVY) && safe_relief(c, s, &self.model);
        // Expired, unsafe or previous-foreground relief cannot re-arm inside
        // cooldown, migrate to a new domain or bypass thermal hold.
        if !safe || x.fg_changed || now >= self.until { self.mask = 0; }
        if safe && request != 0 && now >= self.cooldown {
            self.until = now.saturating_add(1500);
            self.cooldown = now.saturating_add(5000);
            self.mask = request;
        } else { self.mask &= request; }
        self.previous = *s;
        self.last = Some(now);
        self.model.observe(c, x, s, self.fsm.state, pressure != 0);
    }

    pub fn begin(&mut self, c: &Config, x: Context, s: &Sample) {
        if x.changed {
            self.until = 0;
            self.mask = 0;
            self.model.cancel();
            self.last = None; // Never call a pre-reload measurement fresh.
        }
        if x.screen_off {
            self.model.finish(c, s.charging);
            self.invalidate();
            self.fsm = Fsm::default();
        }
        if !x.daily {
            self.invalidate();
            self.model.cancel();
            // Handback breaks a load streak, not the ongoing screen session.
            // Never carry GAME or HEAVY evidence through a camera/listed game.
            if !x.screen_off {
                let session_ms = Some(self.fsm.session_ms.unwrap_or(x.now_ms));
                let mut next = Fsm { now_ms: x.now_ms, session_ms, ..Fsm::default() };
                if self.fsm.state == SUSTAIN {
                    next.enter(SUSTAIN);
                    next.entered_ms = self.fsm.entered_ms;
                } else { next.enter(LIGHT); }
                self.fsm = next;
            }
            return;
        }
        if x.waking {
            self.invalidate();
            self.fsm.now_ms = x.now_ms;
            self.fsm.enter(MOD);
            self.fsm.session_ms = Some(x.now_ms);
        }
    }

    pub fn check_half(&self) -> bool { self.fsm.state >= MOD }

    pub fn needs_sample(&self, x: Context) -> bool {
        let fast = self.last.is_some_and(|last| x.now_ms - last < 1200);
        x.daily && !x.screen_off && !(fast && !x.fg_changed && (self.mask == 0 || x.now_ms < self.until))
    }

    pub fn project(&mut self, c: &Config, x: Context, s: &mut Sample,
                   topology: Topology<'_>, demand: Option<Demand>, memory: Option<i32>) {
        if !x.daily { return; }
        if let Some(d) = demand {
            self.advance(d, c, x, s);
        } else if !x.screen_off {
            let old = self.previous;
            s.cpu_busy = old.cpu_busy;
            s.cpu_weighted = old.cpu_weighted;
            s.peak = old.peak;
            s.gpu_busy = old.gpu_busy;
            s.smart_temp = effective_temp(s);
            if x.now_ms >= self.until || !safe_relief(c, s, &self.model) { self.mask = 0; }
        }
        s.fsm = self.fsm.state;
        s.prime = self.prime.unwrap_or(-1);
        s.wait = self.fsm.wait;
        s.relief_mask = self.mask;
        s.alpha = self.model.alpha(memory, c, x, s);
        let state = s.fsm as usize;
        let gpu = c.gpu_curve[state];
        s.smart_gpu = c.gpu.min(if gpu > 0 { gpu } else { crate::model::GPU_CURVE[state] });
        s.smart_cpu = std::array::from_fn(|tier| {
            let effective = if tier == 0 && state < 4 && topology.clusters != 1 && s.prime >= 0 {
                state.min(s.prime as usize)
            } else { state };
            Model::target(c, &topology, tier, effective, s)
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pressure_and_freshness_replay_without_a_filesystem() {
        let c = Config::parse("STRATEGY=smart\nFSM_BOUNDS=1\nFSM_LEARN=1\n").unwrap();
        let mut smart = Smart::default();
        let mut x = Context { now_ms: 10_000, daily: true, ..Context::default() };
        let mut s = Sample { temperature_milli: 40_000, capacity: 80, cpu_busy: 20,
            gpu_busy: 5, ..Sample::default() };
        let topology = || Topology { policies: &[], clusters: 0 };
        smart.begin(&c, x, &s);
        assert!(smart.needs_sample(x));
        let d = Demand { busy: 20, prime: 20, pressure: 0, fallback: -1, below: false };
        smart.project(&c, x, &mut s, topology(), Some(d), None);
        let initial = s.alpha;
        for (dt, avg, delta) in [(100, 499, 0), (200, 500, 50), (350, 2000, 100)] {
            x.now_ms = 10_000 + dt;
            smart.begin(&c, x, &s);
            assert!(!smart.needs_sample(x));
            smart.project(&c, x, &mut s, topology(), None, Some(avg));
            assert_eq!((s.alpha, smart.last_measurement()), (initial + delta, Some(10_000)));
        }
        x.now_ms = 11_200;
        assert!(smart.needs_sample(x));
        x.daily = false;
        smart.begin(&c, x, &s);
        assert_eq!(smart.last_measurement(), None);
    }

    #[test]
    fn confirmation_pair_and_thermal_hold() {
        let c = Config::parse("STRATEGY=smart").unwrap();
        let x = Context::default();
        let s = Sample::default();
        let mut f = Fsm::default();
        f.enter(LIGHT);
        for state in [LIGHT, LIGHT, MOD] {
            f.step(&c, x, Load { busy: 70, ..Load::default() }, &s);
            assert_eq!(f.state, state);
        }
        for state in [MOD, MOD, MOD, HEAVY] {
            f.step(&c, x, Load { busy: 90, ..Load::default() }, &s);
            assert_eq!(f.state, state);
        }
        let hot = Sample { smart_temp: 60, ..s };
        for _ in 0..3 { f.step(&c, x, Load { busy: 90, ..Load::default() }, &hot); }
        assert_eq!(f.state, SUSTAIN);
        for t in 1..=179 {
            f.step(&c, Context { now_ms: t * 1000, ..x }, Load::default(), &hot);
        }
        assert_eq!(f.state, SUSTAIN);
        f.step(&c, Context { now_ms: 180_000, ..x }, Load::default(), &hot);
        assert_eq!(f.state, LIGHT);
    }

    #[test]
    fn warmup_uses_elapsed_time_and_heat_bypasses_it() {
        let c = Config::parse("STRATEGY=smart").unwrap();
        let s = Sample { smart_temp: 55, ..Sample::default() };
        let busy = || Load { busy: 90, ..Load::default() };
        for dt in [1_500, 5_000] {
            let mut f = Fsm::default();
            for now_ms in (0..45_000).step_by(dt as usize) {
                f.step(&c, Context { now_ms, ..Context::default() }, busy(), &s);
                assert_ne!(f.state, SUSTAIN);
            }
            for (index, state) in [HEAVY, HEAVY, SUSTAIN].into_iter().enumerate() {
                f.step(&c, Context { now_ms: 45_000 + index as i64 * dt, ..Context::default() }, busy(), &s);
                assert_eq!(f.state, state);
            }
        }
        let mut f = Fsm::default();
        for now_ms in [100, 1500, 3000] {
            f.step(&c, Context { now_ms, ..Context::default() }, busy(), &Sample { smart_temp: 60, ..s });
        }
        assert_eq!(f.state, SUSTAIN);
    }

    #[test]
    fn queue_is_not_utilization_and_fallback_requires_evidence() {
        let c = Config::parse("STRATEGY=smart").unwrap();
        let mut f = Fsm::default();
        let x = Context::default();
        let mut s = Sample { psi_pct: 85, cpu_weighted: 44, ..Sample::default() };
        for busy in [-1, 0, 12, 44] {
            assert_eq!(f.desired(&c, x, &Load { busy, ..Load::default() }, &s), LIGHT);
        }
        assert_eq!(f.desired(&c, x, &Load { busy: 45, ..Load::default() }, &s), HEAVY);
        assert!(!contended(&s, 700));
        s.cpu_weighted = 45; s.psi_pct = 20;
        assert!(contended(&s, -1));
        s.cpu_weighted = -1;
        assert!(!contended(&s, 399));
        assert!(contended(&s, 400));
        s.psi_pct = -1;
        assert!(!contended(&s, 400));
        s.cpu_weighted = 85;
        assert!(!contended(&s, 399));
        assert!(contended(&s, 400));
        s.psi_pct = 19;
        assert!(!contended(&s, 400));
    }

    #[test]
    fn relief_vetoes_on_cached_frames_and_handback_breaks_streaks() {
        let c = Config::parse("STRATEGY=smart").unwrap();
        let mut smart = Smart::default();
        smart.fsm.enter(MOD);
        let mut x = Context { now_ms: 1000, daily: true, ..Context::default() };
        let mut s = Sample { temperature_milli: 40_000, stat_power: "on", capacity: 70,
            power_mw: 7499, psi_pct: 30, cpu_weighted: 70, cpu_busy: 55, ..Sample::default() };
        let d = || Demand { busy: 70, prime: 70, pressure: 16, fallback: -1, below: false };
        let topology = || Topology { policies: &[], clusters: 0 };
        smart.project(&c, x, &mut s, topology(), Some(d()), None);
        assert_eq!(s.relief_mask, 16);
        x.now_ms += 100;
        s.power_mw = 7500;
        smart.project(&c, x, &mut s, topology(), None, None);
        assert_eq!((s.relief_mask, smart.last_measurement()), (0, Some(1000)));
        s.power_mw = 3000;
        x.now_ms += 100;
        smart.project(&c, x, &mut s, topology(), Some(d()), None);
        assert_eq!(s.relief_mask, 0);
        smart.fsm.enter(GAME);
        smart.fsm.streak = 6;
        smart.begin(&c, Context { daily: false, ..x }, &s);
        assert_eq!((smart.fsm.state, smart.fsm.streak, smart.fsm.session_ms), (LIGHT, 0, Some(1000)));
        smart.fsm.enter(SUSTAIN);
        smart.begin(&c, Context { daily: false, now_ms: 6000, ..x }, &s);
        assert_eq!((smart.fsm.state, smart.fsm.entered_ms), (SUSTAIN, 1200));
        smart.begin(&c, Context { screen_off: true, ..x }, &s);
        smart.begin(&c, Context { waking: true, now_ms: 9000, ..x }, &s);
        assert_eq!((smart.fsm.state, smart.fsm.session_ms), (MOD, Some(9000)));
    }

    #[test]
    fn gaming_streak_does_not_cross_foregrounds() {
        let c = Config::parse("STRATEGY=smart").unwrap();
        let mut f = Fsm::default();
        let s = Sample { gpu_busy: 95, ..Sample::default() };
        let x = Context::default();
        for _ in 0..5 { f.step(&c, x, Load::default(), &s); }
        f.step(&c, Context { fg_changed: true, ..x }, Load::default(), &s);
        assert_eq!(f.streak, 1);
        for _ in 0..7 { f.step(&c, x, Load::default(), &s); }
        assert_eq!(f.state, GAME);
        f.step(&c, Context { classified: true, ..x }, Load::default(), &s);
        assert_eq!((f.state, f.streak), (MOD, 0));
        assert_eq!(prime_step(-1, -1), -1);
        assert_eq!(prime_step(HEAVY, 56), HEAVY);
        assert_eq!(prime_step(HEAVY, 55), MOD);
    }
}
