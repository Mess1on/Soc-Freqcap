// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0
use super::Dump;
use std::io::{ErrorKind, Read};
use std::os::fd::AsRawFd;
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

pub(super) fn clock(id: libc::clockid_t) -> Option<i64> {
    let mut t = libc::timespec { tv_sec: 0, tv_nsec: 0 };
    // SAFETY: t points to writable storage of the expected ABI type.
    if unsafe { libc::clock_gettime(id, &mut t) } != 0 { return None; }
    i64::try_from(i128::from(t.tv_sec) * 1_000_000_000 + i128::from(t.tv_nsec)).ok()
}

// Own the child immediately after spawn. All early returns (including I/O
// errors after EOF) close the pipe and reap exactly this child, never a sibling.
struct Guard(Child);
impl Drop for Guard {
    fn drop(&mut self) {
        if !matches!(self.0.try_wait(), Ok(Some(_))) {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }
}

pub(super) fn run(cmd: Dump<'_>, limit: usize, deadline: Instant) -> Option<Vec<u8>> {
    let mut command = Command::new("/system/bin/dumpsys");
    match cmd {
        Dump::Thermal => command.arg("thermalservice"),
        Dump::Displays => command.args(["window", "displays"]),
        Dump::Visible => command.args(["window", "visible"]),
        Dump::List => command.args(["SurfaceFlinger", "--list"]),
        Dump::Latency(name) => command.args(["SurfaceFlinger", "--latency", name]),
    };
    command.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null());
    let now = Instant::now();
    if now >= deadline { return None; }
    let stop = deadline.min(now + Duration::from_millis(180));
    let mut child = Guard(command.spawn().ok()?);
    let mut pipe = child.0.stdout.take()?;
    let fd = pipe.as_raw_fd();
    // SAFETY: live child pipe descriptor owned here, valid fcntl operations.
    let flags = unsafe { libc::fcntl(fd, libc::F_GETFL) };
    if flags < 0 || unsafe { libc::fcntl(fd, libc::F_SETFL, flags | libc::O_NONBLOCK) } < 0 {
        return None;
    }
    let mut bytes = Vec::new();
    let mut chunk = [0_u8; 8192];
    loop {
        if Instant::now() >= stop { return None; }
        match pipe.read(&mut chunk) {
            Ok(0) => break,
            Ok(n) => {
                if bytes.len() + n >= limit - 1 { return None; }
                bytes.extend_from_slice(&chunk[..n]);
            }
            Err(err) if err.kind() == ErrorKind::Interrupted => continue,
            Err(err) if err.kind() == ErrorKind::WouldBlock => {
                let left = stop.checked_duration_since(Instant::now())?;
                let ms = left.as_millis().max(1) as i32;
                let mut pfd = libc::pollfd { fd, events: libc::POLLIN, revents: 0 };
                // SAFETY: a single pollfd, still borrowing the same open pipe.
                let n = unsafe { libc::poll(&mut pfd, 1, ms) };
                if n < 0 && std::io::Error::last_os_error().kind() != ErrorKind::Interrupted {
                    return None;
                }
                if n > 0 && pfd.revents & (libc::POLLIN | libc::POLLHUP) == 0 { return None; }
            }
            Err(_) => return None,
        }
    }
    drop(pipe);
    while Instant::now() < stop {
        if let Some(status) = child.0.try_wait().ok()? {
            return (status.success() && Instant::now() < stop).then_some(bytes);
        }
        std::thread::sleep(Duration::from_millis(1));
    }
    None
}
