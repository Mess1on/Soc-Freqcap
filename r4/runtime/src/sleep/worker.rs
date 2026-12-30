// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0
//! The only live Doze executor. The manager never supplies paths, samples,
//! timestamps or permission flags. A pid file by itself is not an identity.
use super::{
    model::*,
    platform::{self, boot, config, now, text, uptime, Android},
    probes::{PanelHistory, Probe},
    records::{Snapshot, Wakes},
};
use crate::{
    current_owner,
    lifecycle::{self, runtime_identity, write_atomic},
    read_small, same_object, Paths,
};
use std::{
    cell::{Cell, RefCell},
    ffi::CString,
    fs::{self, File, OpenOptions},
    io::{self, Read, Write},
    os::{
        fd::{AsRawFd, FromRawFd, OwnedFd},
        unix::{
            fs::{DirBuilderExt, FileTypeExt, MetadataExt, OpenOptionsExt},
            process::CommandExt,
        },
    },
    path::{Path, PathBuf},
    process::Command,
    time::Duration,
};

fn invalid() -> io::Error {
    io::ErrorKind::InvalidData.into()
}
fn birth(p: &Paths, pid: u32) -> Option<u64> {
    let s = text(&p.root.join(format!("proc/{pid}/stat")), 4096)?;
    let (head, rest) = s.rsplit_once(") ")?;
    if !head.starts_with(&format!("{pid} (")) || rest.starts_with(['Z', 'X']) {
        return None;
    }
    rest.split_ascii_whitespace()
        .nth(19)?
        .parse()
        .ok()
        .filter(|n| *n != 0)
}
fn pid_file(path: &Path) -> Option<u32> {
    let s = text(path, 32)?;
    let n = s.trim_end().parse().ok()?;
    (n > 1 && n <= i32::MAX as u32 && s == format!("{n}\n")).then_some(n)
}
fn old_shell(argv: &[u8]) -> bool {
    let mut args = argv.split(|&c| c == 0);
    matches!(args.next(), Some(b"sh" | b"/system/bin/sh"))
        && matches!(
            args.next(),
            Some(
                b"/data/adb/modules/soc_freqcap/scripts/deep_sleep.sh"
                    | b"/data/adb/ap/modules/soc_freqcap/scripts/deep_sleep.sh"
                    | b"/data/adb/ksu/modules/soc_freqcap/scripts/deep_sleep.sh"
            )
        )
        && args.next() == Some(&[][..])
        && args.next().is_none()
}
fn locked(p: &Paths, pid: u32, start: u64) -> bool {
    let lock = p.data.join("run/dsleep.lock.d");
    let Ok((_, ino)) = runtime_identity(&lock) else {
        return false;
    };
    if pid_file(&lock.join("pid")) != Some(pid) {
        return false;
    }
    let Some(owner) = text(&lock.join("owner"), 128) else {
        return false;
    };
    let Some((fd, tail)) = owner.split_once(' ') else {
        return false;
    };
    if fd.parse::<i32>().is_err() || tail != format!("{pid} {start}\n") {
        return false;
    }
    let proc = p.root.join(format!("proc/{pid}"));
    let Some(info) = text(&proc.join("fdinfo").join(fd), 8192) else {
        return false;
    };
    info.lines().any(|s|{
        let fields:Vec<_>=s.split_ascii_whitespace().collect();
        matches!(&fields[..],["lock:",_,"FLOCK","ADVISORY","WRITE",holder,obj,"0","EOF"]
            if holder.parse::<u32>()==Ok(pid) && obj.rsplit(':').next().and_then(|n|n.parse().ok())==Some(ino))
    })
}
pub(crate) fn identity(p: &Paths, pid: u32, start: u64) -> bool {
    if pid <= 1 || start == 0 || birth(p, pid) != Some(start) {
        return false;
    }
    let base = p.root.join(format!("proc/{pid}"));
    let Ok(cmd) = read_small(&base.join("cmdline"), 4096) else {
        return false;
    };
    if old_shell(&cmd) {
        return p.root != Path::new("/")
            || (pid_file(&p.data.join("run/dsleep.lock.d/pid")) == Some(pid)
                && fs::read_link(base.join("exe")).is_ok_and(|s| {
                    s == Path::new("/system/bin/sh") || s == Path::new("/system/bin/mksh")
                }));
    }
    cmd == b"sf-sleep\0sleep-worker\0"
        && text(&base.join("comm"), 32).as_deref() == Some("sf-sleep\n")
        && fs::metadata(base.join("exe"))
            .ok()
            .zip(fs::metadata(p.root.join("proc/self/exe")).ok())
            .is_some_and(|(a, b)| same_object(&a, &b))
        && locked(p, pid, start)
        && birth(p, pid) == Some(start)
}
fn owner(p: &Paths) -> Option<(u32, u64)> {
    let pid = pid_file(&p.data.join("run/dsleep.lock.d/pid"))?;
    let start = birth(p, pid)?;
    identity(p, pid, start).then_some((pid, start))
}
struct Lock {
    run: PathBuf,
    dir: PathBuf,
    file: File,
    pid: u32,
}
impl Lock {
    fn acquire(p: &Paths) -> io::Result<Self> {
        runtime_identity(&p.data)?;
        let run = p.data.join("run");
        runtime_identity(&run)?;
        let dir = run.join("dsleep.lock.d");
        let fresh = match fs::DirBuilder::new().mode(0o700).create(&dir) {
            Ok(()) => true,
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => false,
            Err(e) => return Err(e),
        };
        runtime_identity(&dir)?;
        let file = crate::open_read(&dir)?;
        // SAFETY: directory descriptor is held for the entire worker lifetime.
        if unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) } != 0 {
            return Err(io::Error::last_os_error());
        }
        if !same_object(&file.metadata()?, &dir.symlink_metadata()?) {
            return Err(invalid());
        }
        if !fresh
            && !dir.join("owner").exists()
            && dir
                .metadata()?
                .modified()?
                .elapsed()
                .unwrap_or_default()
                .as_secs()
                < 30
        {
            return Err(io::ErrorKind::WouldBlock.into());
        }
        for marker in [run.join("dsleep.pid"), dir.join("pid")] {
            if let Some(pid) = pid_file(&marker) {
                if birth(p, pid).is_some()
                    && read_small(&p.root.join(format!("proc/{pid}/cmdline")), 4096)
                        .map(|s| old_shell(&s) || s == b"sf-sleep\0sleep-worker\0")
                        .unwrap_or(true)
                {
                    return Err(io::ErrorKind::WouldBlock.into());
                }
            }
        }
        let pid = std::process::id();
        let start = birth(p, pid).ok_or_else(invalid)?;
        write_atomic(
            &dir,
            "owner",
            format!("{} {pid} {start}\n", file.as_raw_fd()).as_bytes(),
        )?;
        write_atomic(&dir, "pid", format!("{pid}\n").as_bytes())?;
        write_atomic(&run, "dsleep.pid", format!("{pid}\n").as_bytes())?;
        Ok(Self {
            run,
            dir,
            file,
            pid,
        })
    }
    fn valid(&self) -> bool {
        self.file
            .metadata()
            .ok()
            .zip(self.dir.symlink_metadata().ok())
            .is_some_and(|(a, b)| same_object(&a, &b))
            && pid_file(&self.dir.join("pid")) == Some(self.pid)
    }
}
impl Drop for Lock {
    fn drop(&mut self) {
        if !self.valid() {
            return;
        }
        for n in ["ds_idle", "ds_event.fifo", "dsleep.pid"] {
            let _ = fs::remove_file(self.run.join(n));
        }
        for n in ["pid", "owner"] {
            let _ = fs::remove_file(self.dir.join(n));
        }
        let _ = fs::remove_dir(&self.dir);
    }
}
fn stop(p: &Paths) -> io::Result<()> {
    if let Some((pid, start)) = owner(p) {
        // SAFETY: pin the verified worker, never signal a recycled numeric PID.
        let raw = unsafe { libc::syscall(libc::SYS_pidfd_open, pid, 0) };
        if raw >= 0 {
            // SAFETY: this descriptor is freshly created and uniquely owned.
            let fd = unsafe { OwnedFd::from_raw_fd(raw as i32) };
            if owner(p) == Some((pid, start)) {
                // SAFETY: null siginfo requests a normal cooperative TERM.
                if unsafe {
                    libc::syscall(
                        libc::SYS_pidfd_send_signal,
                        fd.as_raw_fd(),
                        libc::SIGTERM,
                        std::ptr::null::<libc::siginfo_t>(),
                        0,
                    )
                } != 0
                {
                    return Err(io::Error::last_os_error());
                }
            }
        } else {
            // Older kernels: wake an already disabled/paused worker. No kill(pid).
            let _ = super::notify(p);
        }
        for _ in 0..120 {
            if birth(p, pid) != Some(start) {
                break;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        if birth(p, pid) == Some(start) {
            return Err(io::ErrorKind::TimedOut.into());
        }
    }
    run(p, true)
}
fn fifo(run: &Path) -> io::Result<File> {
    let path = run.join("ds_event.fifo");
    if let Ok(st) = path.symlink_metadata() {
        if !st.file_type().is_fifo() {
            return Err(invalid());
        }
        fs::remove_file(&path)?;
    }
    let name = CString::new(path.as_os_str().as_encoded_bytes())?;
    // SAFETY: NUL-terminated path in a verified private directory.
    if unsafe { libc::mkfifo(name.as_ptr(), 0o600) } != 0 {
        return Err(io::Error::last_os_error());
    }
    let f = OpenOptions::new()
        .read(true)
        .write(true)
        .custom_flags(libc::O_CLOEXEC | libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(&path)?;
    if !f.metadata()?.file_type().is_fifo()
        || !same_object(&f.metadata()?, &path.symlink_metadata()?)
    {
        return Err(invalid());
    }
    Ok(f)
}
fn wait(w: Wake, pipe: &mut Option<File>) -> Event {
    let seconds = match w {
        Wake::Quit => return Event::Stop,
        Wake::Poll(t) | Wake::Fallback(t) | Wake::Events(t) => t,
    };
    if lifecycle::stopping() {
        return Event::Stop;
    }
    let mut item = libc::pollfd {
        fd: pipe.as_ref().map_or(-1, AsRawFd::as_raw_fd),
        events: libc::POLLIN,
        revents: 0,
    };
    // SAFETY: valid pollfd; poll on a negative descriptor is a timed wait.
    let n = unsafe { libc::poll(&mut item, 1, (seconds * 1000) as i32) };
    if lifecycle::stopping() {
        return Event::Stop;
    }
    if n == 0 {
        return Event::Timer;
    }
    let mut buf = [0u8; 128];
    if let Some(Ok(len)) = pipe.as_mut().map(|f| f.read(&mut buf)) {
        if len > 0 && !buf[..len].contains(&b'1') {
            return Event::Recheck;
        }
    }
    Event::Exit
}
fn apply(p: &Paths, actions: Vec<Action>, pipe: &mut Option<File>) -> io::Result<()> {
    let run = p.data.join("run");
    for a in actions {
        match a {
            Action::BeginEvents => *pipe = fifo(&run).ok(),
            Action::EndEvents => {
                *pipe = None;
                let _ = fs::remove_file(run.join("ds_event.fifo"));
            }
            Action::Retire => {
                match fs::remove_file(p.data.join("ds_snap.conf")) {
                    Err(e) if e.kind() != io::ErrorKind::NotFound => return Err(e),
                    _ => (),
                }
                crate::open_read(&p.data)?.sync_all()?;
            }
            Action::Missing(names) => {
                let _ = write_atomic(&run, "ds_white_miss", names.join(" ").as_bytes());
            }
            Action::SaveState(s) => write_atomic(&p.data, "ds_state", s.as_bytes())?,
            Action::SaveStats(s) => {
                let _ = write_atomic(&p.data, "ds_stats.conf", s.as_bytes());
            }
            Action::SaveWakes(s) => {
                let _ = write_atomic(&p.data, "ds_wakes.conf", s.as_bytes());
            }
            // Synchronous receipts, or legacy cleanup owned by the install/stop shim.
            _ => (),
        }
    }
    Ok(())
}
fn log(p: &Paths, m: &Model) {
    let path = p.data.join("dsleep.log");
    if path
        .symlink_metadata()
        .is_ok_and(|s| !s.is_file() || s.nlink() != 1)
    {
        return;
    }
    if path.metadata().is_ok_and(|s| s.len() > 262144) {
        if let Ok(bytes) = read_small(&path, 1048576) {
            let _ = write_atomic(
                &p.data,
                "dsleep.log",
                &bytes[bytes.len().saturating_sub(131072)..],
            );
        }
    }
    if let Ok(mut file) = OpenOptions::new()
        .append(true)
        .create(true)
        .mode(0o600)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path)
    {
        let _ = writeln!(
            file,
            "{} phase={} deep={} dsidle={} force={} alarm={} pending={}",
            now(),
            m.phase.label(),
            if m.idle { "IDLE" } else { "-" },
            u8::from(m.idle),
            u8::from(m.owned()),
            m.alarm.label(),
            u8::from(m.pending)
        );
    }
}
fn run(p: &Paths, recover_only: bool) -> io::Result<()> {
    let lock = Lock::acquire(p)?;
    let boot = boot(p).ok_or_else(invalid)?;
    let id = Identity {
        boot: &boot,
        pid: lock.pid,
        start: birth(p, lock.pid).ok_or_else(invalid)?,
        uptime: uptime(),
    };
    let history = RefCell::new(PanelHistory::default());
    let mut m = Model::default();
    m.wakes = Wakes::load(
        &text(&p.data.join("ds_wakes.conf"), 65536).unwrap_or_default(),
        &boot,
        now(),
    );
    let mut event = Event::Timer;
    let mut pipe = None;
    let snap = p.data.join("ds_snap.conf");
    let mut initial = true;
    let mut last = None;
    let mut clocks: Option<(u64, u64)> = None;
    loop {
        if !lock.valid() {
            return Err(invalid());
        }
        let (cfg, generation) = config(p).unwrap_or_default();
        let io = Android {
            p,
            id,
            generation,
            history: &history,
            fresh: Cell::new(false),
            checked: now(),
        };
        let wall = io.checked;
        let elapsed = uptime();
        // Wall-clock jumps must not skip the 20/60 second off-screen gates.
        if event != Event::Stop
            && clocks.is_some_and(|(w, u)| {
                wall < w || elapsed < u || (wall - w).abs_diff(elapsed - u) > 2
            })
        {
            event = Event::Exit;
            if !m.active {
                m.off = 0;
                m.checked = 0;
            }
        }
        clocks = Some((wall, elapsed));
        let mut sms = None;
        if initial {
            initial = false;
            io.clear();
            match snap.symlink_metadata() {
                Ok(st) => {
                    if !st.is_file()
                        || st.nlink() != 1
                        || st.uid() != p.data.metadata()?.uid()
                        || st.mode() & 0o022 != 0
                    {
                        return Err(invalid());
                    }
                    let raw = text(&snap, 262144)
                        .filter(|s| s.ends_with('\n'))
                        .ok_or_else(invalid)?;
                    let prior = Snapshot::parse(Probe::Complete(&raw)).ok_or_else(invalid)?;
                    let f = io.frame(&m, &cfg, Event::Stop, false, &mut sms);
                    apply(p, m.recover(&f, prior), &mut pipe)?;
                }
                Err(e) if e.kind() == io::ErrorKind::NotFound => (),
                Err(e) => return Err(e),
            }
            if recover_only {
                return if m.pending { Err(invalid()) } else { Ok(()) };
            }
        }
        if platform::blocked(p) || !cfg.enabled || current_owner(p).is_none() {
            event = Event::Stop;
        }
        if event != Event::Timer {
            history.borrow_mut().invalidate();
            io.clear();
        }
        let mut f = io.frame(&m, &cfg, event, pipe.is_some(), &mut sms);
        if platform::blocked(p) || current_owner(p).is_none() {
            f.event = Event::Stop;
        }
        let plan = m.advance(&f);
        if !m.idle && m.active {
            io.clear();
        }
        if let Err(e) = apply(p, plan.actions, &mut pipe) {
            let stop = io.frame(&m, &cfg, Event::Stop, false, &mut sms);
            let _ = apply(p, m.advance(&stop).actions, &mut pipe);
            return Err(e);
        }
        let key = (m.phase, m.idle, m.pending, m.alarm, m.owned());
        if last != Some(key) {
            log(p, &m);
            last = Some(key);
        }
        if plan.wake == Wake::Quit {
            return if m.pending { Err(invalid()) } else { Ok(()) };
        }
        event = if m.active && !io.still_dark() {
            Event::Exit
        } else {
            wait(m.wake(now(), pipe.is_some()), &mut pipe)
        };
    }
}
fn installed(p: &Paths) -> bool {
    p.root == Path::new("/")
        && !cfg!(test)
        && cfg!(target_os = "android")
        && fs::metadata("/proc/self/exe")
            .ok()
            .zip(p.module.join("socfreqd").symlink_metadata().ok())
            .is_some_and(|(a, b)| {
                b.is_file() && b.uid() == 0 && b.mode() & 0o022 == 0 && same_object(&a, &b)
            })
}
pub(crate) fn command(p: &Paths, cmd: &[u8]) -> i32 {
    if cmd == b"sleep-check" {
        return if platform::check(p).is_ok() { 0 } else { 1 };
    }
    if !installed(p) {
        return 2;
    }
    let result = match cmd {
        b"sleep-owner" => {
            if let Some((pid, _)) = owner(p) {
                println!("{pid}");
                return 0;
            }
            return 1;
        }
        b"sleep-recover" => run(p, true),
        b"sleep-stop" => stop(p),
        b"sleep-worker" if lifecycle::upgrade_pending(p) => return 1,
        b"sleep-worker" => {
            // pidof on Android may match argv[0] as well as comm. Never make
            // this auxiliary mode look like a second frequency writer.
            if std::env::args_os().next().as_deref() != Some(std::ffi::OsStr::new("sf-sleep")) {
                let e = Command::new(p.module.join("socfreqd"))
                    .arg0("sf-sleep")
                    .arg("sleep-worker")
                    .exec();
                eprintln!("sleep exec: {e}");
                return 1;
            }
            // SAFETY: static NUL terminated name, no pointers retained.
            if unsafe { libc::prctl(libc::PR_SET_NAME, c"sf-sleep".as_ptr(), 0, 0, 0) } != 0 {
                return 1;
            }
            lifecycle::handlers().and_then(|_| run(p, false))
        }
        _ => return 2,
    };
    match result {
        Ok(()) => 0,
        Err(e) => {
            eprintln!("sleep: {e}");
            1
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn lock_fifo_and_identity_are_not_pid_only() -> io::Result<()> {
        let root = std::env::temp_dir().join(format!(
            "sf-worker-{}-{}",
            std::process::id(),
            crate::mono_ms()
        ));
        fs::create_dir(&root)?;
        let p = Paths::at(&root);
        let run = p.data.join("run");
        fs::create_dir_all(&run)?;
        let pid = std::process::id();
        let proc = root.join(format!("proc/{pid}"));
        fs::create_dir_all(&proc)?;
        fs::write(
            proc.join("stat"),
            format!("{pid} (sf-sleep) S {}123 0\n", "0 ".repeat(18)),
        )?;
        fs::write(proc.join("cmdline"), b"sf-sleep\0sleep-worker\0")?;
        fs::write(proc.join("comm"), b"sf-sleep\n")?;
        fs::create_dir_all(root.join("proc/self"))?;
        fs::write(root.join("proc/self/exe"), b"fixture")?;
        fs::hard_link(root.join("proc/self/exe"), proc.join("exe"))?;
        let lock = Lock::acquire(&p)?;
        assert!(Lock::acquire(&p).is_err());
        assert!(!identity(&p, pid, 123));
        let fd = lock.file.as_raw_fd();
        fs::create_dir(proc.join("fdinfo"))?;
        fs::write(
            proc.join(format!("fdinfo/{fd}")),
            format!(
                "lock: 1: FLOCK ADVISORY WRITE {pid} fe:24:{} 0 EOF\n",
                lock.dir.metadata()?.ino()
            ),
        )?;
        assert!(identity(&p, pid, 123));
        assert!(!identity(&p, pid, 124));
        fs::write(
            proc.join("cmdline"),
            b"sh\0wrong\0/data/adb/modules/soc_freqcap/scripts/deep_sleep.sh\0",
        )?;
        assert!(!identity(&p, pid, 123));
        let mut pipe = Some(fifo(&run)?);
        super::super::notify(&p)?;
        assert_eq!(wait(Wake::Events(1), &mut pipe), Event::Exit);
        drop(lock);
        assert!(!run.join("dsleep.pid").exists());
        assert_eq!(command(&p, b"sleep-worker"), 2);
        fs::remove_dir_all(root)
    }
}
