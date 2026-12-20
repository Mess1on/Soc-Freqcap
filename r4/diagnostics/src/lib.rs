// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0
//! Diagnostic commands only. R3 explicitly disables KTune, even with old settings.
#![forbid(unsafe_code)]
use std::fmt::Write as _;
use std::fs::{self,OpenOptions};
use std::io::Read;
use std::os::unix::fs::{MetadataExt,OpenOptionsExt};
use std::path::{Path,PathBuf};
mod gpu;
pub use gpu::gpu_boost_info;

const CPUFREQ:&str="/sys/devices/system/cpu/cpufreq";
fn hp(root:&Path,name:&str)->PathBuf {root.join(name.trim_start_matches('/'))}
fn read(root:&Path,name:&str,max:usize)->Option<String> {
    let path=hp(root,name);
    let resolved=path.canonicalize().ok()?;
    if root==Path::new("/") {
        if !resolved.starts_with("/sys") && resolved!=path {return None;}
    } else if resolved!=path || !resolved.starts_with(root) {return None;}
    let f=OpenOptions::new().read(true).custom_flags(libc::O_NOFOLLOW|libc::O_NONBLOCK|libc::O_CLOEXEC).open(resolved).ok()?;
    if !f.metadata().ok()?.is_file(){return None;}
    let mut text=String::new(); f.take(max as u64+1).read_to_string(&mut text).ok()?;
    (text.len()<=max && !text.contains('\0')).then_some(text)
}
fn number(s:&str)->Option<i64>{
    let s=s.trim();if s.is_empty()||!s.bytes().all(|b|b.is_ascii_digit()){return None;}
    s.parse().ok()
}
fn num(root:&Path,name:&str)->Option<i64>{number(&read(root,name,63)?)}

struct Node {key:(u64,u64),param:usize,base:i64,live:i64,refs:usize,global:bool,writable:bool}
fn original(journal:&str,name:&str,live:i64)->i64 {
    for line in journal.split_inclusive('\n').filter(|s|s.ends_with('\n') && s.len()<400){
        let mut parts=line.split_ascii_whitespace();
        if parts.next()!=Some(name){continue;}
        if let (Some(a),Some(b),None)=(parts.next().and_then(number),parts.next().and_then(number),parts.next()){
            if b==live{return a;}
        }
    }
    live
}

/// Render the same three columns as kt_info_report. No opening for write.
pub fn ktune_info(root:&Path,soc:&str)->String {
    let journal=read(root,"/dev/soc_freqcap/ktune.saved",65536).unwrap_or_default();
    let mut nodes:Vec<Node>=Vec::new();let mut rows=Vec::new();
    for i in 0..16 {
        let d=format!("{CPUFREQ}/policy{i}");
        let known=num(root,&format!("{d}/cpuinfo_max_freq")).is_some_and(|n|n>0) ||
            read(root,&format!("{d}/scaling_available_frequencies"),4095).is_some_and(|s|s.split_ascii_whitespace().filter_map(number).any(|n|n>0));
        if !known{continue;}
        let g=read(root,&format!("{d}/scaling_governor"),31).unwrap_or_default();
        let gov=g.trim();let gov=if !gov.is_empty() && gov.bytes().all(|b|b.is_ascii_lowercase()||b.is_ascii_digit()||matches!(b,b'_'|b'-')){gov}else{"-"};
        let mut ids=[None;3];
        if matches!(gov,"walt"|"schedutil"|"sugov_ext") {
            for (param,k) in ["up_rate_limit_us","down_rate_limit_us","hispeed_load"].iter().enumerate(){
                let choices=[format!("{d}/{gov}/{k}"),format!("{d}/{k}"),format!("{CPUFREQ}/{gov}/{k}")];
                let Some((n,p))=choices.iter().enumerate().find(|(_,p)|hp(root,p).exists()) else {continue;};
                let Ok(meta)=fs::metadata(hp(root,p)) else {continue;};
                let Some(live)=num(root,p).filter(|&v|v<=i64::from(i32::MAX)) else {continue;};
                let key=(meta.dev(),meta.ino());
                let j=nodes.iter().position(|item|item.key==key).unwrap_or(nodes.len());
                if j==nodes.len(){nodes.push(Node{key,param,base:original(&journal,p,live),live,refs:0,global:false,writable:meta.mode()&0o222!=0});}
                ids[param]=Some(j);let node=&mut nodes[j];node.refs+=1;node.global|=n==2;node.writable&=node.param==param;
            }
        }
        rows.push((i,gov.to_owned(),ids));
    }
    for node in &mut nodes {node.writable&=!node.global||node.refs==rows.len();}
    let mut out=format!("ktinfo=2\nsoc={soc}\nstyle=0\nsupported={}\n",u8::from(nodes.iter().any(|n|n.writable)));
    for (i,gov,ids) in &rows {
        let _=write!(out,"policy=policy{i}\t{gov}");
        for id in ids {
            if let Some(j)=id {
                let n=&nodes[*j];let _=write!(out,"\t{},{},{},{},{}",n.live,n.base,n.base,u8::from(n.global||n.refs>1),u8::from(n.writable));
            } else {out.push_str("\t-");}
        }
        out.push('\n');
    }
    for (i,_,ids) in rows {
        if let Some(j)=ids[2] {
            let n=&nodes[j];let changed=n.base!=n.live;
            let _=write!(out,"hispeed_load=policy{i} live={} target={} source={}",n.live,n.base,if changed{"journal"}else{"live"});
            if changed{let _=write!(out," before={}",n.base);}out.push('\n');
        }
    }
    out
}

pub fn dispatch(args: &[String], root: &Path, soc: &str) -> Option<i32> { match args.first()?.as_str() { "gpu_boost_info" => { print!("{}", gpu_boost_info(root)); Some(0) }, "ktune_info" => { print!("{}", ktune_info(root, soc)); Some(0) }, _ => None } }

#[cfg(test)]
mod tests {
    use super::*; use std::fs;
    fn put(root: &Path, path: &str, value: &str) { let p = hp(root, path); fs::create_dir_all(p.parent().unwrap()).unwrap(); fs::write(p, value).unwrap(); }
    #[test] fn empty_root_is_r3_parity() { let root = std::env::temp_dir().join(format!("sf-diag-{}", std::process::id())); let _ = fs::remove_dir_all(&root); fs::create_dir_all(&root).unwrap(); assert_eq!(gpu_boost_info(&root), ""); assert_eq!(ktune_info(&root, "未知"), "ktinfo=2\nsoc=未知\nstyle=0\nsupported=0\n"); let _ = fs::remove_dir_all(root); }
    #[test] fn gpu_uses_real_kgsl_nodes() { let root = std::env::temp_dir().join(format!("sf-gpu-{}", std::process::id())); let _ = fs::remove_dir_all(&root); put(&root, "/sys/class/kgsl/kgsl-3d0/num_pwrlevels", "14\n"); put(&root, "/sys/class/kgsl/kgsl-3d0/min_pwrlevel", "10\n"); put(&root, "/sys/class/kgsl/kgsl-3d0/devfreq/min_freq", "222000000\n"); put(&root, "/sys/class/kgsl/kgsl-3d0/devfreq/available_frequencies", "900000000 222000000 160000000\n"); assert!(gpu_boost_info(&root).contains("min_pwrlevel current=10 target=13 read=ok")); let _ = fs::remove_dir_all(root); }
    #[test] fn ktune_reads_policy_nodes_without_writes() { let root = std::env::temp_dir().join(format!("sf-kt-{}", std::process::id())); let _ = fs::remove_dir_all(&root); for (id, max) in [(0, "3532800"), (6, "4320000")] { let d = format!("{CPUFREQ}/policy{id}"); put(&root, &format!("{d}/cpuinfo_max_freq"), max); put(&root, &format!("{d}/scaling_governor"), "walt\n"); put(&root, &format!("{d}/walt/up_rate_limit_us"), if id == 0 { "000\n" } else { "1000\n" }); } let s = ktune_info(&root, "sm8850"); assert!(s.starts_with("ktinfo=2\nsoc=sm8850\nstyle=0\nsupported=1\n")); assert!(s.contains("policy=policy0\twalt\t0,0,0,0,1")); let _ = fs::remove_dir_all(root); }
}
