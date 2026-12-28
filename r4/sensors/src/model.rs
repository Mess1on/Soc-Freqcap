// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0
//! R3 upper envelopes (kHz); no minimum-frequency policy. Learning is
//! in-memory only: a single neutral bucket without wall-clock identity.
use crate::{config::Config, smart::{Context, Topology}, Sample, Tuning};

pub(crate) const GPU_CURVE: [i32; 6] = [20, 30, 50, 50, 50, 100];

/// Kin v3's inherited (unmodified) percentages: LITTLE, BIG, GPU. The
/// caller must supply the two proven physical domains in that order.
pub fn kin_curves(domains: [(i64, i64); 2], alpha: i32) -> Option<[[i32; 3]; 5]> {
    if !(0..=1000).contains(&alpha) || domains[0].1 >= domains[1].1
        || domains.iter().any(|&(lo, hi)| lo < 100_000 || lo >= hi || hi > 8_000_000)
    { return None; }
    Some(std::array::from_fn(|state| {
        let pct = |axis: usize| {
            let (min, hw) = domains[axis];
            ((envelope(axis == 1, min, hw, state, alpha) * 100 / hw) as i32).max(10)
        };
        [pct(0), pct(1), GPU_CURVE[state]]
    }))
}

fn blend(balanced: i32, battery: i32, alpha: i32) -> i32 {
    balanced + ((i64::from(battery - balanced) * i64::from(alpha)) / 1000) as i32
}

fn envelope(big: bool, min: i64, hw: i64, state: usize, alpha: i32) -> i64 {
    let t = [0.0_f32, 0.15, 0.45, 0.72, 0.62, 1.0][state];
    let (reference, a, b) = if big {
        (3_302_400, blend(1_881_600, 921_600, alpha), blend(3_974_400, 1_632_000, alpha))
    } else {
        (2_035_200, blend(1_190_400, 921_600, alpha), blend(2_611_200, 1_670_400, alpha))
    };
    let khz = (a as f32 + (b - a) as f32 * t + 0.5) as i64;
    let floor = if min > 0 { min } else { 300_000.min(hw) };
    let scaled = (khz * hw / reference).clamp(floor, hw);
    let w = if state == 4 { t.min(0.45) } else { t };
    (khz + ((scaled - khz) as f64 * f64::from(w)) as i64).clamp(floor, hw)
}

#[derive(Default)]
struct Session {
    start: i64,
    last: i64,
    samples: i64,
    pressure: i64,
    max_c: i32,
    skin: i32,
}

#[derive(Default)]
pub(crate) struct Model {
    low: bool,
    session: Option<Session>,
    trend: Option<(i64, i32)>,
    slope: i32,
    offset: i32,
    observations: i32,
    mean: i32,
    deviation: i32,
    sessions: i32,
    generation: u32,
}

impl Model {
    pub fn cancel(&mut self) { self.session = None; }

    pub fn adopt(&mut self) {
        self.cancel();
        self.offset /= 2;
        self.observations /= 4;
        self.mean = 0;
        self.deviation = 0;
        self.sessions = 0;
        self.generation = self.generation.saturating_add(1);
    }

    pub fn battery(&mut self, c: &Config, s: &Sample) {
        // Unlike upstream, the local UI accepts a low threshold up to 95.
        // Never toggle the latch every sample inside overlapping thresholds.
        if s.charging || s.capacity >= 40.max(c.low + 1) {
            self.low = false;
        } else if (0..=c.low).contains(&s.capacity) {
            self.low = true;
        }
    }

    pub fn battery_floor(&self, c: &Config, s: &Sample) -> i32 {
        if !c.auto_batt || !self.low || s.charging { 0 }
        else if (0..=c.crit).contains(&s.capacity) { 900 } else { 800 }
    }

    pub fn snapshot(&self, c: &Config, s: &Sample) -> Tuning {
        let note = if !c.learn { "disabled" } else if c.rate == 0 { "paused" }
            else if self.session.is_some() { "collecting" } else { "idle" };
        let hot = s.charging_hot()
            || (c.th_protect > 0 && s.temperature_milli >= c.th_protect * 1000)
            || s.temperature_milli >= c.th_high * 1000 || s.adpf >= 85
            || (c.smart && (s.smart_temp >= c.temp_in || s.smart_temp >= c.veto));
        Tuning {
            bounds: c.bounds, learn: c.learn, bias: c.bias, progress: c.progress, rate: c.rate,
            weight: self.weight(c), confidence: self.confidence(), generation: self.generation,
            origin: if self.generation == 0 { "new" } else { "env_change" },
            sessions: self.sessions, observations: self.observations,
            note,
            low_battery: self.low || (0..=c.low).contains(&s.capacity), hot,
        }
    }

    pub fn observe(&mut self, c: &Config, x: Context, s: &Sample, state: i32, pressure: bool) {
        if !c.learn || c.rate == 0 || !matches!(s.stat_power, "on" | "sensor")
            || s.cpu_busy < 0 || s.smart_temp < 0 || state == 5
        {
            self.cancel();
            return;
        }
        let now = x.now_ms;
        if self.session.as_ref().is_some_and(|prev| !(1..=8000).contains(&(now - prev.last))) {
            self.cancel();
        }
        if x.fg_changed { self.finish(c, s.charging); }
        let session = self.session.get_or_insert_with(|| Session { start: now, ..Session::default() });
        session.last = now;
        session.samples += 1;
        session.pressure += i64::from(pressure);
        session.max_c = session.max_c.max(s.smart_temp);
        session.skin = session.skin.max(s.skin_c);
    }

    pub fn finish(&mut self, c: &Config, charging: bool) {
        let Some(v) = self.session.take() else { return };
        let duration = (v.last - v.start) / 1000;
        if duration < 60 || v.samples < 8 || charging || !c.learn || c.rate == 0 { return; }
        let clean = v.max_c < c.cool;
        let trust = if clean { 100 } else { 40 };
        let weight = match duration { 0..=599 => 25, 600..=1799 => 50, 1800..=5399 => 100, _ => 125 };
        self.observations = (self.observations * 97 / 100 + weight * trust / 100).min(4000);
        let mut thermal = if v.max_c >= c.very_hot { 80 } else if v.max_c >= c.hot { 40 } else { 0 };
        if v.max_c >= c.veto { thermal += if (1..40).contains(&v.skin) { 50 } else { 100 }; }
        // Current and discharge do not prove that a task used excess energy.
        let dt = match (v.pressure * 100 / v.samples >= 20, thermal > 0, clean) {
            (true, true, _) => 0,
            (true, false, _) => -24,
            (false, true, _) => thermal,
            (false, false, true) => -12,
            _ => 0,
        };
        if self.sessions == 0 {
            self.mean = dt * 100;
        } else {
            let diff = dt * 100 - self.mean;
            self.mean += diff / 8;
            self.deviation += (diff.abs() - self.deviation) / 8;
        }
        self.sessions = (self.sessions + 1).min(1_000_000);
        self.offset = (self.offset + dt * c.rate * trust / 100_000).clamp(-2500, 1500);
    }

    fn confidence(&self) -> i32 {
        let mut conf = (self.observations * 1000 / 800).min(1000);
        if self.sessions >= 3 { conf = conf * (60_000 / (60 + self.deviation / 100)) / 1000; }
        conf
    }

    fn weight(&self, c: &Config) -> i32 {
        if c.progress >= 0 { return c.progress; }
        let conf = self.confidence();
        match conf {
            0..=349 => 250,
            350..=649 => 250 + 350 * (conf - 350) / 300,
            _ => 600 + 400 * (conf - 650) / 350,
        }
    }

    fn trend(&mut self, now: i64, temp: i32, charging: bool) -> i32 {
        if temp <= 0 {
            self.trend = None;
            self.slope = 0;
            return 0;
        }
        match self.trend {
            Some((at, prev)) if (0..=180).contains(&(now - at)) => {
                if now - at >= 30 {
                    let raw = (i64::from(temp - prev) * 60_000 / (now - at)).clamp(-60_000, 60_000);
                    self.slope = (self.slope + raw as i32) / 2;
                    self.trend = Some((now, temp));
                }
            }
            _ => {
                self.trend = Some((now, temp));
                self.slope = 0;
            }
        }
        let (start, rate) = if charging { (38, 1500) } else { (45, 3000) };
        if temp < start || self.slope <= rate { 0 }
        else { 120 * (self.slope.min(12_000) - rate) / (12_000 - rate) }
    }

    pub fn alpha(&mut self, memory: Option<i32>, c: &Config, x: Context, s: &Sample) -> i32 {
        if !c.bounds { return 0; }
        let mut a = c.alpha;
        let junction = s.temperature_milli / 1000;
        if c.learn {
            a = 500 + self.offset * self.weight(c) / 1000 + c.bias;
            a = a.max(self.battery_floor(c, s));
            let td = if s.skin_c < 6 { junction } else if junction >= 100 { (s.skin_c + 13).max(60) }
                else { s.skin_c + 13 };
            let veto = td >= c.veto;
            if veto { a = a.max(700); }
            else if td > c.warm { a += 150 * (td - c.warm) / (c.veto - c.warm); }
            if s.charging {
                let dc = s.battery_temp_deci_c;
                let warn = if s.power_mw >= 33_000 { 380 } else { 390 };
                if s.charging_hot() { a = a.max(800); }
                else if dc > 0 && x.screen_off { a = a.max(850); }
                else if (1..warn).contains(&dc) && !veto { a = a.min(450); }
            }
            let bump = self.trend(x.now_ms / 1000, td, s.charging);
            if !veto { a += bump; }
            if !x.screen_off {
                a += match memory.unwrap_or(0) { 2000.. => 100, 500.. => 50, _ => 0 };
            }
        }
        if c.charge_saver && s.charging { a += 100; }
        // A cool junction must not undo low-battery or hot-skin floors.
        if c.cool_perf && (1..=42).contains(&junction) && s.fsm <= 1
            && self.battery_floor(c, s) == 0 && !s.charging_hot() && s.smart_temp < c.veto
        { a -= 50; }
        a.clamp(0, 1000)
    }

    pub fn target(c: &Config, cpu: &Topology<'_>, tier: usize, state: usize, s: &mut Sample) -> i32 {
        let ceiling = c.cpu[tier];
        let ov = c.cpu_curve[state][usize::from(tier != 0)];
        let table = match (cpu.clusters, tier) {
            (2, 0) => [40, 60, 80, 100, 70, 100],
            (2, _) => [55, 75, 90, 100, 85, 100],
            _ => [45, 65, 85, 100, 80, 100],
        };
        let fraction = if ov > 0 { ov } else { table[state] };
        let fallback = (ceiling * fraction / 100).max(1);
        let tight = s.smart_temp >= c.temp_in || s.adpf >= 85;
        let trim = tier == 0 && state == 5 && s.gpu_busy >= 90 && tight;
        let adjusted = |pct: i32| (pct + s.delta).max(1);
        let hard = adjusted(ceiling);
        let mut lowest = None;
        for p in cpu.policies.iter().filter(|p| p.tier == tier) {
            let relief = s.relief_mask & (1 << p.id) != 0 && state != 4;
            let scale = |pct| p.hw * i64::from(pct) / 100;
            // BOUNDS percentages refer to hardware, not to the user ceiling.
            // Its battery cut belongs to the user ceiling, not to the curve.
            let mut limit = if c.bounds && ov >= 10 { scale(ov) }
                else if relief { scale(hard) }
                else if c.bounds { envelope(p.tier == 0, p.min, p.hw, state, s.alpha) }
                else { scale(adjusted(fallback)) };
            limit = limit.min(scale(hard));
            if trim { limit = limit * 92 / 100; }
            s.smart_max_khz[p.id] = limit;
            // Preserve the exact integer percentage when no curve or trim
            // was used, instead of truncating twice via kHz.
            let pct = if trim || (c.bounds && !relief && ov < 10) {
                (limit * 100 / p.hw) as i32
            } else if c.bounds && ov >= 10 { ov.min(hard) }
            else if relief { hard } else { adjusted(fallback) };
            lowest = Some(lowest.unwrap_or(hard).min(pct));
        }
        let pct = lowest.unwrap_or_else(|| {
            let base = if c.bounds && ov >= 10 { ov.min(hard) } else { adjusted(fallback) };
            if trim { base * 92 / 100 } else { base }
        });
        (pct.max(1) - s.delta).clamp(1, ceiling)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cool_perf_cannot_undo_low_battery_or_thermal_floors() {
        let c = Config::parse("STRATEGY=smart\nCOOL_PERF=1").unwrap();
        let mut m = Model::default();
        let mut s = Sample { temperature_milli: 39_000, smart_temp: 39, fsm: 1, ..Sample::default() };
        let x = Context::default();
        for (capacity, alpha) in [(20, 800), (10, 900), (-1, 800), (39, 800), (40, 450)] {
            s.capacity = capacity;
            m.battery(&c, &s);
            assert_eq!(m.alpha(None, &c, x, &s), alpha);
        }
        s.capacity = 8;
        m.battery(&c, &s);
        let off = Config::parse("AUTO_BATT=0").unwrap();
        assert_eq!(m.alpha(None, &off, x, &s), 450);
        s.charging = true;
        s.capacity = -1;
        s.battery_temp_deci_c = 415;
        m.battery(&c, &s);
        assert_eq!(m.alpha(None, &c, x, &s), 800);
        s.charging = false;
        s.skin_c = 47;
        s.smart_temp = 60;
        assert_eq!(m.alpha(None, &c, x, &s), 700);
        let custom = Config::parse("BATT_LOW=55").unwrap();
        s.capacity = 50;
        for _ in 0..5 {
            m.battery(&custom, &s);
            assert_eq!(m.battery_floor(&custom, &s), 800);
        }
        s.capacity = 56;
        m.battery(&custom, &s);
        assert_eq!(m.battery_floor(&custom, &s), 0);
    }

    #[test]
    fn provenance_counts_completed_sessions_and_decays_evidence() {
        let c = Config::parse("STRATEGY=smart\nFSM_LEARN_RATE=1000").unwrap();
        let mut m = Model::default();
        let s = Sample { stat_power: "on", cpu_busy: 25, smart_temp: 42, ..Sample::default() };
        let snapshot = |m: &Model| {
            let t = m.snapshot(&c, &s);
            (t.generation, t.origin, t.sessions, t.observations)
        };
        assert_eq!(snapshot(&m), (0, "new", 0, 0));
        for start in [1000, 71000] {
            for i in 0..=12 {
                m.observe(&c, Context {now_ms: start + i * 5000, ..Context::default()}, &s, 1, false);
            }
            m.finish(&c, false);
        }
        assert_eq!(snapshot(&m), (0, "new", 2, 49)); // 25 * 97 / 100 + 25
        m.adopt();
        assert_eq!(snapshot(&m), (1, "env_change", 0, 12));
        assert_eq!(snapshot(&Model::default()), (0, "new", 0, 0));
    }

    #[test]
    fn pressure_blocks_learning_stricter_caps_from_heat() {
        let c = Config::parse("FSM_LEARN_RATE=1000").unwrap();
        let mut model = Model::default();
        let s = Sample { stat_power: "sensor", cpu_busy: 85, smart_temp: 80, ..Sample::default() };
        for i in 0..=12 {
            model.observe(&c, Context { now_ms: i * 5000, ..Context::default() }, &s, 4, true);
        }
        model.finish(&c, false);
        assert_eq!((model.sessions, model.offset), (1, 0));
        for i in 0..=12 {
            model.observe(&c, Context { now_ms: i * 9000, ..Context::default() }, &s, 4, false);
        }
        model.finish(&c, false);
        assert_eq!(model.sessions, 1);
    }
}
