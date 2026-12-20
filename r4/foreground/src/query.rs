// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0
//! A query must finish successfully, including EOF. Never accept a prefix
//! from a hung service or retain unrelated fields from a service dump.
use crate::root::Root;
use std::io::{self, Read};

#[derive(Clone, Copy)]
pub(crate) enum Query { Window, Input, Power, WeChatCamera, AlipayCamera }

impl Query {
    pub fn run(self, root: &Root, line: impl FnMut(&str)) -> bool {
        let mut feed = Feed { line, partial: Vec::new(), remaining: 2 * 1024 * 1024 };
        #[cfg(all(target_os = "android", not(test)))]
        if root.live { return self.android(&mut feed); }
        let fixture = match self {
            Self::Window => "dev/soc_freqcap/dumpsys_window",
            Self::Input => "dev/soc_freqcap/dumpsys_input",
            Self::Power => "dev/soc_freqcap/dumpsys_power",
            Self::WeChatCamera => "dev/soc_freqcap/camera_wx",
            Self::AlipayCamera => "dev/soc_freqcap/camera_ali",
        };
        let Ok(mut file) = root.file(fixture) else { return false };
        loop {
            match feed.read(&mut file) {
                Ok(true) => return true,
                Ok(false) => (),
                Err(_) => return false,
            }
        }
    }

    #[cfg(all(target_os = "android", not(test)))]
    fn android(self, feed: &mut Feed<impl FnMut(&str)>) -> bool {
        use std::os::fd::AsRawFd;
        use std::os::unix::process::CommandExt;
        use std::process::{Child, Command, Stdio};
        use std::sync::Mutex;
        use std::time::{Duration, Instant};

        // At most one command across observers. A process stuck in a kernel
        // wait after SIGKILL must not stall this thread, accumulate children
        // or be forgotten. Drain it before permitting any further spawns.
        static REAP: Mutex<Option<Child>> = Mutex::new(None);
        let Ok(mut pending) = REAP.try_lock() else { return false };
        if let Some(prior) = pending.as_mut() {
            if !matches!(prior.try_wait(), Ok(Some(_))) { return false; }
            *pending = None;
        }
        let (args, secs): (&[&str], _) = match self {
            Self::Window => (&["-t", "1", "window", "displays"], 1),
            Self::Input => (&["-t", "1", "input"], 1),
            Self::Power => (&["-t", "2", "power"], 2),
            Self::WeChatCamera => (&["appops", "get", "--user", "current", "com.tencent.mm", "CAMERA"], 1),
            Self::AlipayCamera => (&["appops", "get", "--user", "current", "com.eg.android.AlipayGphone", "CAMERA"], 1),
        };
        let deadline = Instant::now() + Duration::from_secs(secs);
        let mut command = Command::new(if matches!(self, Self::WeChatCamera | Self::AlipayCamera) {
            "/system/bin/cmd"
        } else { "/system/bin/dumpsys" });
        command.args(args).env_clear().stdin(Stdio::null()).stderr(Stdio::null())
            .stdout(Stdio::piped());
        let owner = std::process::id();
        // SAFETY: only async-signal-safe syscalls between fork and exec, no
        // allocations or shared locks. Close the parent-death race as well.
        unsafe {
            command.pre_exec(move || {
                if libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGKILL, 0, 0, 0) != 0
                    || libc::getppid() as u32 != owner
                {
                    return Err(io::Error::from_raw_os_error(libc::ESRCH));
                }
                Ok(())
            });
        }
        let Ok(mut child) = command.spawn() else { return false };
        let result = (|| -> io::Result<bool> {
            let mut out = child.stdout.take().ok_or(io::ErrorKind::BrokenPipe)?;
            let fd = out.as_raw_fd();
            // SAFETY: fd belongs to our private readable pipe until out drops.
            if unsafe { libc::fcntl(fd, libc::F_SETFL, libc::O_NONBLOCK) } < 0 {
                return Err(io::Error::last_os_error());
            }
            let mut eof = false;
            while Instant::now() < deadline {
                if eof {
                    if let Some(status) = child.try_wait()? { return Ok(status.success()); }
                } else {
                    match feed.read(&mut out) {
                        Ok(done) => { eof = done; continue; }
                        Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                        Err(e) if e.kind() == io::ErrorKind::WouldBlock => (),
                        Err(e) => return Err(e),
                    }
                }
                let mut p = libc::pollfd { fd: if eof { -1 } else { fd }, events: libc::POLLIN, revents: 0 };
                let ms = deadline.saturating_duration_since(Instant::now()).as_millis().min(8);
                // SAFETY: p is initialized and live for the bounded poll.
                if unsafe { libc::poll(&mut p, 1, ms as i32) } < 0 {
                    let err = io::Error::last_os_error();
                    if err.kind() != io::ErrorKind::Interrupted { return Err(err); }
                }
            }
            Err(io::ErrorKind::TimedOut.into())
        })();
        if let Ok(success) = result {
            // try_wait already observed termination; wait returns the cached status.
            return child.wait().is_ok() && success;
        }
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

struct Feed<F> {
    line: F,
    partial: Vec<u8>,
    remaining: usize,
}

impl<F: FnMut(&str)> Feed<F> {
    fn read(&mut self, stream: &mut impl Read) -> io::Result<bool> {
        let mut buf = [0; 8192];
        let n = stream.read(&mut buf)?;
        self.remaining = self.remaining.checked_sub(n).ok_or(io::ErrorKind::InvalidData)?;
        for bytes in buf[..n].split_inclusive(|&b| b == b'\n') {
            if self.partial.len() + bytes.len() > 16384 || bytes.contains(&0) {
                return Err(io::ErrorKind::InvalidData.into());
            }
            self.partial.extend_from_slice(bytes);
            if bytes.ends_with(b"\n") { self.emit()?; }
        }
        if n == 0 && !self.partial.is_empty() { self.emit()?; }
        Ok(n == 0)
    }

    fn emit(&mut self) -> io::Result<()> {
        if let Ok(s) = std::str::from_utf8(&self.partial) {
            let line = s.trim();
            if line.starts_with("Permission Denial:")
                || (line.starts_with("***") && line.contains("DUMP TIMEOUT"))
            {
                return Err(io::ErrorKind::InvalidData.into());
            }
            (self.line)(line);
        }
        self.partial.clear();
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn require_successful_eof_even_after_a_plausible_first_line() {
        let mut lines = Vec::new();
        let mut feed = Feed {
            line: |s: &str| lines.push(s.to_owned()),
            partial: Vec::new(),
            remaining: 1024,
        };
        assert!(!feed.read(&mut b"mCurrentFo".as_slice()).unwrap());
        assert!(!feed.read(&mut b"cus=null\n".as_slice()).unwrap());
        assert!(feed.read(&mut b"*** SERVICE 'window' DUMP TIMEOUT (1000ms) ***\n".as_slice()).is_err());
        assert_eq!(lines, ["mCurrentFocus=null"]);
    }
}
