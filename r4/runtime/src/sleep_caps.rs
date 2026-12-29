// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0
//! Device-local deep-idle limits. Policy IDs, not a shared percentage across clusters.
use crate::{config::Fields, read_small, Paths};
use sf_device::{Engine, GpuSnapshot, Policy};
use std::{fmt::Write, io};

const GPU: usize = 16;
const TIERS: [&str; 5] = ["big", "mid2", "mid", "little", "gpu"];
const GENERIC: &str = include_str!("../../../adapt/_generic.conf");

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Limits {
    pub enabled: bool,
    manual: [u8; 17],
}

fn index(id: &str) -> Option<usize> {
    if id == "gpu" { return Some(GPU); }
    let n = id.parse::<usize>().ok()?;
    (n < GPU && n.to_string() == id).then_some(n)
}

fn profile(raw: &str) -> Option<[u8; 17]> {
    let mut values = [0; 17];
    if raw == "auto" { return Some(values); }
    for pair in raw.split(',') {
        let (id, pct) = pair.split_once(':')?;
        let i = index(id)?;
        let n = pct.parse::<u8>().ok()?;
        if values[i] != 0 || !(1..=100).contains(&n) || n.to_string() != pct { return None; }
        values[i] = n;
    }
    Some(values)
}

fn entries<'a>(raw: &'a str, key: &'a str) -> impl Iterator<Item=&'a str> {
    raw.lines().filter_map(move |line| {
        let (k,v) = line.split('#').next()?.split_once('=')?;
        (k.trim() == key).then(|| v.trim())
    })
}

impl Limits {
    fn parse(raw: &str, legacy: bool) -> Self {
        let mut enable = entries(raw, "enable");
        let mut caps = entries(raw, "sleep_caps");
        let value = caps.next();
        let Some(manual) = profile(value.unwrap_or("auto")) else { return Self::default() };
        if caps.next().is_some() { return Self::default(); }
        // A P4 user who enabled Doze alone must not acquire frequency writes on upgrade.
        let enabled = enable.next() == Some("1") && enable.next().is_none() && (value.is_some() || legacy);
        Self { enabled, manual }
    }
    pub(crate) fn read(p: &Paths, fields: &Fields) -> Self {
        let Ok(bytes) = read_small(&p.data.join("dsleep.conf"), 65536) else {return Self::default()};
        let Ok(raw) = std::str::from_utf8(&bytes) else {return Self::default()};
        Self::parse(raw, fields.on("DEEP_SLEEP_FREQ", false))
    }
}

/// Editing Doze alone cannot authorize frequency writes, even after a toggle.
pub(crate) fn edit(raw: &str, key: &str, value: &str) -> Option<String> {
    let mut out = String::new();
    for line in raw.split_terminator('\n') {
        if line.split_once('=').is_some_and(|(k,_)| matches!((key,k.trim()),("caps","sleep_caps")|("enable","enable"))) { continue; }
        writeln!(out,"{line}").ok()?;
    }
    match (key,value) {
        ("enable", "0" | "1") => {
            writeln!(out,"enable={value}").ok()?;
        }
        ("caps", _) => {
            profile(value)?;
            let mut enabled=entries(raw,"enable");
            if enabled.next()!=Some("1") || enabled.next().is_some() { return None; }
            writeln!(out,"sleep_caps={value}").ok()?;
        }
        _ => return None,
    }
    (out.len()<=65536).then_some(out)
}

pub(crate) struct Saver([Option<u8>; 5]);
impl Saver {
    fn parse(raw: &str) -> Self {
        Self(TIERS.map(|tier| {
            let key = format!("preset_sav_{tier}");
            let mut rows = entries(raw, &key);
            let v = rows.next().or_else(|| entries(GENERIC,&key).next())?;
            let n = v.parse::<u8>().ok()?;
            (rows.next().is_none() && (1..=100).contains(&n) && v==n.to_string()).then_some(n)
        }))
    }
    pub(crate) fn read(p: &Paths) -> Self {
        match read_small(&p.data.join("adapt.conf"),65536) {
            Ok(bytes) => std::str::from_utf8(&bytes).map(Self::parse).unwrap_or(Self([None;5])),
            Err(e) if e.kind()==io::ErrorKind::NotFound => Self::parse(GENERIC),
            Err(_) => Self([None;5]),
        }
    }
    pub(crate) fn cpu(&self, p: &Policy) -> Axis {
        Axis::new(p.hw_max,p.hw_min,&p.frequencies,&p.boost,self.0[p.tier])
    }
    pub(crate) fn gpu(&self, g: &GpuSnapshot) -> Axis {
        Axis::new(g.hw_max,g.hw_min,&g.frequencies,&[],self.0[4])
    }
}

pub(crate) struct Axis { max:i64, points:Vec<i64>, saver:Option<i64>, auto:Option<i64> }
impl Axis {
    fn new(max:i64, min:i64, table:&[i64], boost:&[i64], sav:Option<u8>) -> Self {
        let mut points: Vec<_> = table.iter().copied().filter(|v| min>0 && *v>min && *v<=max && !boost.contains(v)).collect();
        points.sort_unstable(); points.dedup();
        let saver = sav.and_then(|pct| points.iter().rev().copied().find(|&v| v<=max*i64::from(pct)/100));
        let auto = saver.and_then(|s| points.iter().rev().copied().find(|&v| v<s));
        Self {max,points,saver,auto}
    }
    pub(crate) fn goal(&self, limits:Limits, id:usize) -> Option<i64> {
        match limits.manual[id] {
            0 => self.auto,
            pct => self.points.iter().rev().copied().find(|&v| v<=self.max*i64::from(pct)/100),
        }
    }
    fn describe(&self, out:&mut String, id:&str, tier:&str, limits:Limits) {
        if self.points.is_empty() {return;}
        let points=self.points.iter().map(i64::to_string).collect::<Vec<_>>().join(" ");
        let _=writeln!(out,"sleep_axis_{id}={tier},{},{},{},{}",self.max,self.saver.unwrap_or(0),self.auto.unwrap_or(0),limits.manual[index(id).unwrap()]);
        let _=writeln!(out,"sleep_points_{id}={points}");
    }
}

/// The editor and the live writer share the projection, including non-percent-addressable OPPs.
pub(crate) fn report(p:&Paths) -> io::Result<String> {
    let engine=Engine::new(&p.root)?;
    let cfg=crate::config::Config::cli_snapshot(p)?;
    let limits=Limits::read(p,&cfg.fields);
    let saver=Saver::read(p);
    let mut out=format!("sleep_api=1\nsleep_linked={}\n",u8::from(limits.enabled));
    let saved=limits.manual.iter().enumerate().filter(|(_,v)| **v>0).map(|(i,v)| {
        if i==GPU {format!("gpu:{v}")} else {format!("{i}:{v}")}
    }).collect::<Vec<_>>().join(",");
    let _=writeln!(out,"sleep_saved={}",if saved.is_empty(){"auto"}else{&saved});
    for cpu in engine.topology()? {
        if engine.cpu_min(cpu.id).is_some() {
            saver.cpu(&cpu).describe(&mut out,&cpu.id.to_string(),TIERS[cpu.tier],limits);
        }
    }
    if let Ok(Some(gpu))=engine.gpu() {
        if gpu.min_hz.is_some() {saver.gpu(&gpu).describe(&mut out,"gpu","gpu",limits);}
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn single_switch_preserves_lists_and_requires_explicit_upgrade() {
        let old="enable=1\nwhite=dev.message\npush=dev.phone\n";
        assert!(!Limits::parse(old,false).enabled);
        assert!(Limits::parse(old,true).enabled);
        let doze=edit(old,"enable","1").unwrap();
        assert!(!Limits::parse(&doze,false).enabled && !doze.contains("sleep_caps="));
        for invalid in ["sleep_caps=bad\n", "sleep_caps=auto\nsleep_caps=auto\n"] {
            let changed=edit(&format!("{old}{invalid}"),"enable","1").unwrap();
            assert!(changed.contains(invalid) && !Limits::parse(&changed,true).enabled);
        }
        let linked=edit(&doze,"caps","auto").unwrap();
        assert!(Limits::parse(&linked,false).enabled);
        let custom=edit(&linked,"caps","0:30,4:40,6:50,7:55,gpu:32").unwrap();
        let disabled=edit(&custom,"enable","0").unwrap();
        assert!(!Limits::parse(&disabled,true).enabled);
        assert!(edit(&disabled,"caps","auto").is_none());
        let again=edit(&disabled,"enable","1").unwrap();
        assert_eq!(Limits::parse(&custom,false),Limits::parse(&again,false));
        assert!(again.contains("white=dev.message\npush=dev.phone\n"));
        assert_eq!(edit(&again,"caps","auto").unwrap(),linked);
        for bad in ["", "0:0", "0:101", "gpu:01", "0:20,0:30", "16:20", "01:40", "2:30\nenable=1"] {
            assert!(edit(old,"caps",bad).is_none());
            assert!(!Limits::parse(&format!("{old}sleep_caps={bad}\n"),true).enabled);
        }
        assert!(!Limits::parse(&format!("{linked}sleep_caps=auto\n"),true).enabled);
    }

    #[test]
    fn auto_is_strictly_below_saver_or_skips() {
        let table=[1000, 601, 600, 592, 591, 200, 600];
        let axis=Axis::new(1000,200,&table,&[600],Some(61));
        assert_eq!((axis.saver,axis.auto),(Some(601),Some(592)));
        let limits=Limits::parse("enable=1\nsleep_caps=0:60,6:59,gpu:100",false);
        assert_eq!(axis.goal(limits,0),Some(592));
        assert_eq!(axis.goal(limits,6),None);
        assert_eq!(axis.goal(limits,GPU),Some(1000));
        for points in [&[][..],&[200,600],&[700,800]] {
            assert!(Axis::new(1000,200,points,&[],Some(60)).auto.is_none());
        }
        assert_eq!(Saver::parse("preset_sav_big=45\npreset_sav_big=42").0[0],None);
        assert!(Saver::parse(GENERIC).0.iter().all(Option::is_some));
    }
}
