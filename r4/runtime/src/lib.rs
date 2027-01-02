// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0
//! Standalone R4 runtime. The host test root is an explicit Rust value, never
//! selected by an environment variable, Android argument or user config.
use std::ffi::OsString;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Write};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

pub mod config;
mod api_status;
mod control;
mod transaction;
mod reset_tx;
mod scene_tx;
// 旧版适配器用于主机时序对照；设备侧只使用 sf_sensors::Monitor。
#[cfg(not(target_os="android"))]
pub mod adapt;
pub mod cores;
pub mod load;
pub mod export;
#[cfg(not(target_os="android"))]
pub mod props_fallback;
pub mod policy;
pub mod lifecycle;
pub mod daemon;
mod controls;
mod scenes;
mod threads;
mod frame_control;
mod limiter;
mod service;
mod sleep;
mod sleep_caps;
mod overrides;
#[cfg(test)]
mod integration;
#[cfg(feature = "preview")]
pub const VERSION: &str = "R1.0.2 Next";
#[cfg(not(feature = "preview"))]
pub const VERSION: &str = "2.6 R3 Down Only";

pub fn mono_ms() -> i64 {
    let mut t = libc::timespec { tv_sec: 0, tv_nsec: 0 };
    // SAFETY: t is initialized, aligned and writable for the duration of the call.
    if unsafe { libc::clock_gettime(libc::CLOCK_MONOTONIC, &mut t) } == 0 {
        t.tv_sec.saturating_mul(1000) + t.tv_nsec / 1_000_000
    } else {
        0
    }
}

#[derive(Clone, Debug)]
pub struct Paths {
    pub root: PathBuf,
    pub data: PathBuf,
    pub runtime: PathBuf,
    pub module: PathBuf,
    // Per-mirror replay time, never a system or configuration option.
    #[cfg(test)]
    pub(crate) scan_elapsed: Option<std::time::Duration>,
    #[cfg(test)] pub(crate) replay_age_ms: Option<i64>,
}
impl Paths {
    pub fn android() -> Self { Self::at(Path::new("/")) }
    pub fn at(root:&Path) -> Self {
        Self {#[cfg(test)] scan_elapsed:None,#[cfg(test)] replay_age_ms:None,
              root:root.to_owned(), data:root.join("data/adb/soc_freqcap"),
              runtime:root.join("dev/soc_freqcap"), module:root.join("data/adb/modules/soc_freqcap")}
    }
    pub fn cpus(&self)->PathBuf {self.root.join("sys/devices/system/cpu")}
    pub fn status(&self)->PathBuf {self.runtime.join("status")}
    pub fn config(&self)->PathBuf {self.data.join("socfreq.conf")}
    pub fn lock(&self)->PathBuf {self.data.join("socfreqd.lock")}
}

fn open_read(p:&Path)->io::Result<File> {
    OpenOptions::new().read(true).custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK | libc::O_CLOEXEC).open(p)
}
pub fn read_small(p:&Path,limit:usize)->io::Result<Vec<u8>> {
    let mut buf = Vec::new();
    open_read(p)?.take((limit+1) as u64).read_to_end(&mut buf)?;
    if buf.len()>limit {return Err(io::Error::new(io::ErrorKind::InvalidData,"size limit"));}
    Ok(buf)
}
fn single(p:&Path,limit:usize)->Vec<u8>{
    let mut b=vec![0;limit];
    let n=open_read(p).and_then(|mut f| f.read(&mut b)).unwrap_or(0);
    b.truncate(n);
    while matches!(b.last(),Some(0|b' '|b'\t'|b'\n'|b'\r')) {b.pop();}
    if let Some(i)=b.iter().position(|&v|v==0) {b.truncate(i);}
    b
}
pub fn stamp(p:&Path)->u64{
    let Ok(s)=fs::metadata(p) else {return 0};
    let ns=(s.mtime() as u64).wrapping_mul(1_000_000_000).wrapping_add(s.mtime_nsec() as u64);
    ns ^ (s.size()<<32) ^ s.ino()
}
fn same_object(a:&fs::Metadata,b:&fs::Metadata)->bool {
    a.dev()==b.dev() && a.ino()==b.ino()
}
pub fn current_owner(p:&Paths)->Option<i32>{
    let pid=std::str::from_utf8(&single(&p.lock(),31)).ok()?.trim().parse::<i32>().ok()?;
    if pid<=1 {return None;}
    let base=p.root.join(format!("proc/{pid}"));
    let name=single(&base.join("comm"),31);
    if !name.starts_with(b"socfreqd") {return None;}
    let owner=fs::metadata(base.join("exe")).ok()?;
    let own=fs::metadata(p.root.join("proc/self/exe")).ok()?;
    same_object(&owner,&own).then_some(pid)
}

fn active(p:&Paths,kin:bool)->Option<String> {
    let pid=current_owner(p)?;
    let mut f=open_read(&p.status()).ok()?;
    let st=f.metadata().ok()?;
    let now=SystemTime::now().duration_since(UNIX_EPOCH).ok()?.as_secs() as i64;
    if !st.is_file() || st.len()>8192 || !(0..=30).contains(&now.saturating_sub(st.mtime())) {return None;}
    let mut status=String::new();
    if Read::by_ref(&mut f).take(8193).read_to_string(&mut status).ok()? > 8192 {return None;}
    let (mut on,mut owner,mut mode)=(false,None,None);
    for l in status.split_inclusive('\n') {
        match l {
            "screen=on\n"=>on=true, "strat=0\n"=>mode=Some("cap"), "strat=1\n"=>mode=Some("smart"),
            _=>if let Some(n)=l.strip_prefix("pid="){owner=n.trim().parse::<i32>().ok();}
        }
    }
    if !on || owner!=Some(pid) {return None;}
    let mode=mode?;
    if !kin {return Some(format!("{mode}\n"));}
    let id=config::Config::identity(p);
    if id[0]==0 {return None;}
    let balanced=mode=="cap" && id[5]!=0 && config::Config::cli_snapshot(p).ok()?.strength>40;
    let live=config::kin_stamp(id,balanced);
    // `f` pins one complete atomic frame. A new tick is not a conflict;
    // a different owner or a reload, including an AI overlay, is.
    if lifecycle::paused(p) || lifecycle::blocked(p) {return None;}
    if status.lines().any(|l| l.starts_with("kin_")) {
        let unique=|key:&str| {
            let mut matches=status.lines().filter_map(|line|line.strip_prefix(key));
            let value=matches.next()?;
            matches.next().is_none().then_some(value)
        };
        let expected=if mode=="smart" {"1"} else {"0"};
        if unique("kin_protocol=")? != "3" || unique("kin_loaded=")? != live
            || unique("kin_overlay=")? != format!("{:x}",id[if mode=="smart" {6} else {8}])
            || unique("pid=")? != pid.to_string() || unique("screen=")? != "on"
            || unique("strat=")? != expected {return None;}
    }
    if id!=config::Config::identity(p) || current_owner(p)!=Some(pid){return None;}
    Some(format!("{mode} {pid} {live}\n"))
}

/// Recognized CLI calls return the legacy exit code, including missing data.
/// Unported commands are delegated by the *migration front door* only.
pub fn dispatch(p:&Paths,args:&[OsString])->Option<i32> {
    let cmd=args.first().map_or(b"start".as_slice(),|a|a.as_bytes());
    if matches!(cmd,b"sleep-worker"|b"sleep-owner"|b"sleep-stop"|b"sleep-recover"|b"sleep-check") {
        return Some(if args.len()==1 {sleep::command(p,cmd)} else {2});
    }
    if matches!(cmd,b"start"|b"stop"|b"uninstall"|b"restart") {
        let result=match cmd {
            b"stop"=>lifecycle::request_stop(p,false),
            b"uninstall"=>lifecycle::request_stop(p,true),
            b"restart"=>lifecycle::restart(p),
            _=>service::run(p),
        };
        return Some(match result {Ok(())=>0, Err(e)=>{eprintln!("socfreqd: {e}");1}});
    }
    if cmd==b"control" {return Some(control::run(&args[1..]));}
    if cmd==b"scene-tx" {return Some(scene_tx::run(p,&args[1..]));}
    if cmd==b"file-tx" {return Some(transaction::run(p,&args[1..]));}
    if cmd==b"reset-tx" {return Some(reset_tx::run(p,&args[1..]));}
    if cmd==b"ai-probe" {return Some(transaction::ai_probe(p,&args[1..]));}
    if matches!(cmd,b"label"|b"labels"|b"icon"|b"iconpath"|b"score") {return sf_resources::dispatch(args);}
    if cmd==b"gpu_boost_info" {
        if args.len()!=1 {return Some(2);}
        return Some(if io::stdout().lock().write_all(controls::Controls::boost_info(p).as_bytes()).is_ok(){0}else{3});
    }
    if cmd==b"ktune_info" {
        let argv=args.iter().map(|v|String::from_utf8_lossy(v.as_bytes()).into_owned()).collect::<Vec<_>>();
        return sf_diagnostics::dispatch(&argv,&p.root,&export::soc_name());
    }
    if cmd==b"cap-probe" {
        let Some(params)=args[1..].iter().map(|v|v.to_str().map(str::to_owned)).collect::<Option<Vec<String>>>() else {return Some(2);};
        return Some(sf_events::probe(&params));
    }
    let mut out=io::stdout().lock();
    match cmd {
        b"thread-rules-check" => {
            let mut raw=Vec::new();
            if args.len()!=1 || io::stdin().take(98305).read_to_end(&mut raw).is_err() || raw.len()>98304 { return Some(2); }
            let Some(result)=threads::inspect(p,&raw) else {return Some(2)};
            if out.write_all(result.as_bytes()).is_err() { return Some(1); }
        }
        b"thread-profile-check" => {
            let mut raw=Vec::new();
            if args.len()!=1 || io::stdin().take(32769).read_to_end(&mut raw).is_err() || raw.len()>32768 { return Some(2); }
            let Some(result)=threads::profile_inspect(&raw) else {return Some(2)};
            if out.write_all(result.as_bytes()).is_err() { return Some(1); }
        }
        b"sleep-plan" => {
            let Ok(plan)=sleep_caps::report(p) else {return Some(1)};
            let _=out.write_all(plan.as_bytes());
        }
        b"log-now" => {
            if args.len()!=1 {return Some(2);}
            if out.write_all(api_status::log_now::summary(p).as_bytes()).is_err(){return Some(3);}
        }
        b"owner-status" => {let _=writeln!(out,"alive={}",u8::from(current_owner(p).is_some()));}
        b"version" => {let _=writeln!(out,"socfreqd {VERSION}");}
        b"usage-history" => {
            let [_,op,key]=args else{return Some(2)};
            let (Some(op),Some(key))=(op.to_str(),key.to_str()) else {return Some(2)};
            let Ok(text)=daemon::power_log::command(p,op,key) else{return Some(3)};
            if out.write_all(text.as_bytes()).is_err(){return Some(3);}
        }
        b"usage-report" => {
            if args.len()!=1{return Some(2);}
            let Some(bytes)=api_status::usage_report(p) else {return Some(3)};
            if out.write_all(&bytes).is_err(){return Some(3);}
        }
        b"api-status" => {
            let hint=match args {
                [_,_] => "",
                [_,_,hint] => match hint.to_str() {
                    Some(s) if !s.is_empty() && s.len()<=80 && s.bytes().all(|b| b.is_ascii_alphanumeric() || b"-_,.".contains(&b)) => s,
                    _ => return Some(2),
                },
                _=>return Some(2),
            };
            let Ok(text)=api_status::report(p,Path::new(&args[1]),hint) else {return Some(3)};
            if out.write_all(text.as_bytes()).and_then(|_| out.flush()).is_err() {return Some(3);}
        }
        b"status" => {
            let bytes=single(&p.status(),8191);
            let _=out.write_all(if bytes.is_empty(){b"state=unknown\n"}else{&bytes});
        }
        b"probe_min" => {let _=writeln!(out,"min=system");}
        b"ai-context-version" => {let _=writeln!(out,"2");}
        b"monotonic" => {let _=writeln!(out,"{}",mono_ms()/1000);}
        b"cores" => {let _=out.write_all(cores::report(p,true).as_bytes());}
        b"export" | b"probe" => {
            let Ok(value)=export::report(p,cmd==b"probe") else {return Some(1);};
            let _=out.write_all(value.as_bytes());
        }
        b"ai-active-mode" => {
            let Some(text)=active(p,args.len()==2 && args[1]=="kin-stamp") else {return Some(1);};
            let _=out.write_all(text.as_bytes());
        }
        _ => return None,
    }
    let _=out.flush();Some(0)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn identity_stamp_and_mode() {
        let temp=std::env::temp_dir().join(format!("sf-role-{}-{}",std::process::id(),mono_ms()));
        fs::create_dir(&temp).unwrap();
        let p=Paths::at(&temp);
        for path in [&p.runtime,&p.data,&temp.join("proc/999"),&temp.join("proc/self")] {fs::create_dir_all(path).unwrap();}
        fs::write(p.lock(),"999\n").unwrap();fs::write(temp.join("proc/999/comm"),"socfreqd\n").unwrap();
        fs::write(temp.join("proc/999/exe"),"fake").unwrap();
        fs::write(p.status(),"pid=999\nstrat=0\nscreen=on\n").unwrap();
        assert!(active(&p,false).is_none());
        fs::hard_link(temp.join("proc/999/exe"),temp.join("proc/self/exe")).unwrap();
        fs::write(temp.join("proc/999/comm"),"exe\n").unwrap();
        assert!(active(&p,false).is_none());
        fs::write(temp.join("proc/999/comm"),"socfreqd\n").unwrap();
        assert_eq!(active(&p,false).as_deref(),Some("cap\n"));
        assert!(active(&p,true).is_none());fs::write(p.config(),"PERF_STRENGTH=20\n").unwrap();
        assert_eq!(active(&p,true).unwrap(),format!("cap 999 {:x}:0:0:0:0\n",stamp(&p.config())));
        for text in ["pid=998\nstrat=0\nscreen=on\n", "pid=999\nscreen=on\n", "pid=999\nstrat=1\nscreen=off\n"] {
            fs::write(p.status(),text).unwrap();assert!(active(&p,false).is_none());
        }
        fs::remove_dir_all(&temp).unwrap();
    }
}
