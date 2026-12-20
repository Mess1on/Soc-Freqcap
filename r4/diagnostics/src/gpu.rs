// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0
use super::{fs,hp,num,number,read,Path};
use std::fmt::Write;

const MAX:i64=10_000_000_000;
const KG:&str="/sys/class/kgsl/kgsl-3d0";
const HAL:&str="/sys/kernel/ged/hal";
const DF:&str="/sys/class/devfreq";
const PATHS:[&str;16]=[
    "/sys/class/kgsl/kgsl-3d0/dcvs_boost",
    "/sys/class/kgsl/kgsl-3d0/min_pwrlevel",
    "/sys/class/kgsl/kgsl-3d0/default_pwrlevel",
    "/sys/class/kgsl/kgsl-3d0/min_clock_mhz",
    "/sys/kernel/gpu/gpu_min_clock",
    "/sys/class/kgsl/kgsl-3d0/devfreq/min_freq",
    "/sys/module/ged/parameters/boost_gpu_enable",
    "/sys/module/ged/parameters/enable_gpu_boost",
    "/sys/module/ged/parameters/gpu_bottom_freq",
    "/sys/kernel/ged/hal/custom_boost_gpu_freq",
    "/sys/class/devfreq/gpufreq_core/min_freq",
    "/sys/class/devfreq/gpufreq/min_freq",
    "/sys/class/devfreq/mtk-mali/min_freq",
    "/sys/class/devfreq/mali0/min_freq",
    "/sys/class/devfreq/13000000.mali/min_freq",
    "/sys/class/devfreq/48000000.mali/min_freq",
];
fn low(r:&Path,table:&str)->Option<i64> {
    let s=read(r,table,8189)?;
    let (mut min,mut max)=(MAX,0);
    for field in s.split(|c:char|c==','||c.is_ascii_whitespace()).filter(|t|!t.is_empty()) {
        let f=number(field).filter(|n|(1..=MAX).contains(n))?;min=min.min(f);max=max.max(f);
    }
    (max>min && max<=min*100).then_some(min)
}
fn ged(r:&Path)->Option<(i64,i64)> {
    let count=num(r,&format!("{HAL}/total_gpu_freq_level_count")).unwrap_or(0);
    if count>256||count==1{return None;}
    let mut real=(count>=2).then_some(count-1);
    if let Some(s)=read(r,&format!("{HAL}/eb_dvfs_policy"),32767) {
        if let Some((_,line))=s.split_once("OPP-- Real min:") {
            let (a,b)=line.lines().next()?.split_once("Virtual min:")?;
            let (a,b)=(number(a)?,number(b)?);
            if a<1 || a>b || b>255 || real.is_some_and(|n|n!=a){return None;}
            real=Some(a);
        }
    }
    for table in ["/proc/gpufreqv2/stack_working_opp_table","/proc/gpufreqv2/gpu_working_opp_table","/proc/gpufreq/gpufreq_opp_dump"] {
        if !hp(r,table).exists(){continue;}
        let mut prev=None;let mut pick=None;let mut n=0;
        for line in read(r,table,32766)?.lines() {
            let Some((_,tail))=line.split_once('[')else{continue};
            if !tail.as_bytes().first().is_some_and(u8::is_ascii_digit){continue;}
            let (idx,rest)=tail.split_once(']')?;let i=number(idx)?;
            let tail=rest.split_once("freq")?.1.trim_start().strip_prefix([':', '='])?.trim_start();
            let mut f=number(tail.split(|c:char|c==','||c.is_ascii_whitespace()).next()?)?;
            if f>=10_000_000 && f%1000==0{f/=1000;}
            if i>255 || !(10_000..=10_000_000).contains(&f) || prev.is_some_and(|(id,v)|i<=id||f>v){return None;}
            n+=1;prev=Some((i,f));if real.is_none_or(|v|v==i){pick=prev;}
        }
        return if n>=2{pick}else{None};
    }
    if hp(r,"/sys/module/ged/parameters/gpu_cust_boost_freq").exists(){return None;}
    Some((real?,-1))
}
fn mali(name:&str)->bool {
    let leaf=match name.split_once('.') {
        Some((n,v)) if (4..=16).contains(&n.len()) && n.bytes().all(|b|b.is_ascii_hexdigit())=>v,
        None=>name,_=>return false,
    };
    leaf.strip_prefix("mali").or_else(||leaf.strip_prefix("gpu"))
        .is_some_and(|s|s.is_empty() || (s.len()==1 && s.as_bytes()[0].is_ascii_digit()))
}
fn row(out:&mut String,r:&Path,p:&str,id:usize,target:i64){
    if matches!(hp(r,p).try_exists(),Ok(false)){return;}
    let (mut live,mut kind)=(-1,"denied");
    if let Some(raw)=read(r,p,511){
        let s=raw.trim();let bit=matches!(id,0|6|7);
        let max=if bit{1}else if matches!(id,1|2|9){255}else{MAX};
        let n=if bit && s.eq_ignore_ascii_case("y"){Some(1)}else if bit && s.eq_ignore_ascii_case("n"){Some(0)}else{number(s)};
        kind="invalid";
        if let Some(v)=n.filter(|_|raw.len()<511){live=v;if v<=max {kind="ok";}}
    }
    let _=writeln!(out,"{p} current={live} target={target} read={kind}");
}
pub fn gpu_boost_info(r:&Path)->String {
    let mut out=String::new();
    let count=num(r,&format!("{KG}/num_pwrlevels")).unwrap_or(0);
    let kgsl=count>0 || PATHS[..6].iter().enumerate().any(|(i,p)|i!=4&&hp(r,p).exists());
    if kgsl {
        let level=if (2..=256).contains(&count){count-1}else{-1};
        let default=if hp(r,&format!("{KG}/devfreq")).exists(){level}else{-1};
        let mut hz=low(r,&format!("{KG}/devfreq/available_frequencies")).or_else(||low(r,&format!("{KG}/gpu_available_frequencies"))).unwrap_or(-1);
        let guessed=if hz>=10_000_000 && hz%1_000_000==0{hz/1_000_000}else{hz};
        let mhz=low(r,&format!("{KG}/freq_table_mhz")).unwrap_or(guessed);
        let mhz=if (1..10_000).contains(&mhz){mhz}else{-1};
        if hz<10_000_000{hz=if mhz>0{mhz*1_000_000}else{-1};}
        for (i,t) in [0,level,default,mhz,mhz,hz].into_iter().enumerate(){row(&mut out,r,PATHS[i],i,t);}
    } else {
        let (idx,khz)=ged(r).unwrap_or((-1,-1));
        for (i,t) in [0,0,khz,idx].into_iter().enumerate(){row(&mut out,r,PATHS[i+6],i+6,t);}
        let freq=|p:&str|low(r,&p.replace("/min_freq","/available_frequencies")).unwrap_or(-1);
        for (i,p) in PATHS.iter().enumerate().skip(10){row(&mut out,r,p,i,freq(p));}
        if let Ok(dir)=fs::read_dir(hp(r,DF)) {
            let mut extra=None;
            for item in dir.flatten().take(256){
                let name=item.file_name();let Some(v)=name.to_str().filter(|s|mali(s)) else {continue;};
                let path=format!("{DF}/{v}/min_freq");
                if PATHS.contains(&path.as_str()) || !hp(r,&path).is_file(){continue;}
                let f=freq(&path);
                if extra.is_none() || f>0 {extra=Some((path,f));}
                if f>0{break;}
            }
            if let Some((path,f))=extra{row(&mut out,r,&path,16,f);}
        }
    }
    out
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn sparse_ged_does_not_guess_table_length(){
        let d=std::env::temp_dir().join(format!("ged-{}",std::process::id()));
        let p=hp(&d,"/proc/gpufreq/gpufreq_opp_dump");
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(&p,"[00] freq = 900000\n[07] freq = 380000\n").unwrap();
        assert_eq!(ged(&d),Some((7,380000)));
        fs::write(&p,"[07] freq = 900000\n[00] freq = 380000\n").unwrap();
        assert_eq!(ged(&d),None);
        assert!(!mali("gpu-bus") && mali("aa100.mali0") && !mali("foo.mali0"));
        fs::remove_dir_all(d).unwrap();
    }
}
