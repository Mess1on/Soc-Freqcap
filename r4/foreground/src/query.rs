// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0
//! A query must finish successfully, including EOF. Never accept a prefix
//! from a hung service or retain unrelated fields from a service dump.
use crate::root::Root;
use std::io::{self, Read};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Instant;

// Stage-B cost accounting for the out-of-process queries. Four fixed slots,
// three monotone counters each: 96 bytes, no allocation, no lock, no thread,
// no extra wakeup (one monotonic clock read per query, the same clock the
// deadlines already use) and no package name or per-call record. Slot order is
// the published `query_costs()` order: Window, Input, Power, other (AppOps).
// A "call" is one guarded attempt; a query that is refused before spawning
// (service busy, previous child still unreaped) or that ends in an error,
// timeout, kill or failed EOF still counts as one failed attempt, so
// failures <= calls always holds.
const SLOTS: usize = 4;
static CALLS: [AtomicU64; SLOTS] = [AtomicU64::new(0), AtomicU64::new(0), AtomicU64::new(0), AtomicU64::new(0)];
static FAILED: [AtomicU64; SLOTS] = [AtomicU64::new(0), AtomicU64::new(0), AtomicU64::new(0), AtomicU64::new(0)];
static NANOS: [AtomicU64; SLOTS] = [AtomicU64::new(0), AtomicU64::new(0), AtomicU64::new(0), AtomicU64::new(0)];

/// Totals per slot as (calls, failures including timeouts, elapsed ms).
/// Reading is lock-free and consumes nothing; the snapshot is monotone but not
/// transactional, except that failures never exceed calls.
pub(crate) fn costs() -> [(u64, u64, u64); SLOTS] {
    let mut out = [(0, 0, 0); SLOTS];
    for (slot, row) in out.iter_mut().enumerate() {
        // FAILED is released after CALLS of the same attempt, so reading it
        // first with acquire ordering keeps the pair consistent.
        let failed = FAILED[slot].load(Ordering::Acquire);
        let calls = CALLS[slot].load(Ordering::Acquire);
        *row = (calls, failed, NANOS[slot].load(Ordering::Relaxed) / 1_000_000);
    }
    out
}

fn accept_all(_: &[u8]) -> bool { true }

// Byte-level prefilter for `dumpsys window displays`, which is by far the
// largest reply. A line is only UTF-8 validated, trimmed and decoded when it
// can change the parser state or be a service failure. Blank lines are inert
// for the window parser (unlike the input parser), so they are skipped too.
// Leading ASCII whitespace is stripped the same way `str::trim` would for the
// ASCII prefixes; a line starting with non-ASCII whitespace or bytes always
// falls through to the original decode/trim path, keeping the old semantics
// for Unicode whitespace exactly. NUL and size limits are checked before this
// filter runs, so they still apply to every line.
fn relevant_window(bytes: &[u8]) -> bool {
    let mut s = bytes;
    while let Some((&b, rest)) = s.split_first() {
        if matches!(b, b' ' | b'\t' | b'\r' | b'\n' | 0x0b | 0x0c) { s = rest; } else { break; }
    }
    let Some(&first) = s.first() else { return false };
    if first >= 0x80 { return true; }
    if !matches!(first,b'D'|b'*'|b'm'|b't'|b'P'){return false;}
    const PREFIXES: [&[u8]; 12] = [
        b"Display: mDisplayId=", b"Display #", b"* Task{", b"mCurrentFocus=",
        b"mFocusedApp=", b"mResumedActivity:", b"mResumedActivity=",
        b"topResumedActivity=", b"topResumedActivity:", b"mTopFullscreenOpaqueWindowState=", b"mIsImeShowing=", b"mImeShowing=",
    ];
    PREFIXES.iter().any(|p| s.starts_with(p))
        // Failure markers must still reach the shared line checker.
        || s.starts_with(b"Permission Denial:") || s.starts_with(b"***")
}

#[derive(Clone, Copy)]
pub(crate) enum Query { TrialWindow, Window, Input, Power, WeChatCamera, AlipayCamera }

// A pipe signals data, EOF and HUP without timer polling. There is no
// cancellation callback to run for a Window/Input query. Retain 8 ms polls
// for live power vetoes and waitpid fallback when a pidfd is unavailable.
#[cfg(any(test,target_os="android"))]
fn poll_ms(query:Query,eof:bool,pidfd:bool,left:std::time::Duration)->i32 {
    let cap=if matches!(query,Query::Window|Query::Input) && (!eof || pidfd){1000}else{8};
    left.as_nanos().div_ceil(1_000_000).min(cap) as i32
}

impl Query {
    fn slot(self) -> usize {
        match self {
            Self::Window | Self::TrialWindow => 0,
            Self::Input => 1,
            Self::Power => 2,
            Self::WeChatCamera | Self::AlipayCamera => 3,
        }
    }

    pub fn run(self, root: &Root, line: impl FnMut(&str)) -> bool { self.guarded(root, line, || true) }

    pub fn guarded(self, root: &Root, line: impl FnMut(&str), keep: impl Fn() -> bool) -> bool {
        let slot = self.slot();
        let started = Instant::now();
        let ok = self.attempt(root, line, keep);
        let elapsed = started.elapsed();
        CALLS[slot].fetch_add(1, Ordering::Relaxed);
        if !ok { FAILED[slot].fetch_add(1, Ordering::Release); }
        // Saturating on the astronomically unlikely u64 nanosecond overflow.
        NANOS[slot].fetch_add(u64::try_from(elapsed.as_nanos()).unwrap_or(u64::MAX), Ordering::Relaxed);
        ok
    }

    fn attempt(self, root: &Root, line: impl FnMut(&str), keep: impl Fn() -> bool) -> bool {
        let relevant: fn(&[u8]) -> bool = if matches!(self, Self::Window|Self::TrialWindow) { relevant_window } else { accept_all };
        let mut feed = Feed { line, partial: Vec::new(), remaining: 2 * 1024 * 1024, relevant };
        #[cfg(all(target_os = "android", not(test)))]
        if root.live { return self.android(&mut feed, keep); }
        let fixture = match self {
            Self::Window | Self::TrialWindow => "dev/soc_freqcap/dumpsys_window",
            Self::Input => "dev/soc_freqcap/dumpsys_input",
            Self::Power => "dev/soc_freqcap/dumpsys_power",
            Self::WeChatCamera => "dev/soc_freqcap/camera_wx",
            Self::AlipayCamera => "dev/soc_freqcap/camera_ali",
        };
        let Ok(mut file) = root.file(fixture) else { return false };
        loop {
            if !keep() { return false; }
            match feed.read(&mut file) {
                Ok(true) => return true,
                Ok(false) => (),
                Err(_) => return false,
            }
        }
    }

    #[cfg(all(target_os = "android", not(test)))]
    fn android(self, feed: &mut Feed<impl FnMut(&str)>, keep: impl Fn() -> bool) -> bool {
        use std::os::fd::{AsRawFd,FromRawFd,OwnedFd};
        use std::os::unix::process::CommandExt;
        use std::process::{Child, Command, Stdio};
        use std::sync::Mutex;
        use std::time::Duration;
        static REAP: Mutex<Option<Child>> = Mutex::new(None);
        let Ok(mut pending) = REAP.try_lock() else { return false };
        if let Some(prior) = pending.as_mut() {
            if !matches!(prior.try_wait(), Ok(Some(_))) { return false; }
            *pending = None;
        }
        let (args, secs): (&[&str], _) = match self {
            Self::Window | Self::TrialWindow => (&["-t", "1", "window", "displays"], 1),
            Self::Input => (&["-t", "1", "input"], 1),
            Self::Power => (&["-t", "2", "power"], 2),
            Self::WeChatCamera => (&["appops", "get", "--user", "current", "com.tencent.mm", "CAMERA"], 1),
            Self::AlipayCamera => (&["appops", "get", "--user", "current", "com.eg.android.AlipayGphone", "CAMERA"], 1),
        };
        let deadline = Instant::now() + if matches!(self,Self::TrialWindow){Duration::from_millis(70)}else{Duration::from_secs(secs)};
        let mut command = Command::new(if matches!(self, Self::WeChatCamera | Self::AlipayCamera) { "/system/bin/cmd" } else { "/system/bin/dumpsys" });
        command.args(args).env_clear().stdin(Stdio::null()).stderr(Stdio::null()).stdout(Stdio::piped());
        let owner = std::process::id();
        unsafe {
            command.pre_exec(move || {
                if libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGKILL, 0, 0, 0) != 0 || libc::getppid() as u32 != owner {
                    return Err(io::Error::from_raw_os_error(libc::ESRCH));
                }
                Ok(())
            });
        }
        let Ok(mut child) = command.spawn() else { return false };
        let result = (|| -> io::Result<bool> {
            let mut out = child.stdout.take().ok_or(io::ErrorKind::BrokenPipe)?;
            let fd = out.as_raw_fd();
            if unsafe { libc::fcntl(fd, libc::F_SETFL, libc::O_NONBLOCK) } < 0 { return Err(io::Error::last_os_error()); }
            // Only open a pidfd if stdout has closed but the child has not
            // yet exited. Older kernels retain the bounded polling fallback.
            let mut exit_fd=None;
            let mut tried=false;
            let mut eof = false;
            while Instant::now() < deadline {
                if !keep() { return Err(io::ErrorKind::Interrupted.into()); }
                if eof {
                    if let Some(status) = child.try_wait()? { return Ok(status.success()); }
                    if !tried {
                        tried=true;
                        // SAFETY: this unreaped child is still ours. The syscall
                        // takes two scalars and returns a new fd on success.
                        let raw=unsafe{libc::syscall(libc::SYS_pidfd_open,child.id() as i32,0)};
                        if raw>=0 {exit_fd=Some(unsafe{OwnedFd::from_raw_fd(raw as i32)});}
                    }
                } else {
                    match feed.read(&mut out) {
                        Ok(done) => { eof = done; continue; }
                        Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                        Err(e) if e.kind() == io::ErrorKind::WouldBlock => (),
                        Err(e) => return Err(e),
                    }
                }
                let mut p = libc::pollfd { fd: if eof { exit_fd.as_ref().map_or(-1,AsRawFd::as_raw_fd) } else { fd }, events: libc::POLLIN, revents: 0 };
                // Round up: truncating a sub-millisecond remainder to 0 would
                // make poll return immediately and busy-spin until the deadline.
                let ms=poll_ms(self,eof,exit_fd.is_some(),deadline.saturating_duration_since(Instant::now()));
                if ms==0 {break;}
                let ready=unsafe { libc::poll(&mut p, 1, ms) };
                if eof && ready>0 {exit_fd=None;}
                if ready < 0 {
                    let err = io::Error::last_os_error();
                    if err.kind() != io::ErrorKind::Interrupted { return Err(err); }
                }
            }
            Err(io::ErrorKind::TimedOut.into())
        })();
        if let Ok(success) = result { return child.wait().is_ok() && success; }
        let _ = child.kill();
        let cleanup = Instant::now() + Duration::from_millis(40);
        while Instant::now() < cleanup {
            if matches!(child.try_wait(), Ok(Some(_))) { return false; }
            std::thread::sleep(Duration::from_millis(1));
        }
        *pending = Some(child);
        false
    }
}

// Search only the initialized part of a bounded read. No retained pointers.
fn newline(bytes:&[u8])->usize {
    // SAFETY: the slice is valid for its length; memchr returns null or a
    // pointer into that very slice, and no output pointer leaves this call.
    let hit=unsafe{libc::memchr(bytes.as_ptr().cast(), i32::from(b'\n'), bytes.len())};
    if hit.is_null(){bytes.len()}else{hit as usize - bytes.as_ptr() as usize + 1}
}

struct Feed<F> { line: F, partial: Vec<u8>, remaining: usize, relevant: fn(&[u8]) -> bool }
impl<F: FnMut(&str)> Feed<F> {
    fn read(&mut self, stream: &mut impl Read) -> io::Result<bool> {
        let mut buf = [0; 8192];
        let n = stream.read(&mut buf)?;
        self.remaining = self.remaining.checked_sub(n).ok_or(io::ErrorKind::InvalidData)?;
        let mut data=&buf[..n];
        if data.contains(&0) {return Err(io::ErrorKind::InvalidData.into());}
        while !data.is_empty() {
            let (bytes, rest)=data.split_at(newline(data));
            data=rest;
            if self.partial.len() + bytes.len() > 16384 { return Err(io::ErrorKind::InvalidData.into()); }
            if self.partial.is_empty() && bytes.ends_with(b"\n") {
                Self::line(&mut self.line,bytes,self.relevant)?;
            } else {
                self.partial.extend_from_slice(bytes);
                if bytes.ends_with(b"\n") { self.emit()?; }
            }
        }
        if n == 0 && !self.partial.is_empty() { self.emit()?; }
        Ok(n == 0)
    }
    fn emit(&mut self) -> io::Result<()> {
        Self::line(&mut self.line,&self.partial,self.relevant)?;
        self.partial.clear();
        Ok(())
    }
    fn line(accept: &mut F, bytes: &[u8], relevant: fn(&[u8]) -> bool) -> io::Result<()> {
        if !relevant(bytes) { return Ok(()); }
        // A corrupt relevant record must not silently preserve a previous
        // focus or defeat a power veto. Fail the entire source, not one row.
        {
            let line=std::str::from_utf8(bytes).map_err(|_|io::ErrorKind::InvalidData)?.trim();
            if line.starts_with("Permission Denial:") || (line.starts_with("***") && line.contains("DUMP TIMEOUT")) {
                return Err(io::ErrorKind::InvalidData.into());
            }
            accept(line);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn pipe_waits_follow_readiness_without_weakening_power_or_exit_checks() {
        use std::time::Duration as D;
        for q in [Query::Window,Query::Input] {
            assert_eq!(poll_ms(q,false,false,D::from_millis(961)),961);
            assert_eq!(poll_ms(q,true,true,D::from_millis(57)),57);
            assert_eq!(poll_ms(q,true,false,D::from_millis(57)),8);
            assert_eq!(poll_ms(q,false,false,D::from_nanos(1)),1);
            assert_eq!(poll_ms(q,false,false,D::ZERO),0);
        }
        assert_eq!(poll_ms(Query::Power,false,false,D::from_millis(932)),8);
    }
    #[test]
    fn window_prefilter_keeps_authority_and_veto_records() {
        for text in ["   Display: mDisplayId=0", "  * Task{", "mCurrentFocus=null", "mFocusedApp=", "mResumedActivity:","topResumedActivity=", "mTopFullscreenOpaqueWindowState=", "\u{2003}mCurrentFocus=", "Display #1"] {
            assert!(relevant_window(text.as_bytes()));
        }
        assert!(!relevant_window(b"   mSomethingElse="));
        for text in ["Permission Denial: not allowed\n", "*** DUMP TIMEOUT ***\n", "ignored\0line\n"] {
            let mut feed=Feed{line:|_:&str|{},partial:Vec::new(),remaining:1024,relevant:relevant_window};
            assert!(feed.read(&mut text.as_bytes()).is_err());
        }
    }
    #[test]
    fn require_successful_eof_even_after_a_plausible_first_line() {
        let mut lines = Vec::new();
        let mut feed = Feed { line: |s: &str| lines.push(s.to_owned()), partial: Vec::new(), remaining:1024,relevant:accept_all};
        assert!(!feed.read(&mut b"mCurrentFo".as_slice()).unwrap());
        assert!(!feed.read(&mut b"cus=null\n".as_slice()).unwrap());
        assert!(feed.read(&mut b"*** SERVICE 'window' DUMP TIMEOUT (1000ms) ***\n".as_slice()).is_err());
        assert_eq!(lines, ["mCurrentFocus=null"]);
    }

    #[test]
    fn chunk_boundaries_do_not_lose_vetoes_or_accept_invalid_utf8() {
        for step in [1,3,64,8191,8192] {
            for tail in [b"mCurrentFocus=\xff\n".as_slice(),b"mCurrentFocus=\0\n",b"*** DUMP TIMEOUT ***\n"] {
                let mut row=vec![b'x';8189];row.push(b'\n');row.extend_from_slice(tail);
                let mut feed=Feed{line:|_:&str|{},partial:Vec::new(),remaining:32768,relevant:relevant_window};
                assert!(row.chunks(step).any(|mut buf|feed.read(&mut buf).is_err()));
            }
        }
    }
    #[test]
    fn whole_and_fragmented_lines_obey_identical_safety_limits() {
        for n in [1,2,7,64,8192] {
            let mut got=Vec::new();
            let mut feed=Feed{line:|s:&str|got.push(s.to_owned()),partial:Vec::new(),remaining:1024,relevant:accept_all};
            for mut chunk in b"  first  \nsecond\r\nlast".chunks(n){assert!(!feed.read(&mut chunk).unwrap());}
            assert!(feed.read(&mut &b""[..]).unwrap());assert_eq!(got,["first","second","last"]);
            let mut bad=Feed{line:|_:&str|{},partial:Vec::new(),remaining:1024,relevant:accept_all};
            assert!(b"one\nPermission Denial: no\n".chunks(n).any(|mut buf|bad.read(&mut buf).is_err()));
        }
    }
    #[test]
    fn costs_count_calls_failures_and_elapsed_per_slot() {
        let root = std::env::temp_dir().join(format!("r4-costs-{}", std::process::id()));
        let dir = root.join("dev/soc_freqcap");
        std::fs::create_dir_all(&dir).unwrap();
        let fs = Root::new(&root).unwrap();
        let base = costs();
        // Window: a complete reply is one successful call in slot 0.
        std::fs::write(dir.join("dumpsys_window"), "mCurrentFocus=Window{u0 com.test.app/.Main}\n").unwrap();
        let mut lines = 0;
        assert!(Query::Window.run(&fs, |_| lines += 1));
        assert_eq!(lines, 1);
        // Input: a missing reply is a failed call in slot 1, not a silent zero.
        assert!(!Query::Input.run(&fs, |_| {}));
        // Power: aborting through the caller's keep check is a failure.
        std::fs::write(dir.join("dumpsys_power"), "mWakefulness=Awake\n").unwrap();
        assert!(!Query::Power.guarded(&fs, |_| {}, || false));
        let after = costs();
        assert_eq!((after[0].0 - base[0].0, after[0].1 - base[0].1), (1, 0));
        assert_eq!((after[1].0 - base[1].0, after[1].1 - base[1].1), (1, 1));
        assert_eq!((after[2].0 - base[2].0, after[2].1 - base[2].1), (1, 1));
        // Both camera AppOps share the last slot, and neither touches the rest.
        std::fs::write(dir.join("camera_wx"), "CAMERA: foreground\n").unwrap();
        std::fs::write(dir.join("camera_ali"), "CAMERA: foreground\n").unwrap();
        assert!(Query::WeChatCamera.run(&fs, |_| {}) && Query::AlipayCamera.run(&fs, |_| {}));
        let late = costs();
        assert!(late[3].0 >= after[3].0 + 2);
        assert_eq!(late[..3], after[..3]);
        // Times are whole milliseconds and never decrease; reading consumes nothing.
        for (before, now) in base.iter().zip(late.iter()) {
            assert!(now.2 >= before.2);
            assert!(now.1 <= now.0, "failures exceed calls: {:?}", now);
        }
        assert_eq!(costs()[..3], late[..3]);
        std::fs::remove_dir_all(root).unwrap();
    }
}
