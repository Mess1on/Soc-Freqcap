// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0
//! Natural A/B/B/A cohorts. A match may veto a trial, never authorize one.
//! No extra worker, power read, address, or package history. The caller
//! severs the time series at each foreground/configuration boundary.
use super::{receipt::Cpu, Input, Policy};
#[derive(Clone, Copy, Default)]
struct Record {
    domain: u32,
    base: i64,
    next: i64,
    khz: i64,
    members: u32,
    siblings: [i64; 16],
    load: i32,
    peak: i32,
    render: i32,
    gpu: i64,
    temp: i32,
    uv: i64,
    psi: i32,
    mw: i64,
}
impl Record {
    fn same(&self, r: &Self) -> bool {
        self.domain == r.domain
            && self.base == r.base
            && self.next == r.next
            && self.members == r.members
            && self.siblings == r.siblings
            && self.gpu == r.gpu
            && self.load.abs_diff(r.load) <= 5
            && self.peak.abs_diff(r.peak) <= 8
            && self.render.abs_diff(r.render) <= 6
            && self.uv.abs_diff(r.uv) <= 50000
            && self.temp.abs_diff(r.temp) <= 1500
            && self.psi.abs_diff(r.psi) <= 150
    }
}
#[derive(Default)]
pub(super) struct Pairing {
    anchor: Option<Record>,
    last: i64,
    last_mw: i64,
    dt: i64,
    sum: i64,
    n: u32,
    rows: [Record; 4],
    count: usize,
    block: [i64; 16],
    pub(super) pairs: u64,
    pub(super) vetoes: u64,
    pub(super) windows: u64,
}
impl Pairing {
    pub(super) fn boundary(&mut self) {
        let (pairs, vetoes, windows) = (self.pairs, self.vetoes, self.windows);
        *self = Self {
            pairs,
            vetoes,
            windows,
            ..Self::default()
        };
    }
    pub(super) fn allows(&self, id: usize, now: i64) -> bool {
        self.block.get(id).is_some_and(|t| now >= *t)
    }
    fn finish(&mut self, mut r: Record, now: i64) {
        self.windows += 1;
        r.mw = self.sum / (2 * self.dt);
        if self.count > 0 && !self.rows[0].same(&r) {
            self.count = 0;
        }
        self.rows[self.count] = r;
        self.count += 1;
        if self.count < 4 {
            return;
        }
        let [a, b, c, d] = self.rows;
        self.rows.rotate_left(1);
        self.count = 3;
        if a.khz != d.khz
            || b.khz != c.khz
            || a.khz == b.khz
            || !b.same(&c)
            || !b.same(&d)
            || !c.same(&d)
            || a.mw.abs_diff(d.mw) * 10 > a.mw as u64
            || b.mw.abs_diff(c.mw) * 10 > b.mw as u64
        {
            return;
        }
        let (mut low, mut high) = (a.mw + d.mw, b.mw + c.mw);
        if a.khz > b.khz {
            std::mem::swap(&mut low, &mut high);
        }
        self.pairs += 1;
        self.count = 0;
        // Natural windows cannot demonstrate causality; a weak result is only
        // a reason not to risk a new tightening in this short-lived session.
        if low * 100 >= high * 97 {
            self.vetoes += 1;
            self.block[r.domain as usize] = now.saturating_add(60_000);
        }
    }
    fn feed(&mut self, now: i64, r: Record) {
        let dt = now.saturating_sub(self.last);
        if self.dt > 1500 && self.anchor.is_some_and(|a| a.khz != r.khz) {
            self.count = 0;
        }
        if self
            .anchor
            .is_none_or(|a| !(100..=1500).contains(&dt) || !a.same(&r) || r.khz != a.khz)
        {
            if self.last <= 0
                || !(100..=1500).contains(&dt)
                || self.anchor.is_some_and(|a| !a.same(&r))
            {
                self.count = 0;
            }
            self.anchor = Some(r);
            self.dt = 0;
            self.sum = 0;
            self.n = 0;
        } else {
            self.sum += (self.last_mw + r.mw) * dt;
            self.dt += dt;
            self.n += 1;
            if self.dt >= 60000 && self.n >= 40 {
                self.finish(r, now);
                self.anchor = Some(r);
                self.dt = 0;
                self.sum = 0;
                self.n = 0;
            }
        }
        self.last = now;
        self.last_mw = r.mw;
    }
    pub(super) fn observe(&mut self, x: &Input, ps: &[Policy], rows: &[Cpu], gpu: i64, ok: bool) {
        let s = &x.sample;
        let mw = s.daily_mw.unwrap_or(0);
        let uv = s.pack_uv.unwrap_or(0);
        let pick = || {
            if !ok
                || gpu <= 0
                || !(1..=120000).contains(&mw)
                || !(2_500_000..=10_000_000).contains(&uv)
                || !(1000..75000).contains(&s.temperature_milli)
                || !(0..500).contains(&s.avg10x100)
                || s.psi_pct < 0
                || s.psi_steps != 0
                || s.gpu_busy >= 80
                || s.peak >= 55
                || s.wait > 0
                || s.relief_mask != 0
                || s.thermal_steps != 0
                || s.battery_cut != 0
                || ps.len() != rows.len()
            {
                return None;
            }
            let mut current = Record {
                mw,
                uv,
                gpu,
                load: s.cpu_busy,
                peak: s.peak,
                render: s.gpu_busy,
                temp: s.temperature_milli,
                psi: s.avg10x100,
                ..Default::default()
            };
            let mut found = false;
            for (p, row) in ps.iter().zip(rows) {
                let i = p.id as usize;
                let cur = row.state.cur_khz?;
                if i >= 16
                    || p.id != row.state.id
                    || !p.frequencies.contains(&cur)
                    || cur > row.state.max_khz?
                    || p.boost.contains(&cur)
                {
                    return None;
                }
                let base = row.goal;
                let next = p.snap(base.checked_sub(1)?);
                if p.frequencies.contains(&base) && next.is_some_and(|lo| cur == lo || cur == base)
                {
                    if found {
                        return None;
                    }
                    found = true;
                    current.domain = p.id;
                    current.members = p.members;
                    current.khz = cur;
                    current.base = base;
                    current.next = next?;
                } else {
                    current.siblings[i] = cur;
                }
            }
            found.then_some(current)
        };
        if let Some(r) = pick() {
            self.feed(x.now, r);
        } else {
            self.anchor = None;
            self.count = 0;
            self.last = 0;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn record(khz: i64, mw: i64) -> Record {
        Record {
            khz,
            mw,
            domain: 6,
            base: 1800,
            next: 1700,
            ..Default::default()
        }
    }
    fn play(p: &mut Pairing, start: i64, low: i64) {
        for (n, (k, m)) in [(1800, 2000), (1700, low), (1700, low), (1800, 2000)]
            .into_iter()
            .enumerate()
        {
            for j in 0..=60 {
                p.feed(start + (n as i64 * 61 + j) * 1000, record(k, m));
            }
        }
    }
    #[test]
    fn matched_series_can_only_veto() {
        let mut p = Pairing::default();
        play(&mut p, 10, 1980);
        assert_eq!((p.windows, p.pairs, p.vetoes), (4, 1, 1));
        assert!(!p.allows(6, 245000));
        assert!(p.allows(0, 245000));
        assert!(p.allows(6, 304000));
        p.boundary();
        assert!(p.allows(6, 245000));
        play(&mut p, 250000, 1700);
        assert_eq!((p.pairs, p.vetoes), (2, 1));
    }
    #[test]
    fn missing_data_switches_and_other_domains_cancel_evidence() {
        let mut p = Pairing::default();
        for i in 1..=61 {
            p.feed(i * 1000, record(1800, 2000));
        }
        assert_eq!(p.count, 1);
        p.feed(64000, record(1700, 1900));
        assert_eq!(p.count, 0);
        for i in 65..=124 {
            p.feed(i * 1000, record(1700, 1900));
        }
        let mut bad = record(1800, 1800);
        bad.siblings[2] = 500;
        p.feed(125000, bad);
        assert_eq!(p.count, 0);
        assert_eq!(p.vetoes, 0);
    }
}
