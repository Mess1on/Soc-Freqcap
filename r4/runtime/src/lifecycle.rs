// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0
//! Lifecycle control: one owner, durable PID file, boot-local handback.
//! Do not assume Drop runs after an abort or device power loss.
use crate::{current_owner,mono_ms,Paths};
use sf_device::{Engine,Pending};
use std::fs::{self,File,OpenOptions};
use std::io::{self,Write};
use std::os::fd::AsRawFd;
use std::os::unix::fs::{DirBuilderExt,MetadataExt,OpenOptionsExt};
use std::path::Path;
use std::sync::atomic::{AtomicBool,Ordering};
use std::time::Duration;

static STOP:AtomicBool=AtomicBool::new(false);
extern "C" fn interrupt(_:libc::c_int){ STOP.store(true,Ordering::Relaxed); }
pub fn stopping()->bool{STOP.load(Ordering::Relaxed)}
pub(crate) fn handlers()->io::Result<()> {
    // SAFETY: the handler has the C signal ABI, performs only an atomic store,
    // remains valid for the lifetime of the process, and does not unwind.
    unsafe {
        let mut action:libc::sigaction=std::mem::zeroed();
        action.sa_sigaction=interrupt as *const () as libc::sighandler_t;
        libc::sigemptyset(&mut action.sa_mask);
        for sig in [libc::SIGTERM,libc::SIGINT] {
            if libc::sigaction(sig,&action,std::ptr::null_mut())<0 {return Err(io::Error::last_os_error());}
        }
        action.sa_sigaction=libc::SIG_IGN;
        if libc::sigaction(libc::SIGHUP,&action,std::ptr::null_mut())<0 {return Err(io::Error::last_os_error());}
    }
    Ok(())
}
fn fail(s:&str)->io::Error{io::Error::new(io::ErrorKind::InvalidData,s)}
fn private(dir:&Path)->io::Result<()> {
    if !dir.exists(){fs::DirBuilder::new().mode(0o700).create(dir)?;}
    runtime_identity(dir).map(|_| ())
}
pub(crate) fn runtime_identity(dir:&Path)->io::Result<(u64,u64)> {
    let info=dir.symlink_metadata()?;
    // SAFETY: geteuid has no arguments or memory preconditions.
    if !info.is_dir() || info.uid()!=unsafe{libc::geteuid()} || info.mode()&0o022!=0 {return Err(fail("unsafe runtime directory"));}
    Ok((info.dev(), info.ino()))
}
pub fn write_atomic(dir:&Path,name:&str,data:&[u8])->io::Result<()> {
    if !matches!(name,"eco.frame"|"usage.ack"|"usage.reset"|"usage.frame"|"heartbeat"|"status"|"topology.saved"|"state"|"pause"|"cores.state"|"fas.last"|"controls.saved"|"affinity.saved"|"sleep.log"
        |"dsleep.log"|"dsleep.pid"|"ds_idle"|"ds_state"|"ds_snap.conf"|"ds_stats.conf"|"ds_wakes.conf"|"ds_white_miss"|"owner"|"pid") {
        return Err(fail("unsupported output"));
    }
    let tmp=dir.join(format!(".{name}.{}.{}",std::process::id(),mono_ms()));
    let mut f=OpenOptions::new().write(true).create_new(true).mode(0o600).custom_flags(libc::O_NOFOLLOW|libc::O_CLOEXEC).open(&tmp)?;
    let result=f.write_all(data).and_then(|_|f.sync_data()).and_then(|_|fs::rename(&tmp,dir.join(name)));
    if result.is_err(){let _=fs::remove_file(tmp);}
    result
}
fn compat_link(target:&Path,link:&Path)->io::Result<()> {
    match fs::read_link(link) {
        Ok(existing) if existing==target=>Ok(()),
        Err(e) if e.kind()==io::ErrorKind::NotFound=>std::os::unix::fs::symlink(target,link),
        _=>Err(fail("unexpected status/heartbeat link")),
    }
}
pub(crate) fn upgrade_pending(p:&Paths)->bool {
    !matches!(p.module.join(".sfc-upgrade-boot").symlink_metadata(),
        Err(e) if e.kind()==io::ErrorKind::NotFound)
}
pub fn blocked(paths:&Paths)->bool {
    [paths.data.join("safemode"),paths.module.join("disable"),paths.module.join("remove")].iter().any(|p|p.try_exists().unwrap_or(true))
}
pub fn paused(paths:&Paths)->bool {paths.data.join("pause").try_exists().unwrap_or(true)}

pub struct Owner {lock:File,paths:Paths,last_beat:Option<i64>}
impl Owner {
    pub fn acquire(p:&Paths)->io::Result<Self> {
        private(&p.data)?;private(&p.runtime)?;private(&p.data.join("run"))?;
        let mut lock=OpenOptions::new().read(true).write(true).create(true).truncate(false)
            .custom_flags(libc::O_CLOEXEC|libc::O_NOFOLLOW|libc::O_NONBLOCK).mode(0o600).open(p.lock())?;
        let st=lock.metadata()?;
        if !st.is_file() || st.nlink()!=1 || st.uid()!=p.data.metadata()?.uid(){return Err(fail("invalid owner lock"));}
        // SAFETY: locked while the sole File is live, no PID signaling on conflicts.
        if unsafe { libc::flock(lock.as_raw_fd(),libc::LOCK_EX|libc::LOCK_NB) }!=0 {return Err(io::Error::last_os_error());}
        if !super::same_object(&st,&p.lock().symlink_metadata()?) {return Err(fail("lock changed"));}
        for item in ["heartbeat","status"] {compat_link(&p.runtime.join(item),&p.data.join("run").join(item))?;}
        lock.set_len(0)?;writeln!(lock,"{}",std::process::id())?;lock.sync_all()?;
        Ok(Self{lock,paths:p.clone(),last_beat:None})
    }
    /// The lock descriptor and the canonical on-disk inode must still agree.
    pub fn alive(&self)->bool {
        self.lock.metadata().ok().zip(self.paths.lock().symlink_metadata().ok())
            .is_some_and(|(a,b)|a.nlink()==1 && super::same_object(&a,&b))
    }
    pub fn should_stop(&self)->bool {stopping() || !self.alive() || blocked(&self.paths) || paused(&self.paths)}
    pub fn register(&self)->io::Result<()>{
        // exec via /proc/self/exe can reset task comm to "exe". argv[0]
        // alone is not comm. Set the worker's canonical name only after
        // flock; current_owner still requires the PID and executable inode.
        // SAFETY: PR_SET_NAME copies this static, short NUL-terminated string.
        if unsafe {libc::prctl(libc::PR_SET_NAME,c"socfreqd".as_ptr(),0,0,0)} != 0 {
            return Err(io::Error::last_os_error());
        }
        handlers()
    }
    pub fn heartbeat(&mut self,now:i64)->io::Result<()> {
        if self.last_beat.is_none_or(|n|now<n || now-n>=60_000) {
            write_atomic(&self.paths.runtime,"heartbeat",format!("{}\n",now/1000).as_bytes())?;
            self.last_beat=Some(now);
        }
        Ok(())
    }
    pub fn publish(&self,status:&str)->io::Result<()> {
        if status.len()>8191 || status.as_bytes().contains(&0) || !self.alive(){return Err(fail("invalid status owner or size"));}
        write_atomic(&self.paths.runtime,"status",status.as_bytes())
    }
}
impl Drop for Owner {
    fn drop(&mut self){let _=self.lock.set_len(0);}
}

pub fn handback(engine:&mut Engine)->io::Result<Pending> {
    let until=std::time::Instant::now()+Duration::from_millis(3100);
    loop {
        let remaining=engine.handoff()?;
        if remaining.is_empty() || std::time::Instant::now()>=until || remaining.fault || remaining.walt || remaining.msm || remaining.mtk {return Ok(remaining);}
        std::thread::sleep(Duration::from_millis(100));
    }
}
fn old_state(p:&Paths)->bool {
    let run=p.data.join("run");
    ["threads.saved","gpu_boost.saved","ktune.saved","soc-walt.saved","gpu_mtk.saved","msm.owned.saved","msm.last","uclamp.saved","cpuset.saved","bigoffline.saved","govs.saved","nodes.saved"]
        .iter().any(|n|[run.join(n),p.runtime.join(n)].iter().any(|path|path.try_exists().unwrap_or(true)))
}
pub fn clean_shutdown(owner:&Owner,engine:&mut Engine)->io::Result<()> {
    if !owner.alive(){return Err(fail("lost singleton identity; retained recovery journal"));}
    let controls = crate::controls::Controls::recover(&owner.paths);
    let threads = crate::threads::Threads::default().release(&owner.paths);
    let remaining=handback(engine)?;
    controls?;
    threads?;
    if !remaining.is_empty() || old_state(&owner.paths){return Err(fail("unconfirmed old requests; retained for recovery"));}
    if !owner.alive(){return Err(fail("lost singleton identity"));}
    for path in [owner.paths.data.join("state"),owner.paths.status(),owner.paths.runtime.join("heartbeat"),owner.paths.runtime.join("eco.frame")] {
        if path.symlink_metadata().is_ok_and(|s|s.is_file()) {fs::remove_file(path)?;}
    }
    Ok(())
}
pub fn request_stop(paths:&Paths,uninstall:bool)->io::Result<()> {
    quiesce(paths,uninstall,false)
}
fn cooperative(err:&io::Error)->bool {
    matches!(err.raw_os_error(),Some(libc::ENOSYS | libc::ESRCH))
}
// Like R3, a logging failure must not prevent restoration. Keep a single
// checked append descriptor; never follow a link or open a FIFO for writing.
fn uninstall_log(data:&Path)->Option<File> {
    let path=data.join("socfreqd.log");
    let private=|m:&fs::Metadata| m.is_file() && m.nlink()==1;
    match path.symlink_metadata() {
        Ok(m) if !private(&m)=>return None,
        Err(e) if e.kind()!=io::ErrorKind::NotFound=>return None,
        _=>{}
    }
    let file=OpenOptions::new().append(true).create(true).mode(0o600)
        .custom_flags(libc::O_CLOEXEC|libc::O_NOFOLLOW|libc::O_NONBLOCK).open(path).ok()?;
    let m=file.metadata().ok()?;
    (private(&m) && m.uid()==data.metadata().ok()?.uid()).then_some(file)
}
fn log_cleanup(log:&mut Option<File>,message:std::fmt::Arguments<'_>) {
    let Some(f)=log else {return;};
    if let Some(t)=crate::service::local_time() {
        let line=format!("[{:04}/{:02}/{:02} {:02}:{:02}:{:02}] {message}\n",
            1900+t.tm_year,1+t.tm_mon,t.tm_mday,t.tm_hour,t.tm_min,t.tm_sec);
        let _=f.write_all(line.as_bytes());
    }
}
fn quiesce(paths:&Paths,uninstall:bool,restart:bool)->io::Result<()> {
    private(&paths.data)?;
    let pid=current_owner(paths).filter(|&n|n!=std::process::id() as i32);
    if !uninstall || (pid.is_some() && !blocked(paths)) {write_atomic(&paths.data,"pause",b"")?;}
    if let Some(n)=pid {
        if paths.root!=Path::new("/") {return Err(fail("fixture never signals a process"));}
        // Pin the process before the second identity check so PID reuse can
        // never signal a different application. No destructive fallback.
        use std::os::fd::{FromRawFd,OwnedFd};
        // SAFETY: pidfd_open takes scalar arguments; success returns a new fd.
        let fd=unsafe{libc::syscall(libc::SYS_pidfd_open,n,0)};
        if fd<0 {
            // Older Android kernels may not expose pidfd. The pause marker is
            // already durable; fall back to cooperative shutdown and keep the
            // same owner/lock verification below. Never fall back to kill(pid).
            let e=io::Error::last_os_error();
            if !cooperative(&e){return Err(e);}
        } else {
            // SAFETY: this PID fd was created above and has no other owner.
            let pidfd=unsafe{OwnedFd::from_raw_fd(fd as i32)};
            if current_owner(paths)==Some(n) {
                // SAFETY: pidfd names the verified same-executable process. A null
                // siginfo sends a normal TERM; no user memory is read or retained.
                let rc=unsafe{libc::syscall(libc::SYS_pidfd_send_signal,pidfd.as_raw_fd(),libc::SIGTERM,std::ptr::null::<libc::siginfo_t>(),0)};
                if rc!=0 {
                    let err=io::Error::last_os_error();
                    if !cooperative(&err){return Err(err);}
                }else if !uninstall && !restart {println!("sent SIGTERM to pid {n}");}
            }
        }
    }else if !uninstall && !restart {println!("not running");}
    let mut log=if uninstall {uninstall_log(&paths.data)} else {None};
    log_cleanup(&mut log,format_args!("卸载清理 pid={}",std::process::id()));
    let limit=std::time::Instant::now()+Duration::from_secs(5);
    let owner=loop {
        match Owner::acquire(paths){
            Ok(lock)=>break lock,
            Err(e) if e.kind()==io::ErrorKind::WouldBlock && std::time::Instant::now()<limit=>std::thread::sleep(Duration::from_millis(80)),
            Err(e)=>return Err(e),
        }
    };
    let mut engine=Engine::new(&paths.root)?;
    log_cleanup(&mut log,format_args!("停止，恢复启动前状态"));
    clean_shutdown(&owner,&mut engine)?;
    if uninstall {
        if paths.data.join("pause").is_file(){fs::remove_file(paths.data.join("pause"))?;}
        println!("cleaned");
    }else if !restart {println!("paused and stopped");}
    Ok(())
}

/// A restarted worker must hold the lock and publish its own status.
/// A failure leaves pause in place instead of relying on a second writer.
pub fn restart(p:&Paths)->io::Result<()> {
    use std::process::{Command,Stdio};
    use std::os::unix::process::CommandExt;
    if p.root!=Path::new("/") || upgrade_pending(p) || blocked(p) {return Err(fail("restart unavailable"));}
    let exe=std::env::current_exe()?;
    let st=exe.symlink_metadata()?;
    if !st.is_file() || st.mode()&0o022!=0 || !super::same_object(&st,&fs::metadata("/proc/self/exe")?) {
        return Err(fail("unexpected executable"));
    }
    quiesce(p,false,true)?;
    if blocked(p) {return Err(fail("restart blocked"));}
    fs::remove_file(p.data.join("pause"))?;
    let attempt=||->io::Result<()> {
        let mut cmd=Command::new("/proc/self/exe");
        cmd.arg0(&exe).arg("start").env_clear().stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
        // SAFETY: only setsid between fork and exec. No shell, allocation or locks.
        unsafe {cmd.pre_exec(||if libc::setsid()<0 {Err(io::Error::last_os_error())}else{Ok(())});}
        let mut child=cmd.spawn()?;
        let end=std::time::Instant::now()+Duration::from_secs(8);
        loop {
            if child.try_wait()?.is_some() {return Err(fail("restart worker exited"));}
            let mark=format!("pid={}",child.id());
            if current_owner(p)==Some(child.id() as i32) && super::read_small(&p.status(),8192).is_ok_and(|s|s.split(|&b|b==b'\n').any(|v|v==mark.as_bytes())) {return Ok(());}
            if std::time::Instant::now()>=end {return Err(fail("restart not confirmed"));}
            std::thread::sleep(Duration::from_millis(80));
        }
    };
    if let Err(e)=attempt(){write_atomic(&p.data,"pause",b"")?;return Err(e);}
    println!("restart issued");Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    fn fixture(test:&str)->Paths{
        let p=Paths::at(&std::env::temp_dir().join(format!("sf-life-{test}-{}",std::process::id())));
        fs::create_dir(&p.root).unwrap();fs::create_dir_all(p.data.parent().unwrap()).unwrap();
        fs::create_dir_all(p.runtime.parent().unwrap()).unwrap();p
    }
    #[test]
    fn upgrade_ticket_cannot_start_a_second_owner() {
        let p=fixture("legacy-ticket");
        fs::create_dir_all(&p.module).unwrap();
        let ticket=p.module.join(".sfc-upgrade-boot");
        assert!(!upgrade_pending(&p));
        fs::write(&ticket,"boot").unwrap();
        assert!(upgrade_pending(&p));
        assert!(crate::service::run(&p).is_err() && !p.lock().exists());
        fs::remove_file(&ticket).unwrap();
        std::os::unix::fs::symlink("missing",&ticket).unwrap();
        assert!(upgrade_pending(&p));
        fs::remove_dir_all(&p.root).unwrap();
    }
    #[test]
    fn pidfd_error_policy(){
        for code in 1..=255 {
            let result=cooperative(&io::Error::from_raw_os_error(code));
            assert_eq!(result,code==libc::ESRCH || code==libc::ENOSYS);
        }
    }
    #[test]
    fn same_inode_lock_heartbeat_and_bounded_status(){
        let p=fixture("pid");let mut a=Owner::acquire(&p).unwrap();let first=p.lock().metadata().unwrap();
        assert!(a.alive() && Owner::acquire(&p).is_err());a.heartbeat(9000).unwrap();a.heartbeat(15000).unwrap();
        assert_eq!(fs::read(p.data.join("run/heartbeat")).unwrap(),b"9\n");
        a.publish("state=normal\n").unwrap();assert!(a.publish(&"x".repeat(8192)).is_err());
        assert_eq!(fs::read(p.data.join("run/status")).unwrap(),b"state=normal\n");
        assert!(write_atomic(&p.data,"../escape",b"bad").is_err());
        drop(a);let b=Owner::acquire(&p).unwrap();assert!(super::super::same_object(&first,&p.lock().metadata().unwrap()));
        fs::write(p.data.join("pause"),"").unwrap();assert!(b.should_stop());drop(b);
        fs::remove_dir_all(&p.root).unwrap();
    }
    #[test]
    fn uninstall_appends_audit_without_following_links() {
        let p=fixture("uninstall");
        request_stop(&p,false).unwrap();
        let log=p.data.join("socfreqd.log");
        assert!(paused(&p) && !log.exists());
        fs::write(&log,"previous\n").unwrap();
        request_stop(&p,true).unwrap();
        let text=fs::read_to_string(&log).unwrap();
        let lines:Vec<_>=text.lines().collect();
        assert_eq!(lines.len(),3);
        assert_eq!(lines[0],"previous");
        assert!(lines[1].ends_with(&format!("] 卸载清理 pid={}",std::process::id())));
        assert!(lines[2].ends_with("] 停止，恢复启动前状态"));
        assert!(!paused(&p) && fs::read(p.lock()).unwrap().is_empty());
        fs::remove_file(&log).unwrap();
        fs::write(p.config(),"keep").unwrap();
        std::os::unix::fs::symlink(p.config(),log).unwrap();
        request_stop(&p,true).unwrap();
        assert_eq!(fs::read(p.config()).unwrap(),b"keep");
        fs::remove_dir_all(p.root).unwrap();
    }
    #[test]
    fn fail_closed_on_unresolved_prior_journal(){
        let p=fixture("recover");let owner=Owner::acquire(&p).unwrap();let mut engine=Engine::new(&p.root).unwrap();
        fs::write(p.runtime.join("soc-walt.saved"),b"unknown").unwrap();
        assert!(clean_shutdown(&owner,&mut engine).is_err());assert!(p.runtime.join("soc-walt.saved").is_file());
        drop(owner);fs::remove_dir_all(&p.root).unwrap();
    }
}
