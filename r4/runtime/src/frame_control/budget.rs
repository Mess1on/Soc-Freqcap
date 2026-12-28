// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0
//! Frame-time guard. Only new presentation intervals enter the two windows.
use super::{Config, MS};

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Budget {
    fps: i64,
    pub avg: f64,
    low: i64,
    slow_beat: i64,
    correct: bool,
}

impl Budget {
    pub fn read(cfg: &Config, fps: i64, period: i64) -> Option<Self> {
        let get = |key, default| if cfg.fields.contains(key) {
            let raw = cfg.fields.get(key)?;
            let n = raw.parse::<i64>().ok()?;
            (n.to_string() == raw).then_some(n)
        } else { Some(default) };
        let margin = get("FAS_MARGIN_60_X10", 10)?;
        let trim = get("FAS_TARGET_PM", 0)?;
        let mut low = get("FAS_LOW_FPS", 0)?;
        let correct = get("FAS_CORRECT", 1)?;
        if !(24..=240).contains(&fps) || !(3*MS..=100*MS).contains(&period)
            || period*fps > 1020*MS || !(0..=30).contains(&margin) || !(-50..=10).contains(&trim)
            || !matches!(low, 0 | 5..=240) || !matches!(correct, 0 | 1) { return None; }
        let avg = (fps * (3000 + 3*trim - 5*margin).clamp(2850, 3000)) as f64 / 3000.0;
        let ideal = 1000*MS / fps;
        let beats = ((ideal + period - 1 - period/50)/period).max(1);
        let slow_beat = (beats*period).max(ideal);
        if low == 0 {
            low = (4*fps+4)/5;
            if slow_beat > ideal + period/20 {low = low.min(990*MS/slow_beat);}
        }
        (low > 0 && low as f64 <= avg).then_some(Self {fps,avg,low,slow_beat,correct:correct==1})
    }
}

#[derive(Default)]
pub(super) struct Window {
    // Only the slowest ceil(2048 / 100) intervals can contribute to 1% Low.
    tail: [i64;21],
    frames: usize,
    span: i64,
    short: i64,
    n: i64,
    late: i64,
    debt: i64,
    pub settle_until: i64,
}

impl Window {
    pub fn push(&mut self, dt:&[i64], at:i64, b:Budget, held:bool) -> Result<bool,&'static str> {
        if dt.is_empty() || dt.len()>128 {return Err("stale");}
        let settling = self.settle_until!=0;
        if settling && at>=self.settle_until { self.settle_until=0; }
        for &d in dt {
            if !(MS..=250*MS).contains(&d) {return Err("sequence");}
            self.short+=d;
            self.n+=1;
            self.late+=i64::from(d*b.low>1010*MS);
            // Fractional cadence incurs no debt on its normal longer beat.
            self.debt = (self.debt + d - b.slow_beat - b.slow_beat/12).max(0);
            if held && (d > b.slow_beat*3 || self.debt > b.slow_beat*2) {return Err("burst");}
            if self.short>=300*MS && self.n>=8 {
                let throughput=self.n as f64*1e9/self.short as f64;
                if throughput > b.fps as f64*1.10 {return Err("cadence");}
                if held && (throughput < b.avg*0.80 || (b.correct &&
                    (throughput < b.avg/1.04 || self.late*10 > self.n))) {return Err("frame_debt");}
                (self.short,self.n,self.late)=(0,0,0);
            }
            if settling {continue;}
            self.span+=d;
            self.frames+=1;
            if self.frames>2048 || self.span>30_000*MS {return Err("sequence");}
            if d>self.tail[20] {
                let pos=self.tail.partition_point(|&x| x>=d);
                self.tail.copy_within(pos..20,pos+1);
                self.tail[pos]=d;
            }
        }
        if self.frames<300 || self.span<6000*MS {return Ok(false);}
        let k=self.frames.div_ceil(100);
        let tail=self.tail[..k].iter().sum::<i64>();
        if (self.frames as f64)*1e9 < self.span as f64*b.avg {return Err("average");}
        if tail*b.low > k as i64*1000*MS {return Err("low");}
        self.frames=0;
        self.span=0;
        self.tail.fill(0);
        Ok(true)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::Fields;
    fn budget(hz:i64, period:i64, text:&str) -> Budget {
        Budget::read(&Config::parse(Fields::parse(text)),hz,period).unwrap()
    }
    #[test]
    fn fractional_and_trim() {
        let b=budget(90,8_333_333,"");
        assert_eq!(b.low,59);
        assert_eq!(budget(120,8_333_333,"FAS_TARGET_PM=5\n").avg,118.6);
        assert!(Budget::read(&Config::parse(Fields::parse("FAS_LOW_FPS=60\n")),60,16_666_667).is_none());
        let mut w=Window::default();
        let beats=[8_333_333,8_333_333,16_666_666].repeat(12);
        for k in 1..=16 {assert_eq!(w.push(&beats,k*400,b,true),Ok(k==16));}
    }
    #[test]
    fn stale_spikes_and_disabled_correction() {
        let b=budget(100,10*MS,"");
        let mut w=Window::default();
        assert_eq!(w.push(&[],500,b,false),Err("stale"));
        for k in 1..=15 {assert_eq!(w.push(&[10*MS;40],k*400,b,false),Ok(k==15));}
        w.settle_until=7200;
        assert_eq!(w.push(&[10*MS;40],7200,b,true),Ok(false));
        assert_eq!(w.frames,0);
        assert!(w.push(&[11*MS;40],7600,b,true).is_err());
        let b=budget(100,10*MS,"FAS_CORRECT=0\n");
        assert!(Window::default().push(&[20*MS;25],500,b,true).is_err());
        let mut w=Window::default();
        let mut dt=[10*MS;40]; dt[0]=28*MS;
        w.push(&dt,400,b,false).unwrap();
        for k in 2..15 {assert_eq!(w.push(&[10*MS;40],k*400,b,false),Ok(false));}
        assert_eq!(w.push(&[10*MS;40],6000,b,false),Err("low"));
    }
}
