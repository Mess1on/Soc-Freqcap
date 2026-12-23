// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0
//! Read-only trial planner. Only the daemon can acquire or release a request.
//! `fas_avg`/`fas_low` are rounded and may describe a previous epoch. Consume
//! the observer's *new* validated intervals, never difference those summaries.
use crate::{config::{Config, Mode}, daemon::Input, read_small, Paths};
use sf_device::{Engine, Policy};
use std::{collections::BTreeMap, fs, os::unix::fs::MetadataExt, path::Path, time::Instant};

const MS: i64 = 1_000_000;
const INTERRUPTED: i64 = 6_000;
const EXTERNAL: i64 = 30_000;
const UNSAFE: i64 = 60_000;
type Request = (u32, i64, i64);

#[derive(Clone, Copy, PartialEq)]
struct Goal { avg: f64, low: i64, correct: bool }

// Same units as rust/frames. A malformed override is not a default.
fn goal(cfg: &Config, fps: i64, period: i64) -> Option<Goal> {
    let get = |key, default| if cfg.fields.contains(key) {
        cfg.fields.get(key)?.parse::<i64>().ok()
    } else { Some(default) };
    let margin = get("FAS_MARGIN_60_X10", 10)?;
    let trim = get("FAS_TARGET_PM", 0)?;
    let mut low = get("FAS_LOW_FPS", 0)?;
    let correct = get("FAS_CORRECT", 1)?;
    if !(24..=240).contains(&fps) || !(3*MS..=100*MS).contains(&period)
        || period*fps > 1020*MS || !(0..=30).contains(&margin) || !(-50..=10).contains(&trim)
        || !matches!(low, 0 | 5..=240) || !matches!(correct, 0 | 1) { return None; }
    let scale = (3000 + 3*trim - 5*margin).clamp(2850, 3000);
    let avg = (fps*scale) as f64 / 3000.0;
    if low == 0 {
        low = (4*fps+4)/5;
        let frame = 1000*MS/fps;
        let beats = (frame + period/50)/period;
        if beats >= 1 && frame - beats*period > period/20 {
            low = low.min(990*MS/((beats+1)*period));
        }
    }
    (low > 0 && low as f64 <= avg).then_some(Goal { avg, low, correct: correct == 1 })
}

#[derive(Default)]
struct Windows {
    short: Vec<i64>, long: Vec<i64>,
    span: i64, n: usize, late: usize, missed: bool,
    skip_until: i64,
}

impl Windows {
    // Return true only at a passing, complete epoch boundary. Short guards
    // continue through settling, but the transition batch never enters long.
    fn push(&mut self, dt: &[i64], at: i64, fps: i64, g: Goal, held: bool) -> Result<bool, i64> {
        if held {
            for &d in dt {
                self.span += d;
                self.n += 1;
                self.late += usize::from(d as f64*g.avg > 1.12e9);
                if self.span >= 500*MS && self.n >= 12 {
                    let bad = self.late*2 >= self.n && self.n as f64*1e9 < self.span as f64*g.avg*0.8;
                    if bad && self.missed { return Err(UNSAFE); }
                    self.missed = bad;
                    (self.span, self.n, self.late) = (0, 0, 0);
                }
            }
        }
        self.short.extend_from_slice(dt);
        let n = self.short.len();
        let span = self.short.iter().sum::<i64>();
        if span > 1400*MS || n > 320 { return Err(UNSAFE); }
        if span >= 300*MS && n >= 8 {
            // Do not adopt a faster cadence or learn a lower one under cap.
            if n as f64*1e9 > span as f64*fps as f64*1.10 { return Err(UNSAFE); }
            if held && g.correct {
                self.short.sort_unstable();
                let mid = self.short[n/2] as f64;
                let spike = self.short[n-1] as f64 > mid*1.38 && (self.short[n-2] as f64) < mid*1.14;
                if !spike && (span as f64*g.avg > n as f64*1.04e9
                    || self.short[(9*n-1)/10]*g.low > 1010*MS) { return Err(UNSAFE); }
            }
            self.short.clear();
        }
        if self.skip_until != 0 {
            if at >= self.skip_until { self.skip_until = 0; }
            return Ok(false);
        }
        self.long.extend_from_slice(dt);
        let n = self.long.len();
        let span = self.long.iter().sum::<i64>();
        if n > 2048 || span > 30_000*MS { return Err(UNSAFE); }
        if span < 6000*MS || n < 300 { return Ok(false); }
        self.long.sort_unstable();
        let k = n.div_ceil(100);
        let tail = self.long[n-k..].iter().sum::<i64>();
        self.long.clear();
        if n as f64*1e9 < span as f64*g.avg || tail*g.low > k as i64*1000*MS {
            return Err(UNSAFE);
        }
        Ok(true)
    }
}

fn text(path: &Path, limit: usize) -> Option<String> {
    String::from_utf8(read_small(path, limit).ok()?).ok()
}
fn number(path: &Path) -> Option<i64> { text(path, 63)?.trim_end().parse().ok() }

fn safe(p: &Paths, cfg: &Config, input: &Input) -> Option<()> {
    let s = &input.sample;
    // Game samples have no daily PSI and battery_temp_deci_c is only set
    // while charging. `handback` specifically means unplugged discharge.
    let temp = number(&p.root.join("sys/class/power_supply/battery/temp"))?;
    let psi = text(&p.root.join("proc/pressure/cpu"), 1024)?;
    let mut some = psi.lines().filter_map(|l| l.strip_prefix("some "));
    let mut avg = some.next()?.split_ascii_whitespace().filter_map(|v| v.strip_prefix("avg10="));
    let pressure = avg.next()?.parse::<f64>().ok()?;
    let high = cfg.fields.number("TH_HIGH", 35, 110, 75);
    let protect = cfg.fields.number("TH_PROTECT", 0, 110, 0);
    let ceiling = if protect > 0 { high.min(protect) } else { high };
    (s.stat_power == "handback" && !s.charging && (16..=100).contains(&s.capacity)
        && (100..410).contains(&temp) && s.thermal_steps == 0 && s.battery_cut == 0
        && input.frame.thermal_steps == 0 && (1..ceiling*1000).contains(&s.temperature_milli)
        && some.next().is_none() && avg.next().is_none() && (0.0..14.5).contains(&pressure))
        .then_some(())
}

fn mask(s: &str) -> Option<u64> {
    let mut bits = 0;
    for part in s.split_ascii_whitespace().flat_map(|w| w.split(',')) {
        let (a,b) = part.split_once('-').unwrap_or((part,part));
        let (a,b) = (a.parse::<u32>().ok()?, b.parse::<u32>().ok()?);
        if a > b || b >= 64 { return None; }
        for i in a..=b {
            if bits & (1u64<<i) != 0 { return None; }
            bits |= 1u64<<i;
        }
    }
    (bits != 0).then_some(bits)
}

// Policy.members includes a synthetic bit for policyN. Never use it to
// attribute cpuN. Read the actual membership, including offline siblings.
fn domains(p: &Paths, policies: &[Policy]) -> Option<Vec<u64>> {
    let online = mask(&text(&p.cpus().join("online"), 1024)?)?;
    let mut seen = 0;
    let mut map = Vec::new();
    for pol in policies {
        let dir = p.cpus().join(format!("cpufreq/policy{}", pol.id));
        let list = text(&dir.join("related_cpus"), 1024).or_else(|| text(&dir.join("affected_cpus"), 1024))?;
        let bits = mask(&list)?;
        if bits & seen != 0 || bits & online == 0 { return None; }
        seen |= bits;
        map.push(bits);
    }
    (seen & online == online).then_some(map)
}

fn birth(dir: &Path, tid: u32) -> Option<u64> {
    let stat = text(&dir.join("stat"), 4096)?;
    let rest = stat.strip_prefix(&format!("{tid} ("))?.rsplit_once(") ")?.1;
    rest.split_ascii_whitespace().nth(19)?.parse().ok().filter(|&n| n > 0)
}

type Ticks = [u64; 16];
fn task(proc: &Path, pid: u32, tid: u32, map: &[u64], layout: &mut Vec<u32>) -> Option<(u64,Ticks)> {
    let dir = proc.join(format!("task/{tid}"));
    let start = birth(&dir, tid)?;
    let path = dir.join("time_in_state");
    let path = if tid == pid && !path.try_exists().ok()? { proc.join("time_in_state") } else { path };
    let raw = text(&path, 32768)?;
    if !raw.ends_with('\n') || birth(&dir, tid)? != start { return None; }
    let mut ticks = [0u64; 16];
    let mut keys = Vec::new();
    let mut seen = 0u32;
    let mut domain = None;
    let mut rows = 0;
    for line in raw.lines().map(str::trim) {
        if let Some(cpu) = line.strip_prefix("cpu") {
            if domain.is_some() && rows == 0 { return None; }
            let cpu = cpu.parse::<u32>().ok()?;
            let bit = 1u64.checked_shl(cpu)?;
            let i = map.iter().position(|m| m & bit != 0)?;
            if seen & (1<<i) != 0 { return None; }
            seen |= 1<<i;
            keys.push(cpu);
            domain = Some(i);
            rows = 0;
        } else {
            let i = domain?;
            let mut fields = line.split_ascii_whitespace();
            let hz = fields.next()?.parse::<u32>().ok()?;
            let n = fields.next()?.parse::<u64>().ok()?;
            rows += 1;
            if rows > 256 || !(1000..=10_000_000).contains(&hz) || fields.next().is_some() { return None; }
            keys.push(hz);
            ticks[i] = ticks[i].checked_add(n)?;
        }
    }
    if rows == 0 || seen.count_ones() as usize != map.len() { return None; }
    if layout.is_empty() { *layout = keys; } else if *layout != keys { return None; }
    Some((start,ticks))
}

#[derive(Default)]
struct Residency {
    at: i64,
    tasks: BTreeMap<u32,(u64,Ticks)>,
    layout: Vec<u32>,
    shares: Vec<f64>,
    candidate: Option<usize>,
    leader: Option<usize>,
}
impl Residency {
    fn vote(&mut self, delta: &[u64]) -> Option<()> {
        let total = delta.iter().sum::<u64>();
        if total < 3 { return None; }
        let seed = self.shares.is_empty();
        self.shares.resize(delta.len(), 0.0);
        for (s,&v) in self.shares.iter_mut().zip(delta) {
            let new = v as f64/total as f64;
            *s = if seed { new } else { 0.6 * *s + 0.4 * new };
        }
        let shares = &self.shares;
        if self.leader.is_some_and(|i| shares[i] < 0.18) { return None; }
        let best = (0..shares.len()).max_by(|&a,&b| shares[a].total_cmp(&shares[b]))?;
        let runner = (0..shares.len()).filter(|&i| i != best).map(|i| shares[i]).fold(0.0,f64::max);
        let threshold = self.leader.map_or(runner+0.08, |i| shares[i]+0.12);
        if shares[best] < 0.35 || shares[best] < threshold { self.candidate = None; }
        else if self.candidate.replace(best) == Some(best) {
            self.leader = Some(best);
            self.candidate = None;
        }
        Some(())
    }

    fn sample(&mut self, p: &Paths, owner: (u32,u64), map: &[u64], at: i64) -> Option<()> {
        let elapsed = at - self.at;
        if self.at != 0 && elapsed < 500 { return Some(()); }
        if self.at != 0 && elapsed > 1600 { return None; }
        let started = Instant::now();
        let (pid, start) = owner;
        let proc = p.root.join(format!("proc/{pid}"));
        let main = task(&proc, pid, pid, map, &mut self.layout)?;
        if main.0 != start { return None; }
        let mut fresh = BTreeMap::from([(pid,main)]);
        let mut seen = 1;
        for entry in fs::read_dir(proc.join("task")).ok()? {
            let tid = entry.ok()?.file_name().to_str()?.parse::<u32>().ok()?;
            if tid == pid { continue; }
            seen += 1;
            if seen > 512 || started.elapsed().as_millis() > 24 { return None; }
            if let Some(v) = task(&proc, pid, tid, map, &mut self.layout) { fresh.insert(tid,v); }
        }
        if (seen - fresh.len())*10 > seen || birth(&proc, pid)? != start { return None; }
        if self.at != 0 {
            // SAFETY: sysconf reads a scalar kernel clock constant.
            let hz = unsafe { libc::sysconf(libc::_SC_CLK_TCK) };
            if !(10..=10000).contains(&hz) { return None; }
            let mut delta = [0u64;16];
            for (tid,(born,ticks)) in &fresh {
                let Some((prev,old)) = self.tasks.get(tid) else { continue };
                if born != prev { continue; }
                let mut left = elapsed as u64*hz as u64/1000+5;
                for i in 0..map.len() {
                    let diff = ticks[i].checked_sub(old[i])?;
                    left = left.checked_sub(diff)?;
                    delta[i] += diff;
                }
            }
            self.vote(&delta[..map.len()])?;
        }
        self.at = at;
        self.tasks = fresh;
        (started.elapsed().as_millis() <= 24).then_some(())
    }
}

#[derive(PartialEq, Eq)]
struct Axis {
    request: Request,
    floor: i64,
    node: (u64,u64),
}

fn neighbor(pol: &Policy, floor: i64) -> Option<i64> {
    let base = pol.hw_max;
    if pol.hw_min <= 0 || floor < pol.hw_min || pol.frequencies.last() != Some(&base)
        || pol.boost.contains(&base) || pol.frequencies.len() > 256 { return None; }
    let next = pol.frequencies.iter().rev().copied().find(|v| *v < base && !pol.boost.contains(v))?;
    (next > floor && next*100 >= base*85 && base-next <= 400_000).then_some(next)
}

fn axis(p: &Paths, engine: &Engine, pol: &Policy, held: bool) -> Result<(Axis, i64), i64> {
    let dir = p.cpus().join(format!("cpufreq/policy{}", pol.id));
    let meta = dir.join("scaling_max_freq").symlink_metadata().map_err(|_| EXTERNAL)?;
    if !meta.is_file() || meta.mode() & 0o222 == 0 || meta.ino() == 0
        || number(&dir.join("cpuinfo_max_freq")) != Some(pol.hw_max) { return Err(EXTERNAL); }
    // Engine treats absent and invalid boost lists alike. Only absence is OK.
    let boost = dir.join("scaling_boost_frequencies");
    if boost.try_exists().map_err(|_| UNSAFE)? {
        let raw = text(&boost,4094).ok_or(UNSAFE)?;
        if !raw.trim().is_empty() && pol.boost.is_empty() { return Err(UNSAFE); }
    }
    let cpu = engine.cpu(pol.id).map_err(|_| EXTERNAL)?;
    let floor = cpu.min_khz.ok_or(EXTERNAL)?;
    let next = neighbor(pol, floor).ok_or(UNSAFE)?;
    let expected = if held { next } else { pol.hw_max };
    let demand = number(&dir.join("scaling_cur_freq")).ok_or(EXTERNAL)?;
    if cpu.max_khz != Some(expected) || !(1..=expected).contains(&demand)
        || cpu.cur_khz.is_none_or(|v| v > expected) { return Err(EXTERNAL); }
    Ok((Axis { request: (pol.id,pol.hw_max,next), floor, node: (meta.dev(),meta.ino()) },
        demand.max(cpu.cur_khz.ok_or(EXTERNAL)?)))
}

struct Sample<'a> {
    at: i64, fps: i64, period: i64, owner: (u32,u64), batch: &'a [i64],
}
impl<'a> Sample<'a> {
    fn parse(report: &str, observer: &'a sf_fas::Observer) -> Option<Self> {
        let get = |key:&str| report.lines().find_map(|s|s.strip_prefix(key));
        if get("fas_state=")? != "observe" || get("fas_reason=")? != "observe"
            || get("fas_mode=")? != "1" { return None; }
        let (pid, start, period, batch) = observer.evidence()?;
        Some(Self { at: get("fas_at=")?.parse().ok()?, fps: get("fas_fps=")?.parse().ok()?,
            period, owner: (pid.try_into().ok()?,start), batch })
    }
}

type Baseline = ((u32,u64), i64, i64, Goal, u64);

#[derive(Default)]
pub(crate) struct Controller {
    game: String,
    retry: i64,
    at: i64,
    since: i64,
    identity: Option<Baseline>,
    topology: Vec<(u32,u64)>,
    residency: Residency,
    axis: Option<Axis>,
    windows: Windows,
    held: bool,
}
impl Controller {
    pub(crate) fn ready(&self, game:&str, now:i64)->bool {
        now>0 && (self.game!=game || now>=self.retry)
    }
    pub(crate) fn decide(&mut self, p: &Paths, cfg: &Config, input: &Input,
                         report: &str, engine: &Engine, observer: &sf_fas::Observer) -> Option<(u32,i64,i64)> {
        let game = input.package.as_deref()?;
        if self.game != game { *self = Self { game: game.to_owned(), ..Self::default() }; }
        if input.now <= 0 { *self = Self::default(); return None; }
        if input.now < self.retry { return None; }
        match self.tick(p,cfg,input,report,engine,observer) {
            Ok(request) => request,
            Err(delay) => {
                *self = Self { game: std::mem::take(&mut self.game),
                    retry: input.now.saturating_add(delay), ..Self::default() };
                None
            }
        }
    }

    fn tick(&mut self, p: &Paths, cfg: &Config, input: &Input,
            report: &str, engine: &Engine, observer: &sf_fas::Observer) -> Result<Option<Request>,i64> {
        let game = self.game.as_str();
        if !input.confirmed || input.package.as_deref() != Some(game) || input.screen != Some(true)
            || input.boot || input.camera || input.frame.camera || !cfg.is_game(game)
            || cfg.mode(game) == Mode::Full || cfg.fields.get("STRATEGY") != Some("cap")
            || cfg.fields.get("FAS_ENABLED") != Some("1") || cfg.fields.get("FAS_OBSERVE") != Some("0") {
            return Err(INTERRUPTED);
        }
        if self.identity.is_none() && report.lines().any(|v|v=="fas_fps=0") {
            if self.since==0 {self.since=input.now;}
            if input.now<self.since || input.now-self.since>12_000 {return Err(UNSAFE);}
            return Ok(None);
        }
        let s = Sample::parse(report,observer).ok_or(INTERRUPTED)?;
        // fas_at is BOOTTIME on Android, not the daemon's CLOCK_MONOTONIC.
        let now = if p.root.as_os_str() == "/" { crate::service::elapsed_ms() } else { input.now };
        if s.at <= 0 || !(0..=1000).contains(&now.saturating_sub(s.at))
            || (self.at != 0 && !(0..=1000).contains(&(s.at-self.at))) { return Err(INTERRUPTED); }
        let g = goal(cfg,s.fps,s.period).ok_or(UNSAFE)?;
        let key = (s.owner, s.period, s.fps, g, cfg.stamp);
        if self.identity.is_some_and(|id| id != key) { return Err(UNSAFE); }
        let pending = engine.pending();
        if self.held {
            let id = self.axis.as_ref().ok_or(EXTERNAL)?.request.0;
            if pending != (sf_device::Pending { records: 1, ..Default::default() })
                || !engine.owns_cpu_request(id) { return Err(EXTERNAL); }
        } else if !pending.is_empty() { return Err(EXTERNAL); }
        safe(p,cfg,input).ok_or(INTERRUPTED)?;
        let policies = engine.topology().map_err(|_| UNSAFE)?;
        let map = domains(p,&policies).ok_or(UNSAFE)?;
        let topology: Vec<_> = policies.iter().map(|p| p.id).zip(map.iter().copied()).collect();
        if self.identity.is_none() {
            self.topology = topology;
            self.identity = Some(key);
            self.since = s.at;
        } else if topology != self.topology { return Err(UNSAFE); }
        self.residency.sample(p,s.owner,&map,s.at).ok_or(UNSAFE)?;
        let fresh = s.at != self.at;
        self.at = s.at;
        let Some(i) = self.residency.leader else {
            if s.at-self.since > 8000 { return Err(UNSAFE); }
            return Ok(None);
        };
        let (axis,demand) = axis(p,engine,&policies[i],self.held)?;
        let request = axis.request;
        if input.sample.vendor.is_some_and(|votes| votes.iter().enumerate().any(|(cpu,&cap)|
            map[i] & (1u64<<cpu) != 0 && cap > 0 && cap < request.1)) { return Err(EXTERNAL); }
        if let Some(prev) = &self.axis {
            if *prev != axis { return Err(EXTERNAL); }
        } else {
            self.axis = Some(axis);
            self.since = s.at;
            return Ok(None); // discard selection batch, start independent baseline
        }
        if fresh {
            let dt = s.batch;
            let pass = self.windows.push(dt,s.at,s.fps,g,self.held)?;
            if !self.held && pass && s.at-self.since >= 2000 {
                if demand > request.2 { return Err(UNSAFE); }
                self.held = true;
                self.windows = Windows { skip_until: s.at.saturating_add(1200), ..Windows::default() };
            }
        }
        Ok(self.held.then_some(request))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::Fields;

    #[test]
    fn cooldown_yields_affinity_until_the_next_baseline() {
        let c=Controller {game:"dev.game".into(),retry:6500,..Default::default()};
        assert!(!c.ready("dev.game",6499));
        assert!(c.ready("dev.game",6500));
        assert!(c.ready("dev.other",500));
    }

    #[test]
    fn tuning_and_fractional_cadence() {
        let cfg = Config::parse(Fields::parse("FAS_TARGET_PM=5\nFAS_MARGIN_60_X10=10\n"));
        assert_eq!(goal(&cfg,120,8_333_333).unwrap().avg,118.6);
        assert_eq!(goal(&cfg,90,8_333_333).unwrap().low,59);
        let cfg = Config::parse(Fields::parse("FAS_LOW_FPS=60\n"));
        assert!(goal(&cfg,60,16_666_667).is_none());
    }

    #[test]
    fn baseline_settling_and_drop() {
        let mut w = Windows::default();
        let g = Goal { avg: 99.0, low: 80, correct: true };
        for i in 1..=15 {
            assert_eq!(w.push(&[10*MS;40],400*i,100,g,false),Ok(i == 15));
        }
        w.skip_until = 7200;
        assert_eq!(w.push(&[10*MS;40],7200,100,g,true),Ok(false));
        assert!(w.long.is_empty());
        assert_eq!(w.push(&[11*MS;40],7600,100,g,true),Err(UNSAFE));
        let mut w = Windows::default();
        let g = Goal { correct:false, ..g };
        assert_eq!(w.push(&[20*MS;25],500,100,g,true),Ok(false));
        assert_eq!(w.push(&[20*MS;25],1000,100,g,true),Err(UNSAFE));
    }

    #[test]
    fn votes_and_ordinary_neighbor_only() {
        let mut r = Residency::default();
        r.vote(&[10,40]).unwrap();
        assert_eq!(r.leader,None);
        r.vote(&[10,40]).unwrap();
        assert_eq!(r.leader,Some(1));
        let mut pol = Policy { id:4, members:48, tier:0, hw_min:500_000, hw_max:2_000_000,
            opps:String::new(), frequencies:vec![500_000,1_800_000,1_900_000,2_000_000],
            boost:vec![1_900_000] };
        assert_eq!(neighbor(&pol,500_000),Some(1_800_000));
        assert_eq!(neighbor(&pol,1_800_000),None);
        pol.boost.push(pol.hw_max);
        assert_eq!(neighbor(&pol,500_000),None);
    }
}
