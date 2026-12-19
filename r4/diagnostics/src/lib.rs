// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0
//! Read-only GPU boost and KTune diagnostics. All paths come from an explicit
//! fixture root; production callers must provide the Android root and never
//! pass a user-configured path. No node is opened for write.
#![forbid(unsafe_code)]
use std::{fs, path::Path};

fn read(root:&Path,p:&str)->Option<String>{
    let p=root.join(p.trim_start_matches('/'));
    let b=fs::read(p).ok()?; if b.len()>8192||b.contains(&0){return None};
    Some(String::from_utf8_lossy(&b).trim().to_owned())
}
fn first(root:&Path,paths:&[&str])->Option<(String,String)>{
    paths.iter().find_map(|p|read(root,p).map(|v|((*p).into(),v)))
}

pub fn gpu_boost_info(root:&Path)->String {
    let specs=[
        ("pwrlevel","sys/class/kgsl/kgsl-3d0/max_pwrlevel"),
        ("max_gpuclk","sys/class/kgsl/kgsl-3d0/max_gpuclk"),
        ("devfreq","sys/class/kgsl/kgsl-3d0/devfreq/max_freq"),
        ("ged","sys/kernel/ged/hal/custom_upbound_gpu_freq"),
        ("mali","sys/class/devfreq/mali0/max_freq"),
    ];
    let mut out=String::new();out.push_str("gpu_boost_backend=readonly\n");
    let mut found=0;
    for (name,path) in specs {if let Some(v)=read(root,path){found+=1;out.push_str(&format!("gpu_{name}_path=/{path}\ngpu_{name}_value={v}\n"));}}
    if found==0 {out.push_str("gpu_boost_result=unavailable\n");}
    else {out.push_str("gpu_boost_result=observed\n");}
    out
}

pub fn ktune_info(root:&Path,soc:&str)->String {
    let mut out=format!("ktune_soc={soc}\nktune_backend=readonly\n");
    let gov=first(root,&["sys/devices/system/cpu/cpufreq/policy0/scaling_governor","sys/devices/system/cpu/cpufreq/policy6/scaling_governor"]);
    if let Some((p,v))=gov {out.push_str(&format!("ktune_governor_path=/{p}\nktune_governor={v}\n"));}
    let files=[
        ("hispeed","sys/devices/system/cpu/cpufreq/policy6/walt/hispeed_freq"),
        ("up_rate","sys/devices/system/cpu/cpufreq/policy6/walt/up_rate_limit_us"),
        ("down_rate","sys/devices/system/cpu/cpufreq/policy6/walt/down_rate_limit_us"),
        ("walt_cap","proc/sys/walt/sched_high_perf_cluster_freq_cap"),
    ];
    for (name,p) in files {if let Some(v)=read(root,p){out.push_str(&format!("ktune_{name}={v}\n"));}}
    out.push_str("ktune_write_count=0\nktune_result=observed\n");out
}

pub fn dispatch(args:&[String],root:&Path,soc:&str)->Option<i32>{
    match args.first()?.as_str(){"gpu_boost_info"=>{print!("{}",gpu_boost_info(root));Some(0)},"ktune_info"=>{print!("{}",ktune_info(root,soc));Some(0)},_=>None}
}

#[cfg(test)]
mod tests {
 use super::*;use std::fs;
 #[test]fn only_reads_fixed_files(){let d=std::env::temp_dir().join(format!("sf-diag-{}",std::process::id()));fs::create_dir_all(d.join("sys/devices/system/cpu/cpufreq/policy6/walt")).unwrap();fs::create_dir_all(d.join("proc/sys/walt")).unwrap();fs::write(d.join("sys/devices/system/cpu/cpufreq/policy6/walt/hispeed_freq"),"1497600\n").unwrap();fs::write(d.join("proc/sys/walt/sched_high_perf_cluster_freq_cap"),"2147483647 2147483647\n").unwrap();let s=ktune_info(&d,"sm8850");assert!(s.contains("1497600")&&s.contains("write_count=0"));assert!(!d.join("sys/devices/system/cpu/cpufreq/policy6/scaling_max_freq").exists());let _=fs::remove_dir_all(d);}
 #[test]fn unavailable_is_explicit(){let d=std::env::temp_dir().join(format!("sf-diag-none-{}",std::process::id()));fs::create_dir_all(&d).unwrap();assert!(gpu_boost_info(&d).contains("unavailable"));let _=fs::remove_dir_all(d);}
}
