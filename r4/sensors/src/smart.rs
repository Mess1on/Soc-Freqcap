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
    pub again: i32,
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
    tick: i64,
    session: i64,
    entered: i64,
}

#[derive(Default)]
struct Load {
    busy: i32,
    fallback: i32,
    again: i32,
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
        self.entered = self.tick;
    }

    fn desired(&mut self, c: &Config, x: Context, v: &Load, s: &Sample) -> i32 {
        if x.fg_changed { self.streak = 0; }
        let high = self.state >= HEAVY;
        let (heavy, moderate, some) = if v.busy < 0 {
            (v.fallback >= 2200, v.fallback >= 1600, v.again >= 1600)
        } else {
            self.estimate = if v.busy >= self.estimate { v.busy } else { (self.estimate + v.busy) / 2 };
            (self.estimate >= if high { 70 } else { 80 },
             self.estimate >= if self.state >= MOD { 45 } else { 60 }, self.estimate >= 50)
        };
        let heavy = heavy || (c.psi_hi > 0 && s.psi_pct >= c.psi_hi);
        let moderate = moderate || (c.psi_mod > 0 && s.psi_pct >= c.psi_mod);
        let gpu_heavy = s.gpu_busy >= if high { 65 } else { 80 };
        let by_gpu = !x.classified && s.gpu_busy >= 90;
        if by_gpu {
            self.streak = (self.streak + 1).min(6);
        } else if x.classified || s.gpu_busy < 78 || self.state != GAME {
            self.streak = 0;
        }
        if by_gpu && self.streak >= 6 { return GAME; }
        if by_gpu || heavy || (gpu_heavy && some) {
            let warm = self.tick - self.session < 23 && s.smart_temp < 60;
            if !warm && s.smart_temp >= c.temp_in { SUSTAIN } else { HEAVY }
        } else if moderate || gpu_heavy || (v.busy >= 0 && s.peak >= 85) {
            MOD
        } else { LIGHT }
    }

    fn step(&mut self, c: &Config, x: Context, v: Load, s: &Sample) {
        self.tick = self.tick.saturating_add(1);
        if self.session == 0 { self.session = self.tick; }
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
            if self.fast >= 2 {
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
            HEAVY => 4,
            GAME => 13,
            SUSTAIN if s.smart_temp >= c.temp_out => 90,
            SUSTAIN => 12,
            _ => 0,
        };
        if (!up && self.tick - self.entered < dwell) || self.count < window {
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

fn safe_relief(c: &Config, s: &Sample) -> bool {
    s.cpu_busy >= 0 && matches!(s.stat_power, "on" | "sensor")
        && (0..c.temp_in).contains(&s.smart_temp) && s.adpf < 85
        && s.temperature_milli < c.th_high * 1000 && s.capacity >= 0
        && (!c.auto_batt || s.capacity > c.low)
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
            again: d.again,
            below: d.below,
            disputed: junction >= 100 && (6..47).contains(&s.skin_c),
        };
        self.fsm.step(c, x, load, s);
        let pressure = d.pressure;
        let safe = safe_relief(c, s);
        if safe && (preheat || pressure != 0) && now >= self.cooldown {
            self.until = now.saturating_add(1500);
            self.cooldown = now.saturating_add(5000);
        }
        self.mask = if !safe || now >= self.until { 0 } else if preheat { u32::MAX } else { pressure };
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
            return;
        }
        if x.waking {
            self.invalidate();
            self.fsm.enter(MOD);
            self.fsm.session = self.fsm.tick;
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
            if !safe_relief(c, s) { self.mask = 0; }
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
        let d = Demand { busy: 20, prime: 20, pressure: 0, fallback: -1, again: -1, below: false };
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
        for _ in 0..89 { f.step(&c, x, Load::default(), &hot); }
        assert_eq!(f.state, SUSTAIN);
        f.step(&c, x, Load::default(), &hot);
        assert_eq!(f.state, LIGHT);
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
