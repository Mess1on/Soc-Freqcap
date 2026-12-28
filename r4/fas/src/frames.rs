// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0
// R4 observation implementation; the former R3 Rust/C comparison code is archived on legacy/c-reference.
// No C layout, uninitialized storage, tuning decisions or controller.
const MS: i64 = 1_000_000;
const SECOND: f64 = 1e9;
const RATES: [i32; 20] = [
    24, 25, 30, 40, 45, 48, 50, 60, 72, 75, 80, 90, 96, 100, 120, 144, 165, 180, 200, 240,
];

#[derive(Default)]
struct Ring {
    period: i64,
    anchor: i64,
}

fn fields(s: &str, header: bool) -> Option<i64> {
    let mut columns = s.split([' ', '\t', '\r']).filter(|v| !v.is_empty());
    let mut selected = 0;
    let width = if header { 1 } else { 3 };
    for i in 0..width {
        let field = columns.next()?;
        if !field.bytes().all(|b| b.is_ascii_digit()) { return None; }
        let value = field.parse::<i64>().ok()?;
        if header || i == 1 { selected = value; }
    }
    columns.next().is_none().then_some(selected)
}

impl Ring {
    // An empty successful batch means a fresh anchor, not zero FPS. Failed
    // decodes do not advance the anchor. Never join two runs across a hole.
    fn decode(&mut self, text: &str, now: i64) -> Result<Vec<i64>, &'static str> {
        let mut times = Vec::with_capacity(128);
        let (mut period, mut rows, mut hole) = (0, 0, false);
        for line in text.split('\n') {
            let s = line.trim_matches([' ', '\t', '\r']);
            if s.is_empty() { continue; }
            let present = fields(s, period == 0).ok_or("sequence")?;
            if period == 0 {
                if !(MS..=100 * MS).contains(&present) { return Err("sequence"); }
                period = present;
                continue;
            }
            rows += 1;
            if rows > 128 { return Err("sequence"); }
            if present == 0 || present == i64::MAX {
                hole = !times.is_empty();
                continue;
            }
            if present > now || times.last().is_some_and(|&t| t > present) {
                return Err("sequence");
            }
            if hole {
                times.clear();
                hole = false;
            }
            if times.last() != Some(&present) { times.push(present); }
        }
        let &last = times.last().ok_or("no_frames")?;
        if now - last > 250 * MS { return Err("no_frames"); }
        if self.anchor == 0 {
            *self = Self { period, anchor: last };
            return Ok(Vec::new());
        }
        if period != self.period { return Err("sequence"); }
        let start = times.iter().position(|&t| t == self.anchor).ok_or("sequence")?;
        if start + 1 == times.len() { return Err("no_frames"); }
        let mut batch = Vec::with_capacity(times.len() - start - 1);
        for pair in times[start..].windows(2) {
            let d = pair[1] - pair[0];
            if !(MS..=250 * MS).contains(&d) || d * 2 < period { return Err("sequence"); }
            batch.push(d);
        }
        self.anchor = last;
        Ok(batch)
    }
}

#[derive(Default)]
struct Cadence {
    fps: i32,
    candidate: i32,
    votes: i32,
    faster: i32,
    span: i64,
    vote_span: i64,
    dt: Vec<i64>,
}

fn band(dt: &[i64], span: i64, period: i64) -> i32 {
    if !(8..=320).contains(&dt.len()) || !(300 * MS..=1400 * MS).contains(&span)
        || !(3 * MS..=100 * MS).contains(&period) { return 0; }
    let n = dt.len() as i32;
    let measured = n as f64 * SECOND / span as f64;
    let (mut best, mut fps) = (0.012, 0);
    for rate in RATES {
        if period * rate as i64 <= 1020 * MS {
            let error = (measured / rate as f64 - 1.0).abs();
            if error < best { (best, fps) = (error, rate); }
        }
    }
    // Non-standard panels can expose an integer divisor not in the common bands.
    // Require measured throughput AND the panel's own period, not just a rounded FPS.
    if fps == 0 {
        let divider = (SECOND / (period as f64 * measured)).round();
        let panel_rate = SECOND / (period as f64 * divider);
        let candidate = panel_rate.round() as i32;
        if (1.0..=10.0).contains(&divider) && (24..=240).contains(&candidate)
            && (panel_rate - candidate as f64).abs() < 0.25 && (measured / panel_rate - 1.0).abs() < 0.01 {
            fps = candidate;
        }
    }
    if fps == 0 { return 0; }
    let ideal = SECOND / fps as f64;
    let turns = ideal / period as f64;
    let lower = turns as i64;
    let nearest = (turns + 0.5) as i64;
    let nominal = nearest * period;
    let tolerance = (nominal / 25).max(400_000);
    let product = (nominal * fps as i64) as f64;
    let mut uniform = (1..=10).contains(&nearest)
        && SECOND > product * 0.988 && SECOND < product * 1.012;
    let mut fractional = true;
    let (mut one, mut two, mut regular) = (0, 0, 0);
    let (mut drift, mut lo, mut hi) = (0.0, 0.0_f64, 0.0_f64);
    for &d in dt {
        if d < MS || d as f64 > ideal * 3.0 { return 0; }
        uniform &= d as f64 <= nominal as f64 * 1.16;
        regular += i32::from((d - nominal).abs() <= tolerance);
        let ticks = (d + period / 2) / period;
        one += i32::from(ticks == lower);
        two += i32::from(ticks == lower + 1);
        fractional &= (d - ticks * period).abs() * 100 <= 9 * period;
        drift += ticks as f64 - turns;
        lo = lo.min(drift);
        hi = hi.max(drift);
    }
    if (uniform && regular * 100 >= 96 * n)
        || (fractional && n >= 16 && lower >= 1
            && (0.09..=0.91).contains(&(turns - lower as f64))
            && one >= 2 && two >= 2 && one + two == n && hi - lo <= 1.09)
    { fps } else { 0 }
}

impl Cadence {
    fn reset_votes(&mut self, candidate: i32) {
        self.candidate = candidate;
        self.votes = 0;
        self.vote_span = 0;
    }

    // False invalidates the old cadence and the old window, not the new batch.
    fn learn(&mut self, batch: &[i64], period: i64) -> bool {
        if !(3 * MS..=100 * MS).contains(&period) || self.dt.len() + batch.len() > 320 {
            return false;
        }
        self.dt.extend_from_slice(batch);
        self.span += batch.iter().sum::<i64>();
        if self.span < 300 * MS || (self.dt.len() < 8 && self.span < 1100 * MS) { return true; }
        let span = std::mem::take(&mut self.span);
        let band = band(&self.dt, span, period);
        let speed = self.dt.len() as f64 * SECOND / span as f64;
        self.dt.clear();
        if span > 1400 * MS { return false; }
        self.faster = if self.fps != 0 && band == 0 && speed >= 1.15 * self.fps as f64 {
            self.faster + 1
        } else { 0 };
        if self.faster >= 2 { return false; }
        if band == 0 || band == self.fps {
            self.reset_votes(0);
        } else {
            if self.candidate != band { self.reset_votes(band); }
            self.votes += 1;
            self.vote_span += span;
            let (votes, duration) = if self.fps != 0 && band > self.fps {
                (2, 600 * MS)
            } else { (5, 2400 * MS) };
            if self.votes >= votes && self.vote_span >= duration {
                if self.fps != 0 { return false; }
                self.fps = band;
                self.reset_votes(0);
            }
        }
        true
    }
}

#[derive(Clone, Copy, Default, Debug)]
pub(crate) struct Stats {
    pub count: usize,
    pub avg: f64,
    pub low: f64,
    pub jank: usize,
    pub lost: usize,
}

#[derive(Default)]
struct Epoch {
    span: i64,
    dt: Vec<i64>,
}

impl Epoch {
    fn measure(&self, fps: i32, period: i64) -> Stats {
        let count = self.dt.len();
        if count == 0 { return Stats::default(); }
        let mut stats = Stats { count, avg: count as f64 * SECOND / self.span as f64, ..Stats::default() };
        // 1% low = throughput of the slowest ceil(N/100) *intervals*,
        // never an average of per-frame FPS. Keep spikes in both aggregates.
        if count >= 100 {
            let k = count.div_ceil(100);
            let mut tail = [0_i64; 21];
            for &d in &self.dt {
                if d > tail[k - 1] {
                    let mut j = k - 1;
                    while j > 0 && tail[j - 1] < d {
                        tail[j] = tail[j - 1];
                        j -= 1;
                    }
                    tail[j] = d;
                }
            }
            stats.low = k as f64 * SECOND / tail[..k].iter().sum::<i64>() as f64;
        }
        // Passive history only, not R3 control inputs. Treat the longer beat of
        // a fractional cadence as normal. Estimate missed game frames, not VSYNCs.
        if fps > 0 && period > 0 {
            let rate = i64::from(fps);
            let ideal = 1_000_000_000 / rate;
            let beats = ((ideal + period - 1 - period / 50) / period).max(1);
            let ceiling = (beats * period * 109 / 100).max(1_120_000_000 / rate);
            for &d in &self.dt {
                if d > ceiling {
                    stats.jank += 1;
                    stats.lost += ((d * rate + 500 * MS) / 1_000_000_000 - 1).max(0) as usize;
                }
            }
        }
        stats
    }
}

#[derive(Default)]
pub(crate) struct Frames {
    ring: Ring,
    pub(crate) batch: Vec<i64>,
    cadence: Cadence,
    epoch: Epoch,
    last: Option<Stats>,
}

impl Frames {
    pub fn fps(&self) -> i32 { self.cadence.fps }
    pub fn period(&self) -> i64 { self.ring.period }
    pub fn fresh(&self, ns: i64) -> bool {
        self.ring.anchor > 0 && (0..=250 * MS).contains(&ns.saturating_sub(self.ring.anchor))
    }
    pub fn stats(&self) -> Stats {
        self.last.unwrap_or_else(|| self.epoch.measure(self.fps(), self.period()))
    }

    pub fn sample(&mut self, text: &str, now_ns: i64) -> Result<(), &'static str> {
        let batch = self.ring.decode(text, now_ns)?;
        self.batch.clone_from(&batch);
        if batch.is_empty() { return Ok(()); }
        if !self.cadence.learn(&batch, self.ring.period) {
            self.cadence = Cadence::default();
            self.epoch = Epoch::default();
            self.last = None;
        }
        if self.epoch.dt.len() + batch.len() > 2048 { return Err("sequence"); }
        self.epoch.span += batch.iter().sum::<i64>();
        self.epoch.dt.extend_from_slice(&batch);
        if self.epoch.span >= 6000 * MS && self.epoch.dt.len() >= 300 {
            self.last = Some(self.epoch.measure(self.fps(), self.period()));
            self.epoch = Epoch::default();
        } else if self.epoch.span > 30_000 * MS { return Err("sequence"); }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strict_present_times_and_anchor() {
        let mut r = Ring::default();
        let now = 2000 * MS;
        let seed = "8333333\n0 0 0\n0 1950000000 2\n1 1966666667 2\n";
        assert_eq!(r.decode(seed, now), Ok(vec![]));
        for raw in [
            "8333333\n0 1966666667 2\n0 0 0\n0 1990000000 2",
            "8333333\n0 1966666667 2\n0 1969666667 2",
            "8333333\n0 1966666667 2\n0 1900000000 2",
            "16666667\n0 1966666667 0",
            "8333333\n0 2000000001 2",
            "8333333\n0 9999999999999999999999999 0",
            "8333333\n0 +1966666667 0",
            "8333333\n1 1966666667 0 1",
            "8333333\n0 1966666667",
            "8333333\n1 1990000000 2",
        ] {
            assert_eq!(r.decode(raw, now), Err("sequence"), "{raw}");
            assert_eq!(r.anchor, 1_966_666_667);
        }
        let oversized = format!("8333333\n{}", "1 1966666667 2\n".repeat(129));
        assert_eq!(r.decode(&oversized, now), Err("sequence"));
        for raw in [seed, "8333333\n0 1000000000 2", "8333333\n0 9223372036854775807 2"] {
            assert_eq!(r.decode(raw, now), Err("no_frames"));
        }
        let next = "8333333\r\n0 1966666667 0\n0 1966666667 2\n0\t1983333334 2\n0 2000000000 0\n";
        assert_eq!(r.decode(next, now), Ok(vec![16_666_667, 16_666_666]));
        assert_eq!(r.anchor, now);
    }

    #[test]
    fn fractional_votes_require_time_and_phase() {
        let period = 8_333_333;
        let mut c = Cadence::default();
        let mut batch = [period; 36];
        batch[24..].fill(2 * period);
        assert!(c.learn(&batch, period));
        assert_eq!(c.votes, 0);
        for triple in batch.chunks_exact_mut(3) {
            triple.copy_from_slice(&[period, period, period * 2]);
        }
        for _ in 0..6 { assert!(c.learn(&batch, period)); }
        assert_eq!(c.fps, 0);
        assert!(c.learn(&batch, period));
        assert_eq!(c.fps, 90);
        let e = Epoch { span: batch.iter().sum(), dt: batch.to_vec() };
        let stats = e.measure(c.fps, period);
        assert_eq!((stats.jank, stats.lost), (0, 0));
        assert!(c.learn(&[period; 48], period));
        assert!(!c.learn(&[period; 48], period));
    }

    #[test]
    fn panel_derived_cadence_is_not_arbitrary_throughput() {
        for hz in [84, 108, 144, 185, 240] {
            let period = 1_000_000_000 / hz;
            assert_eq!(band(&[period; 84], 84 * period, period), hz as i32);
        }
        assert_eq!(band(&[11_900_000; 40], 476_000_000, 8_333_333), 0);
    }

    #[test]
    fn slow_tail_includes_every_spike() {
        let mut dt = vec![10 * MS; 101];
        dt[3] = 50 * MS;
        let mut epoch = Epoch { span: dt.iter().sum(), dt };
        let s = epoch.measure(100, 10 * MS);
        assert_eq!((s.count, s.jank, s.lost), (101, 1, 4));
        assert_eq!(format!("{:.2} {:.2}", s.avg, s.low), "96.19 33.33");
        epoch.dt.truncate(99);
        epoch.span = epoch.dt.iter().sum();
        assert_eq!(epoch.measure(0, 10 * MS).low, 0.0);
    }
}
