// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0
// Port of src/fas_plan.h (C) 2026 梦笙Mess1on & Ktwo. No sampling or writes to devices.
//! Temporary LP64 ABI. The policy thread owns initialized state; batch and result
//! buffers may be uninitialized on output. C supplies distinct, aligned buffers.
use std::mem::MaybeUninit;

mod parse;

const MS: i64 = 1_000_000;
const SECOND: f64 = 1e9;
const WINDOW: usize = 2048;
const BATCH: usize = 128;
const SHORT: usize = 320;
const RATES: [i32; 20] = [
    24, 25, 30, 40, 45, 48, 50, 60, 72, 75, 80, 90, 96, 100, 120, 144, 165, 180, 200, 240,
];

#[repr(C)]
struct Tuning {
    margin_x10: i32,
    trim_pm: i32,
    correct: i32,
    low_fps: i32,
    observe: i32,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct Goal {
    avg: f64,
    low: i32,
}

#[repr(C)]
#[derive(Default)]
struct Stats {
    count: i32,
    avg: f64,
    low: f64,
}

#[repr(C)]
struct Batch {
    n: MaybeUninit<i32>,
    dt: [MaybeUninit<i64>; BATCH],
}

#[repr(C)]
struct Cadence {
    fps: i32,
    candidate: i32,
    votes: i32,
    n: i32,
    faster: i32,
    span: i64,
    vote_span: i64,
    dt: [i64; SHORT],
}

#[repr(C)]
struct Correction {
    n: i32,
    span: i64,
    dt: [i64; SHORT],
}

#[repr(C)]
struct Epoch {
    n: i32,
    short_n: i32,
    late: i32,
    misses: i32,
    dt: [i64; WINDOW],
    span: i64,
    short_span: i64,
}

// Only the prefix is initialized by SurfaceFlinger decoding. The C input
// contract requires n, and dt[0..n] when n is valid, to have been written.
unsafe fn samples(batch: Option<&Batch>) -> &[i64] {
    let Some(b) = batch else { return &[] };
    // SAFETY: n is initialized for an input batch (not a decode destination).
    let n = unsafe { b.n.assume_init() };
    if !(1..=BATCH as i32).contains(&n) {
        return &[];
    }
    // SAFETY: only the promised prefix, bounded above by the array length.
    unsafe { std::slice::from_raw_parts(b.dt.as_ptr().cast(), n as usize) }
}

#[no_mangle]
extern "C" fn rs_fas_band(c: &Cadence, period: i64) -> i32 {
    if !(8..=SHORT as i32).contains(&c.n)
        || !(300 * MS..=1400 * MS).contains(&c.span)
        || !(3 * MS..=100 * MS).contains(&period)
    {
        return 0;
    }
    let measured = c.n as f64 * SECOND / c.span as f64;
    let (mut best, mut fps) = (0.012, 0);
    for rate in RATES {
        if period * rate as i64 <= 1020 * MS {
            let error = (measured / rate as f64 - 1.0).abs();
            if error < best {
                (best, fps) = (error, rate);
            }
        }
    }
    if fps == 0 {
        return 0;
    }
    let ideal = SECOND / fps as f64;
    let turns = ideal / period as f64;
    let lower = turns as i64;
    let nearest = (turns + 0.5) as i64;
    let nominal = nearest * period;
    let tolerance = (nominal / 25).max(400_000);
    let product = (nominal * fps as i64) as f64;
    let mut uniform = (1..=10).contains(&nearest)
        && SECOND > product * 0.988
        && SECOND < product * 1.012;
    let mut fractional = true;
    let (mut one, mut two, mut regular) = (0, 0, 0);
    let (mut drift, mut lo, mut hi) = (0.0, 0.0_f64, 0.0_f64);
    for &d in &c.dt[..c.n as usize] {
        if d < MS || d as f64 > ideal * 3.0 {
            return 0;
        }
        uniform &= d as f64 <= nominal as f64 * 1.16;
        regular += i32::from((d - nominal).abs() <= tolerance);
        let ticks = (d + period / 2) / period;
        one += i32::from(ticks == lower);
        two += i32::from(ticks == lower + 1);
        fractional &= (d - ticks * period).abs() * 100 <= 9 * period;
        // Average alone cannot distinguish an alternating pace from two runs.
        drift += ticks as f64 - turns;
        lo = lo.min(drift);
        hi = hi.max(drift);
    }
    if (uniform && regular * 100 >= 96 * c.n)
        || (fractional
            && c.n >= 16
            && lower >= 1
            && (0.09..=0.91).contains(&(turns - lower as f64))
            && one >= 2
            && two >= 2
            && one + two == c.n
            && hi - lo <= 1.09)
    {
        fps
    } else {
        0
    }
}

#[no_mangle]
extern "C" fn rs_fas_goals_for(fps: i32, period: i64, tuning: Option<&Tuning>) -> Goal {
    let Some(t) = tuning else { return Goal::default() };
    if !(24..=240).contains(&fps)
        || !(MS..=100 * MS).contains(&period)
        || !(-50..=10).contains(&t.trim_pm)
        || !(0..=30).contains(&t.margin_x10)
        || !matches!(t.low_fps, 0 | 5..=240)
    {
        return Goal::default();
    }
    let scale = (3 * (1000 + t.trim_pm) - 5 * t.margin_x10).clamp(2850, 3000);
    let avg = (fps * scale) as f64 / 3000.0;
    let mut low = t.low_fps;
    if low == 0 {
        low = (fps * 4 + 4) / 5;
        let frame = 1_000_000_000 / fps as i64;
        let count = (frame + period / 50) / period;
        if count >= 1 && frame - count * period > period / 20 {
            low = low.min((990_000_000 / ((count + 1) * period)) as i32);
        }
    }
    Goal { avg, low }
}

// Both short windows keep the valid prefix of a rejected batch. A full
// batch can close only one window, even when it spans multiple thresholds.
fn push_short(n: &mut i32, span: &mut i64, dt: &mut [i64; SHORT], batch: &[i64]) -> Option<bool> {
    if batch.is_empty() || *n < 0 || *n as usize + batch.len() > SHORT {
        return None;
    }
    for &d in batch {
        if !(MS..=250 * MS).contains(&d) {
            return None;
        }
        dt[*n as usize] = d;
        *n += 1;
        *span = span.wrapping_add(d);
    }
    Some(*span >= 300 * MS && (*n >= 8 || *span >= 1100 * MS))
}

impl Cadence {
    fn reset_votes(&mut self, candidate: i32) {
        self.candidate = candidate;
        self.votes = 0;
        self.vote_span = 0;
    }

    fn learn(&mut self, batch: &[i64], period: i64, held: bool) -> i32 {
        if !(3 * MS..=100 * MS).contains(&period) || (held && self.fps == 0) {
            return -1;
        }
        match push_short(&mut self.n, &mut self.span, &mut self.dt, batch) {
            None => return -1,
            Some(false) => return i32::from(self.fps != 0),
            Some(true) => {}
        }
        let band = rs_fas_band(self, period);
        let span = self.span;
        let speed = self.n as f64 * SECOND / span as f64;
        self.n = 0;
        self.span = 0;
        if span > 1400 * MS || (held && (band > self.fps || speed > 1.10 * self.fps as f64)) {
            return -1;
        }
        self.faster = if self.fps != 0 && band == 0 && speed >= 1.15 * self.fps as f64 {
            self.faster.wrapping_add(1)
        } else {
            0
        };
        if self.faster >= 2 {
            return -1;
        }
        if band == 0 || band == self.fps {
            self.reset_votes(0);
        } else {
            if self.candidate != band {
                self.reset_votes(band);
            }
            self.votes = self.votes.wrapping_add(1);
            self.vote_span = self.vote_span.wrapping_add(span);
            let (votes, duration) = if self.fps != 0 && band > self.fps {
                (2, 600 * MS)
            } else {
                (5, 2400 * MS)
            };
            if self.votes >= votes && self.vote_span >= duration {
                if self.fps != 0 || held {
                    return -1;
                }
                self.fps = band;
                self.reset_votes(0);
            }
        }
        i32::from(self.fps != 0)
    }
}

#[no_mangle]
unsafe extern "C" fn rs_fas_learn(c: &mut Cadence, b: Option<&Batch>, period: i64, held: i32) -> i32 {
    // SAFETY: C supplies an input batch, not a decode destination.
    c.learn(unsafe { samples(b) }, period, held != 0)
}

impl Correction {
    fn correct(&mut self, batch: &[i64], g: Goal) -> bool {
        if g.avg <= 0.0 || g.low <= 0 {
            return false;
        }
        match push_short(&mut self.n, &mut self.span, &mut self.dt, batch) {
            None => return false,
            Some(false) => return true,
            Some(true) => {}
        }
        let n = std::mem::take(&mut self.n) as usize;
        let span = std::mem::take(&mut self.span);
        if n < 8 || span > 1400 * MS {
            return false;
        }
        let dt = &mut self.dt[..n];
        dt.sort_unstable();
        let mid = dt[n / 2] as f64;
        let tail = dt[(n * 9 - 1) / 10];
        // Ignore one isolated spike here, not in the long-window 1% low.
        if dt[n - 1] as f64 > mid * 1.38 && (dt[n - 2] as f64) < mid * 1.14 {
            return true;
        }
        g.avg * span as f64 <= n as f64 * 1.04e9 && tail as f64 * g.low as f64 <= 1.01e9
    }
}

#[no_mangle]
unsafe extern "C" fn rs_fas_correct(c: &mut Correction, b: Option<&Batch>, g: Goal) -> i32 {
    // SAFETY: C supplies an input batch, not a decode destination.
    i32::from(c.correct(unsafe { samples(b) }, g))
}

#[no_mangle]
extern "C" fn rs_fas_measure(e: &Epoch) -> Stats {
    if !(1..=WINDOW as i32).contains(&e.n) || e.span <= 0 {
        return Stats::default();
    }
    let mut stats = Stats {
        count: e.n,
        avg: e.n as f64 * SECOND / e.span as f64,
        low: 0.0,
    };
    if e.n >= 100 {
        let k = (e.n as usize).div_ceil(100);
        let mut tail = [0_i64; WINDOW.div_ceil(100)];
        for &d in &e.dt[..e.n as usize] {
            if d > tail[k - 1] {
                let mut j = k - 1;
                while j > 0 && tail[j - 1] < d {
                    tail[j] = tail[j - 1];
                    j -= 1;
                }
                tail[j] = d;
            }
        }
        let sum = tail[..k].iter().copied().fold(0_i64, i64::wrapping_add);
        if sum > 0 {
            stats.low = k as f64 * SECOND / sum as f64;
        }
    }
    stats
}

const COLLECT: i32 = 0;
const PASS: i32 = 1;
const MISS: i32 = 2;
const BAIL: i32 = 3;

impl Epoch {
    const EMPTY: Self = Self {
        n: 0,
        short_n: 0,
        late: 0,
        misses: 0,
        dt: [0; WINDOW],
        span: 0,
        short_span: 0,
    };

    fn evaluate(&mut self, batch: &[i64], g: Goal, limited: bool, out: &mut MaybeUninit<Stats>) -> i32 {
        if batch.is_empty() || self.n < 0 || self.n as usize + batch.len() > WINDOW {
            return BAIL;
        }
        for &d in batch {
            if !(MS..=250 * MS).contains(&d) {
                return BAIL;
            }
            self.dt[self.n as usize] = d;
            self.n += 1;
            self.span = self.span.wrapping_add(d);
            self.short_n = self.short_n.wrapping_add(1);
            self.short_span = self.short_span.wrapping_add(d);
            if d as f64 * g.avg > 1_120_000_000.0 {
                self.late = self.late.wrapping_add(1);
            }
            if self.short_span >= 500 * MS && self.short_n >= 12 {
                let bad = self.short_n as f64 * SECOND < self.short_span as f64 * g.avg * 0.80
                    && self.late.wrapping_mul(2) >= self.short_n;
                self.misses = if bad { self.misses.wrapping_add(1) } else { 0 };
                self.short_n = 0;
                self.late = 0;
                self.short_span = 0;
                if limited && self.misses >= 2 {
                    return BAIL;
                }
            }
        }
        if self.span < 6000 * MS || self.n < 300 {
            return if self.span > 30000 * MS { BAIL } else { COLLECT };
        }
        let stats = out.write(rs_fas_measure(self));
        *self = Self::EMPTY;
        if stats.avg >= g.avg && stats.low >= g.low as f64 {
            PASS
        } else {
            MISS
        }
    }
}

#[no_mangle]
unsafe extern "C" fn rs_fas_evaluate(
    e: &mut Epoch,
    b: Option<&Batch>,
    g: Goal,
    limited: i32,
    out: &mut MaybeUninit<Stats>,
) -> i32 {
    // SAFETY: C supplies an input batch, not a decode destination.
    e.evaluate(unsafe { samples(b) }, g, limited != 0, out)
}

#[no_mangle]
extern "C" fn rs_fas_compare_dt(a: &i64, b: &i64) -> i32 {
    a.cmp(b) as i32
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fractional_votes_require_time_and_phase() {
        let period = 8_333_333;
        let mut c = Cadence {
            fps: 0, candidate: 0, votes: 0, n: 0, faster: 0, span: 0, vote_span: 0, dt: [0; SHORT],
        };
        let mut batch = [period; 36];
        batch[24..].fill(2 * period);
        assert_eq!(c.learn(&batch, period, false), 0);
        assert_eq!(c.votes, 0);
        for triple in batch.as_chunks_mut::<3>().0 {
            triple.copy_from_slice(&[period, period, period * 2]);
        }
        for _ in 0..6 {
            assert_eq!(c.learn(&batch, period, false), 0);
        }
        assert_eq!(c.learn(&batch, period, false), 1);
        assert_eq!(c.fps, 90);
        assert_eq!(c.learn(&[period; 48], period, true), -1);
    }

    #[test]
    fn short_and_long_windows() {
        let goal = Goal { avg: 59.0, low: 48 };
        let mut e = Epoch::EMPTY;
        let mut out = MaybeUninit::uninit();
        let slow = [30 * MS; 18];
        assert_eq!(e.evaluate(&slow, goal, true, &mut out), COLLECT);
        assert_eq!(e.evaluate(&slow, goal, true, &mut out), BAIL);
        assert_eq!((e.n, e.misses), (34, 2));
        let mut q = Correction { n: 0, span: 0, dt: [0; SHORT] };
        let mut batch = [16_666_667; 60];
        batch[0] = 66_666_667;
        assert!(q.correct(&batch, goal));
        e = Epoch::EMPTY;
        assert_eq!(e.evaluate(&batch, goal, false, &mut out), COLLECT);
        batch[0] = batch[1];
        for _ in 0..4 {
            assert_eq!(e.evaluate(&batch, goal, false, &mut out), COLLECT);
        }
        assert_eq!(e.evaluate(&batch, goal, false, &mut out), MISS);
        assert_eq!((e.n, e.span), (0, 0));
    }
}
