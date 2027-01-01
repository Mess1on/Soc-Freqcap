// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0
//! Cadence, frame-time feedback and CPU headroom use separate units.
use super::{Config, Policy, MS};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Correction { Off, Delay, Thermal }

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Budget {
    fps: i64,
    trim: i64,
    margin_khz: i64,
    slow_beat: i64,
    correction: Correction,
}

impl Budget {
    pub fn read(cfg: &Config, fps: i64, period: i64) -> Option<Self> {
        let get = |key, default| if cfg.fields.contains(key) {
            let raw = cfg.fields.get(key)?;
            let n = raw.parse::<i64>().ok()?;
            (n.to_string() == raw).then_some(n)
        } else { Some(default) };
        let trim = get("FAS_TARGET_PM", 0)?;
        let offset = get("FAS_MARGIN_MHZ", 0)?;
        let correction = match get("FAS_CORRECT", 1)? {
            0 => Correction::Off,
            1 => Correction::Delay,
            2 => Correction::Thermal,
            _ => return None,
        };
        if !(24..=240).contains(&fps) || !(3*MS..=100*MS).contains(&period)
            || period*fps > 1020*MS || !(-50..=100).contains(&offset) || !(-50..=10).contains(&trim) {
            return None;
        }
        let ideal = 1000*MS / fps;
        let beats = ((ideal + period - 1 - period/50)/period).max(1);
        Some(Self {fps,trim,margin_khz:offset*1000,slow_beat:(beats*period).max(ideal),correction})
    }

    // Estimate the reserve from this domain's normal OPP spacing. It is a
    // capacity budget, not an OPP to write or a per-chip calibration constant.
    pub fn reserve(self, p: &Policy) -> i64 {
        let mut gaps = p.frequencies.windows(2)
            .filter(|w| !p.boost.contains(&w[0]) && !p.boost.contains(&w[1]))
            .map(|w| w[1]-w[0]).filter(|&v| v>0).collect::<Vec<_>>();
        gaps.sort_unstable();
        let step = gaps.get(gaps.len()/2).copied().unwrap_or(300_000);
        let base = ((240_000 + step - 1) / step * step).clamp(240_000,300_000);
        base + self.margin_khz
    }
}

#[derive(Default)]
pub(super) struct Thermal {
    last: Option<i64>,
    tenths: i64,
}
impl Thermal {
    pub fn target(&mut self, b: Budget, at: i64, warm: bool) -> f64 {
        let nominal = (b.fps * (1000+b.trim)) as f64 / 1000.0;
        if b.correction != Correction::Thermal { return nominal; }
        let last = self.last.get_or_insert(at);
        if at-*last >= 1000 {
            *last += 1000;
            self.tenths = (self.tenths + if warm {-1} else {1}).clamp(-30,0);
        }
        nominal + self.tenths as f64 / 10.0
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Feedback { Wait, Reduce, Relax }

/// Time the new ceiling gets before its frames may be measured.
const SETTLE_MS: i64 = 1200;

#[derive(Default)]
pub(super) struct Window {
    span: i64,
    n: i64,
    mean: f64,
    m2: f64,
    filtered: Option<f64>,
    debt: i64,
    pub settle_until: i64,
}

impl Window {
    /// A new ceiling invalidates everything measured at the old one: clear stale means and
    /// filtering, but preserve outstanding frame debt for immediate safety.
    pub fn isolate(&mut self, at: i64) {
        (self.span, self.n, self.mean, self.m2, self.filtered) = (0, 0, 0.0, 0.0, None);
        self.settle_until = at.saturating_add(SETTLE_MS);
    }

    fn delay(&mut self, raw: f64, mode: Correction) -> f64 {
        if mode != Correction::Delay { return raw; }
        // Welford variance of instantaneous FPS, normalized to be independent
        // of the detected frame rate. No smoothing of the raw stall veto.
        let variance = self.m2.max(0.0) / self.n as f64;
        let weight = 1.0 / (1.0 + variance.sqrt() / self.mean.max(1.0));
        let value = raw*weight + self.filtered.unwrap_or(raw)*(1.0-weight);
        self.filtered = Some(value);
        value
    }

    pub fn push(&mut self, dt:&[i64], at:i64, b:Budget, target:f64, held:bool) -> Result<Feedback,&'static str> {
        if dt.is_empty() || dt.len()>128 {return Err("stale");}
        // Guard rail is independent of the dwell filter. Never hide a queue
        // or a sustained stall at the beginning of a new frequency step.
        for &d in dt {
            if !(MS..=250*MS).contains(&d) {return Err("sequence");}
            if d>b.slow_beat*3 {return Err("burst");}
            self.span+=d;
            self.n+=1;
            let fps=1e9/d as f64;
            let delta=fps-self.mean;
            self.mean+=delta/self.n as f64;
            self.m2+=delta*(fps-self.mean);
            self.debt=(self.debt+d-b.slow_beat-b.slow_beat/12).max(0);
            if self.debt>b.slow_beat*2 {return Err("burst");}
        }
        if self.span<500*MS || self.n<8 {return Ok(Feedback::Wait);}
        let measured_span=self.span;
        let raw=self.span as f64/self.n as f64;
        let delay=self.delay(raw,b.correction);
        (self.span,self.n,self.mean,self.m2)=(0,0,0.0,0.0);
        if raw*(b.fps as f64) < 1e9/1.10 {return Err("cadence");}
        if raw*target>1e9/0.80 {return Err("frame_debt");}
        // Balanced tolerance is internal; MHz never enters the frame budget.
        let error=delay*(target-b.fps as f64/60.0)-1e9;
        if error>0.0 {return if held {Ok(Feedback::Relax)} else {Err("average")};}
        let window_start=at.saturating_sub((measured_span+MS-1)/MS);
        if self.settle_until>0 && window_start<self.settle_until {self.filtered=None;return Ok(Feedback::Wait);}
        self.settle_until=0;
        Ok(Feedback::Reduce)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::Fields;
    fn budget(text:&str) -> Budget {
        Budget::read(&Config::parse(Fields::parse(text)),100,10*MS).unwrap()
    }
    #[test]
    fn offset_is_khz_not_fps_and_old_units_are_ignored() {
        let p=Policy{id:0,members:1,tier:0,hw_min:500_000,hw_max:1_000_000,opps:String::new(),
            frequencies:vec![500_000,625_000,750_000,875_000,1_000_000],boost:vec![]};
        let b=budget("FAS_MARGIN_60_X10=30\nFAS_LOW_FPS=240\n");
        assert_eq!(b,budget(""));
        assert_eq!(b.reserve(&p),250_000);
        for offset in [-50,0,100] {
            let c=budget(&format!("FAS_MARGIN_MHZ={offset}\n"));
            assert_eq!(c.reserve(&p),250_000+offset*1000);
            assert_eq!(Thermal::default().target(c,0,true),100.0);
        }
        assert_eq!(Thermal::default().target(budget("FAS_TARGET_PM=10"),0,false),101.0);
        assert_eq!(Thermal::default().target(budget("FAS_TARGET_PM=-50"),0,false),95.0);
    }
    #[test]
    fn temperature_is_time_based_reversible_and_bounded() {
        let b=budget("FAS_CORRECT=2");
        let mut t=Thermal::default();
        assert_eq!(t.target(b,100,true),100.0);
        assert_eq!(t.target(b,1099,true),100.0);
        assert_eq!(t.target(b,1100,true),99.9);
        for n in 2..=40 {t.target(b,n*1000+100,true);}
        assert_eq!(t.target(b,40_101,true),97.0);
        assert_eq!(t.target(b,41_100,false),97.1);
        assert_eq!(t.target(budget("FAS_CORRECT=0"),42_100,true),100.0);
    }
    #[test]
    fn jitter_smooths_delay_but_never_masks_a_stall() {
        let mut w=Window::default();
        let b=budget("");
        assert_eq!(w.push(&[10*MS;50],500,b,100.0,true),Ok(Feedback::Reduce));
        let jitter=[5*MS,16*MS].repeat(25);
        assert_eq!(w.push(&jitter,1025,b,100.0,true),Ok(Feedback::Relax));
        assert!(w.filtered.is_some_and(|ns|ns>1e7 && ns<1.05e7));
        for m in 0..=2 {
            let b=budget(&format!("FAS_CORRECT={m}"));
            assert_eq!(Window::default().push(&[40*MS],600,b,100.0,true),Err("burst"));
        }
        let mut off=Window::default();
        assert_eq!(off.push(&[11*MS;50],600,budget("FAS_CORRECT=0"),100.0,true),Ok(Feedback::Relax));
        assert_eq!(off.filtered,None);
    }
    #[test]
    fn fractional_beats_do_not_accumulate_false_debt() {
        let b=Budget::read(&Config::parse(Fields::parse("")),90,8_333_333).unwrap();
        let dt=[8_333_333,8_333_333,16_666_666].repeat(16);
        assert_eq!(Window::default().push(&dt,540,b,90.0,true),Ok(Feedback::Reduce));
    }
    fn rated(fps:i64)->Budget {
        Budget::read(&Config::parse(Fields::parse("")),fps,10*MS).unwrap()
    }
    #[test]
    fn a_new_ceiling_never_inherits_the_previous_samples() {
        let b=rated(60);
        let mut w=Window::default();
        // A partial window measured at the old ceiling.
        assert_eq!(w.push(&[16*MS;20],1000,b,60.0,true),Ok(Feedback::Wait));
        assert_eq!((w.n,w.span),(20,320*MS));
        w.isolate(1000);
        assert_eq!((w.n,w.span,w.debt,w.settle_until,w.filtered),(0,0,0,2200,None));
        assert_eq!(w.push(&[16*MS;32],1512,b,60.0,true),Ok(Feedback::Wait));
        assert_eq!(w.push(&[16*MS;32],2330,b,60.0,true),Ok(Feedback::Wait));
        assert_eq!(w.push(&[16*MS;32],2842,b,60.0,true),Ok(Feedback::Reduce));
        assert_eq!(w.settle_until,0);
    }
    #[test]
    fn hard_stalls_are_never_hidden_by_the_settle_period() {
        let b=rated(60);
        let mut w=Window::default();
        w.isolate(1000);
        assert_eq!(w.push(&[40*MS;4],2150,b,60.0,true),Err("burst"));
        // More than three beats is a veto even inside the settle period.
        assert_eq!(w.push(&[70*MS],2150,b,60.0,true),Err("burst"));
        assert_eq!(w.push(&[250*MS+1],2150,b,60.0,true),Err("sequence"));
        assert_eq!(w.push(&[16*MS;129],2150,b,60.0,true),Err("stale"));
    }
}
