// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0
//! gpufreqv2 read-only telemetry. Some kernels publish PPM status separately
//! from the individual requests in limit_table. Never feed this into probe().
use super::{Ceiling, Engine, OPP, mtk_ceiling};
use crate::fs::decimal;

const STATUS: &str = "/proc/gpufreqv2/gpufreq_status";

#[derive(Default)]
pub(super) struct Readings {
    pub limit: Option<i64>,
    pub current: Option<i64>,
    pub no_summary: bool,
    pub asleep: bool,
    pub inactive: bool,
    pub suppress_clock: bool,
}

// Accept one labelled row. Repeated rows (even a valid last row) cannot
// provide evidence after a torn or ambiguous status response.
fn row<'a>(s:&'a str, label:&str) -> Result<Option<&'a str>,()> {
    let mut item=None;
    for line in s.lines() {
        let Some((name,values))=line.trim_start().strip_prefix('[').and_then(|l|l.split_once(']')) else {continue};
        if !name.split_ascii_whitespace().eq(label.split_ascii_whitespace()) {continue;}
        if item.replace(values).is_some(){return Err(());}
    }
    Ok(item)
}
fn field(line:&str,label:&str)->Option<i64>{
    let mut fields=line.split(',').filter_map(|part|part.split_once(':'))
        .filter(|(key,_)|key.trim()==label);
    let value=decimal(fields.next()?.1.trim()).ok()?;
    fields.next().is_none().then_some(value)
}
fn hz_at(steps:&[i64],ids:&[i64],id:i64)->Option<i64>{
    steps.get(ids.iter().position(|&i|i==id)?).copied()
}
// A power-gated SoC can still report the last index and a reference clock.
// Preserve the PPM limit but never show that clock as a running frequency.
// Another [Power State] line may carry only Timestamp or PowerStatus.
#[derive(Clone,Copy,PartialEq,Eq)]
enum Power { Unknown, On, Off, Inactive, Invalid }
fn power_state(s:&str)->Power {
    let mut result=Power::Unknown;
    for line in s.lines().filter_map(|v|v.trim_start().strip_prefix("[Power State]")) {
        if !line.contains("PowerCount:") {continue;}
        if result!=Power::Unknown {return Power::Invalid;}
        let Some(count)=field(line,"PowerCount") else {return Power::Invalid;};
        result=if count>0 {
            // MT6995 may retain a reference while the GPU is no longer active.
            // An old frequency-meter sample is not proof that it is still running.
            if field(line,"Active")==Some(0) && field(line,"CG")==Some(1)
                && field(line,"MTCMOS")==Some(0) && field(line,"BUCK")==Some(0) {
                Power::Inactive
            } else {Power::On}
        } else {
            for key in ["Active","CG","MTCMOS","BUCK"] {
                if field(line,key)!=Some(0) {return Power::Invalid;}
            }
            Power::Off
        };
    }
    result
}
fn read(s:&str,table:&str,steps:&[i64],ids:&[i64],limits:&str)->Readings {
    let mut out=Readings::default();
    let stack=table==OPP;
    let declared=mtk_ceiling(limits);
    let label=if stack {"STACK OPP"} else {"GPU OPP"};
    let opp=row(s,label);
    let seg=row(s,if stack {"STACK Segment"} else {"GPU Segment"});
    let matching=match seg {
        Ok(Some(line))=>field(line,"WorkingOPPNum")==Some(steps.len() as i64),
        Ok(None)=>true,Err(())=>false,
    };
    // Individual GPU/STACK domains can have distinct OPP tables. Require
    // explicit identification before mapping the PPM index onto a table.
    let single=s.lines().any(|l|l.starts_with("[MFGSYS Config]") && l.contains("DualBuck: False"))
        && matches!(row(s,"STACK OPP"),Ok(None));
    let bound=matching && matches!(opp,Ok(Some(_))) && (stack || single);
    let ppm=if bound {match row(s,"PPM Ceiling") {
        Ok(Some(line))=>field(line,"LimitIndex").map_or(Ceiling::Unusable,Ceiling::Index),
        Ok(None)=>Ceiling::Absent, Err(())=>Ceiling::Unusable,
    }} else {Ceiling::Absent};
    let effective=match (declared,ppm) {
        (Ceiling::Index(a),Ceiling::Index(b)) if a!=b=>Ceiling::Unusable,
        (Ceiling::Absent,b)=>b,(a,_)=>a,
    };
    out.no_summary=matches!(effective,Ceiling::Absent);
    if let Ceiling::Index(i)=effective {out.limit=hz_at(steps,ids,i);}
    let power=power_state(s);
    // An idle label describes only this sample. Never infer Android sleep,
    // a persistent power state or lost hardware from a zero clock/counter.
    let reported=opp.ok().flatten().and_then(|l|field(l,"Freq"));
    let active_clock=reported.is_some_and(|hz|steps.contains(&hz)
        || hz.checked_mul(1000).is_some_and(|v|steps.contains(&v)));
    let real=row(s,if stack {"STACK REALOPP"} else {"GPU REALOPP"});
    let meter_quiet=match real {
        Ok(Some(l))=>field(l,"FmeterFreq")==Some(0) && field(l,"OutFreq").is_some_and(|v| matches!(v,0|26000|26000000)),
        Ok(None)=>true,Err(())=>false,
    };
    let quiet_gpu=match row(s,"GPU OPP") {
        Ok(Some(l))=>matches!(field(l,"Freq"),Some(0|26000|26000000)),
        Ok(None)=>!s.contains("DualBuck: True"),Err(())=>false,
    };
    let quiet_meter=match row(s,"GPU REALOPP") {
        Ok(Some(l))=>field(l,"FmeterFreq")==Some(0) && matches!(field(l,"OutFreq"),Some(0|26000|26000000)),
        Ok(None)=>true,Err(())=>false,
    };
    out.asleep=power==Power::Off && bound && !active_clock && meter_quiet && quiet_gpu && quiet_meter
        && matches!(reported,Some(0|26000|26000000));
    // Keep this distinct from full idle. Require both clock domains and the
    // output clock to park at the reference; never display the last OPP by index.
    out.inactive=power==Power::Inactive && stack && bound && !active_clock
        && matches!(reported,Some(26000|26000000))
        && row(s,"GPU OPP").ok().flatten().is_some_and(|l|matches!(field(l,"Freq"),Some(26000|26000000)))
        && row(s,"STACK REALOPP").ok().flatten().is_some_and(|l|matches!(field(l,"OutFreq"),Some(26000|26000000)));
    out.suppress_clock=matches!(power,Power::Off|Power::Inactive|Power::Invalid);
    if matching && !out.suppress_clock {
        if let Ok(Some(line))=opp {
            out.current=field(line,"Index").and_then(|i|hz_at(steps,ids,i)).filter(|v| {
                reported.is_some_and(|n|n==*v || n.checked_mul(1000)==Some(*v))
            });
        }
    }
    out
}

impl Engine {
    pub(super) fn mtk_readings(&self,table:&str,steps:&[i64],ids:&[i64],limits:&str)->Readings {
        let text=self.root.text(STATUS,32768).unwrap_or_default();
        read(&text,table,steps,ids,limits)
    }
}
