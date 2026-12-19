// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0
//! Port of the smart CPU policy in socfreqd.c. The bridge passes snapshots by
//! value; the daemon still owns sampling, state publication and logging.
use std::ffi::{c_int as Int, c_long as Long};

const DEEP: Int = 0;
const LIGHT: Int = 1;
const MODERATE: Int = 2;
const HEAVY: Int = 3;
const SUSTAINED: Int = 4;
const GAMING: Int = 5;

fn valid(state: Int) -> Int {
    if (DEEP..=GAMING).contains(&state) {
        state
    } else {
        DEEP
    }
}

#[no_mangle]
pub extern "C" fn rs_sm_effective(key: Int, state: Int, prime: Int, clusters: Int) -> Int {
    let state = valid(state);
    if state < SUSTAINED && clusters != 1 && key & 3 == 0 && (DEEP..=HEAVY).contains(&prime) {
        state.min(prime)
    } else {
        state
    }
}

#[no_mangle]
pub extern "C" fn rs_sm_pct(key: Int, clusters: Int, state: Int, ceiling: Int, ov: Int) -> Int {
    let table = match (clusters, key & 3) {
        (2, 0) => [40, 60, 80, 100, 70, 100],
        (2, _) => [55, 75, 90, 100, 85, 100],
        _ => [45, 65, 85, 100, 80, 100],
    };
    let fraction = if ov > 0 { ov } else { table[valid(state) as usize] };
    (ceiling.clamp(1, 100).wrapping_mul(fraction) / 100).max(1)
}

#[repr(C)]
#[derive(Debug, PartialEq)]
pub struct Caps {
    max: Long,
    min: Long,
}

// Each endpoint is a (balanced, battery) pair in kHz. Keep the integer
// truncation before interpolation and the original f32 rounding afterwards.
type Pair = (Int, Int);
fn blend((balanced, battery): Pair, alpha: Int) -> Int {
    let delta = Long::from(battery - balanced).wrapping_mul(Long::from(alpha)) / 1000;
    balanced.wrapping_add(delta as Int)
}

fn lerp(low: Pair, high: Pair, alpha: Int, level: f32) -> Long {
    let a = blend(low, alpha);
    let b = blend(high, alpha);
    Long::from((a as f32 + b.wrapping_sub(a) as f32 * level + 0.5) as Int)
}

// C long can be narrower than long long (e.g. Android ILP32).
#[allow(clippy::unnecessary_cast)]
fn scale_khz(khz: Long, hw: Long, floor: Long, reference: i64, weight: f32) -> Long {
    if khz <= 0 {
        return floor;
    }
    let scaled = (khz as i64).wrapping_mul(hw as i64) / reference;
    // The clamp order matters on malformed hardware ranges (floor > hw).
    let scaled = (scaled as Long).min(hw).max(floor);
    let correction = ((scaled - khz) as f64 * f64::from(weight)) as Long;
    khz.wrapping_add(correction).min(hw).max(floor)
}

#[no_mangle]
pub extern "C" fn rs_sm_caps(slot: Int, state: Int, hw: Long, bottom: Long, alpha: Int) -> Caps {
    let t = [0.0_f32, 0.15, 0.45, 0.72, 0.62, 1.0][valid(state) as usize];
    let (reference, top, base) = if slot != 0 {
        (
            3_302_400,
            lerp((1_881_600, 921_600), (3_974_400, 1_632_000), alpha, t),
            lerp((883_200, 614_400), (1_881_600, 921_600), alpha, t),
        )
    } else {
        (
            2_035_200,
            lerp((1_190_400, 921_600), (2_611_200, 1_670_400), alpha, t),
            lerp((787_200, 307_200), (1_190_400, 921_600), alpha, t),
        )
    };
    let floor = if bottom > 0 { bottom } else { 300_000 };
    let w = if state == SUSTAINED { t.min(0.45) } else { t };
    let mut min = base.max(floor);
    let max = if hw > 0 {
        min = min.min(hw);
        scale_khz(top, hw, floor, reference, w)
    } else {
        top
    };
    Caps { max, min: min.min(max) }
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct Sample {
    current: Int,
    cpu: Int,
    gpu: Int,
    temp: Int,
    non_game: Int,
    screen: Int,
    streak: Int,
    hint: Int,
    peak: Int,
    psi: Int,
    ma: Int,
    charging: Int,
    skin: Int,
    adpf: Int,
    load: Int,
    load_again: Int,
    cpu_hi_in: Int,
    cpu_hi_out: Int,
    cpu_mod_in: Int,
    cpu_mod_out: Int,
    gpu_hi_in: Int,
    gpu_hi_out: Int,
    game_in: Int,
    game_out: Int,
    psi_hi: Int,
    psi_mod: Int,
    cur_heavy: Int,
    cur_mod: Int,
    skin_hi: Int,
    adpf_hi: Int,
    temp_in: Int,
    warmup_s: Int,
    session: Long,
    tick: Long,
}

#[repr(C)]
#[derive(Debug, PartialEq)]
pub struct Decision {
    state: Int,
    streak: Int,
}

fn positive(value: Int, fallback: Int) -> Int {
    if value > 0 { value } else { fallback }
}

fn reached(value: Int, threshold: Int) -> bool {
    threshold > 0 && value >= threshold
}

fn ticks(seconds: Int, fallback_ticks: Int) -> Int {
    if seconds > 0 { (seconds - 1) / 2 + 1 } else { fallback_ticks }
}

#[no_mangle]
pub extern "C" fn rs_sm_desired(s: Sample) -> Decision {
    let mut streak = s.streak;
    if s.screen == 0 {
        return Decision { state: DEEP, streak };
    }
    let high = s.current >= HEAVY;
    let hi = if high { positive(s.cpu_hi_out, 70) } else { positive(s.cpu_hi_in, 80) };
    let mid = if s.current >= MODERATE {
        positive(s.cpu_mod_out, 45)
    } else {
        positive(s.cpu_mod_in, 60)
    };
    let (mut heavy, mut moderate, some) = if s.cpu >= 0 {
        (s.cpu >= hi, s.cpu >= mid, s.cpu >= 50)
    } else {
        (s.load >= 2200, s.load >= 1600, s.load_again >= 1600)
    };
    if reached(s.psi, s.psi_hi) {
        heavy = true;
    } else if reached(s.psi, s.psi_mod) {
        moderate = true;
    }
    let gpu_hi = if high { positive(s.gpu_hi_out, 65) } else { positive(s.gpu_hi_in, 80) };
    let gpu_heavy = s.gpu >= gpu_hi;
    let hinted = s.non_game == 0 && s.hint != 0;
    let by_gpu = s.non_game == 0 && s.gpu >= positive(s.game_in, 90);
    if s.non_game != 0 {
        streak = 0;
    } else if hinted {
        streak = 6;
    } else if by_gpu {
        if streak < 6 {
            streak += 1;
        }
    } else if s.gpu < positive(s.game_out, 78) || s.current != GAMING {
        streak = 0;
    }
    let discharging = s.ma > 0 && s.charging == 0;
    let mut state = if hinted || (by_gpu && streak >= 6) {
        GAMING
    } else if by_gpu {
        HEAVY
    } else if heavy || (gpu_heavy && some) {
        if !discharging || s.ma >= s.cur_heavy { HEAVY } else { MODERATE }
    } else if moderate || gpu_heavy || (s.cpu < 0 && discharging && s.ma >= s.cur_mod)
        || (s.cpu >= 0 && s.peak >= 85)
    {
        MODERATE
    } else {
        LIGHT
    };
    let warming = s.session > 0 && s.tick.wrapping_sub(s.session) < Long::from(ticks(s.warmup_s, 23))
        && s.temp < 60;
    if !warming && state == HEAVY && (s.temp >= positive(s.temp_in, 54)
        || reached(s.skin, s.skin_hi) || reached(s.adpf, s.adpf_hi))
    {
        state = SUSTAINED;
    }
    Decision { state, streak }
}

#[repr(C)]
pub struct Start {
    tick: Long,
    session: Long,
    cpu_est: Int,
    cpu: Int,
    streak: Int,
}

#[no_mangle]
pub extern "C" fn rs_sm_begin(
    tick: Long, session: Long, est: Int, busy: Int, screen: Int, switch: Int, streak: Int,
) -> Start {
    let tick = tick.wrapping_add(1);
    let session = match (screen, session) {
        (0, _) => 0,
        (_, 0) => tick,
        _ => session,
    };
    let cpu_est = if busy < 0 {
        est
    } else if busy >= est {
        busy
    } else {
        est.wrapping_add(busy) / 2
    };
    Start {
        tick, session, cpu_est,
        cpu: if busy < 0 { busy } else { cpu_est },
        streak: if switch != 0 { 0 } else { streak },
    }
}

#[repr(C)]
#[derive(Default)]
pub struct Step {
    state: Int,
    want: Int,
    pending: Int,
    n: Int,
    fast: Int,
    non_game: Int,
    switch: Int,
    tier: Int,
    hint: Int,
    below: Int,
    screen: Int,
    busy: Int,
    peak: Int,
    disputed: Int,
    temp: Int,
    skin: Int,
    adpf: Int,
    temp_out: Int,
    skin_lo: Int,
    adpf_hi: Int,
    up_s: Int,
    down_s: Int,
    pair_s: Int,
    hold_s: Int,
    heavy_s: Int,
    game_s: Int,
    sustain_s: Int,
    tick: Long,
    entered: Long,
}

// Event IDs also select the original daemon reason and log in bridge.h.
const NON_GAME: Int = 1;
const PREHEAT: Int = 2;
const GAME_PACKAGE: Int = 3;
const REST: Int = 4;
const SINGLE_CORE: Int = 5;
const THERMAL: Int = 6;
const UP: Int = 7;
const DOWN: Int = 8;

#[repr(C)]
#[derive(Default)]
pub struct Action {
    state: Int,
    reason: Int,
    first_exit: Int,
    fast: Int,
    pending: Int,
    n: Int,
    wait: Int,
}

#[no_mangle]
pub extern "C" fn rs_sm_step(s: Step) -> Action {
    let mut a = Action { state: s.want, ..Action::default() };
    let exit = s.non_game != 0 && s.state == GAMING;
    if s.switch != 0 && s.tier > 0 {
        let target = s.tier.min(HEAVY).max(s.want);
        let current = if exit { s.want } else { s.state };
        if target > current {
            a.first_exit = Int::from(exit);
            a.reason = PREHEAT;
            a.state = target;
            return a;
        }
    }
    if exit {
        a.reason = NON_GAME;
        return a;
    }
    if s.hint != 0 && s.want == GAMING && s.state != GAMING {
        a.reason = GAME_PACKAGE;
        a.fast = s.fast;
        return a;
    }
    if s.want <= LIGHT && (MODERATE..SUSTAINED).contains(&s.state) && s.below != 0 {
        let fast = s.fast.wrapping_add(1);
        if fast >= 2 {
            a.reason = REST;
            return a;
        }
        a.fast = fast;
    }
    if s.screen != 0 && s.busy >= 0 && s.peak >= 85 && s.state < MODERATE && s.want == MODERATE {
        a.reason = SINGLE_CORE;
        return a;
    }
    a.pending = s.want;
    if s.pending == s.want {
        a.n = s.n.wrapping_add(1);
    }
    if s.want == s.state {
        return a;
    }
    let rising = s.want > s.state;
    let mut window = if rising { ticks(s.up_s, 2) } else { ticks(s.down_s, 5) };
    if s.want != SUSTAINED {
        if matches!((s.state, s.want), (MODERATE, HEAVY) | (HEAVY | SUSTAINED, MODERATE)) {
            window = window.max(ticks(s.pair_s, 3));
        }
        window += Int::from(s.disputed != 0);
    }
    let mut dwell = match s.state {
        HEAVY => ticks(s.heavy_s, 4),
        GAMING => ticks(s.game_s, 13),
        SUSTAINED => ticks(s.sustain_s, 12),
        _ => 0,
    };
    if s.state == SUSTAINED && (s.temp >= positive(s.temp_out, 48)
        || reached(s.skin, s.skin_lo) || reached(s.adpf, s.adpf_hi))
    {
        dwell = dwell.max(ticks(s.hold_s, 90));
    }
    let held = !rising && dwell > 0 && s.tick.wrapping_sub(s.entered) < Long::from(dwell);
    if held || a.n < window {
        a.wait = window.saturating_sub(a.n).max(1);
    } else {
        a.reason = if s.want == SUSTAINED { THERMAL } else if rising { UP } else { DOWN };
    }
    a
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn topology_and_envelopes() {
        assert_eq!(rs_sm_effective(4, HEAVY, LIGHT, 2), LIGHT);
        assert_eq!(rs_sm_effective(0, SUSTAINED, LIGHT, 2), SUSTAINED);
        assert_eq!(rs_sm_pct(0, 2, SUSTAINED, 50, 0), 35);
        assert_eq!(rs_sm_pct(1, 2, SUSTAINED, 50, 0), 42);
        assert_eq!(rs_sm_pct(1, 3, GAMING, 120, 72), 72);
        assert_eq!(rs_sm_caps(0, -1, 0, 0, 0), Caps { max: 1_190_400, min: 787_200 });
        assert_eq!(rs_sm_caps(1, GAMING, 3_302_400, 0, 1000), Caps { max: 1_632_000, min: 921_600 });
    }

    #[test]
    fn missing_cpu_uses_second_read_for_gpu_corroboration() {
        let sample = Sample { screen: 1, cpu: -1, gpu: 80, load: 1599, ..Sample::default() };
        assert_eq!(rs_sm_desired(sample).state, MODERATE);
        assert_eq!(rs_sm_desired(Sample { load_again: 1600, ..sample }).state, HEAVY);
        assert_eq!(rs_sm_desired(Sample { cpu: 90, temp: 59, session: 1, tick: 2, ..sample }).state, HEAVY);
        assert_eq!(rs_sm_desired(Sample { cpu: 90, temp: 60, session: 1, tick: 2, ..sample }).state, SUSTAINED);
    }

    #[test]
    fn game_streak_and_switch() {
        let mut sample = Sample { screen: 1, gpu: 95, ..Sample::default() };
        for n in 1..=6 {
            let d = rs_sm_desired(sample);
            assert_eq!(d.state, if n < 6 { HEAVY } else { GAMING });
            sample.streak = d.streak;
        }
        let b = rs_sm_begin(10, 3, 80, 20, 1, 1, sample.streak);
        assert_eq!((b.cpu, b.streak), (50, 0));
        let a = rs_sm_step(Step { state: GAMING, want: LIGHT, non_game: 1, switch: 1, tier: 2, ..Step::default() });
        assert_eq!((a.first_exit, a.reason, a.state), (1, PREHEAT, MODERATE));
    }

    #[test]
    fn pending_and_thermal_dwell() {
        let pair = Step { state: MODERATE, want: HEAVY, pending: HEAVY, n: 1, ..Step::default() };
        assert_eq!(rs_sm_step(pair).wait, 1);
        let hot = Step { state: SUSTAINED, want: LIGHT, pending: LIGHT, n: 8,
                         temp: 48, tick: 89, ..Step::default() };
        assert_eq!(rs_sm_step(Step { tick: 90, ..hot }).reason, DOWN);
        assert_eq!(rs_sm_step(hot).wait, 1);
    }
}
