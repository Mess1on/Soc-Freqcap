// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0
//! Optional veto for the already opted-in daily limiter only. A touch FD is
//! polled for readiness, NEVER read. No event, coordinates or keys are parsed.
use crate::{read_small, Paths};
use std::{
    fs::{File, OpenOptions},
    os::unix::{
        fs::{FileTypeExt, MetadataExt, OpenOptionsExt},
        io::AsRawFd,
    },
    path::Path,
};
#[derive(Default)]
pub(super) struct Contact {
    file: Option<File>,
    retry: i64,
    opened: i64,
    had_activity: bool,
    last: i64,
}
fn bits(path: &Path) -> Option<u64> {
    let raw = read_small(path, 80).ok()?;
    u64::from_str_radix(std::str::from_utf8(&raw).ok()?.trim(), 16).ok()
}
fn direct(root: &Path) -> bool {
    // Direct-touch device, multitouch position X/Y. A keyboard, pointer,
    // or a name that merely contains 'touch' is not sufficient evidence.
    bits(&root.join("properties")).is_some_and(|v| v & 3 == 2)
        && bits(&root.join("capabilities/abs")).is_some_and(|v| v & (3 << 53) == 3 << 53)
        && bits(&root.join("capabilities/ev")).is_some_and(|v| v & 8 != 0)
}
fn discover(root: &Path) -> Option<File> {
    if root == Path::new("/") && !cfg!(all(target_os = "android", not(test))) {
        return None;
    }
    let mut selected = None;
    let base = root.join("sys/class/input");
    for (n, e) in std::fs::read_dir(&base).ok()?.enumerate() {
        if n >= 256 {
            return None;
        }
        let entry = e.ok()?;
        let name = entry.file_name().into_string().ok()?;
        let Some(id) = name.strip_prefix("event") else {
            continue;
        };
        if id.is_empty() || id.len() > 3 || !id.bytes().all(|b| b.is_ascii_digit()) {
            continue;
        }
        let parent = entry.path().join("device").canonicalize().ok()?;
        if !parent.starts_with(root.join("sys/devices")) || !direct(&parent) {
            continue;
        }
        if selected.is_some() {
            return None;
        }
        let raw = read_small(&entry.path().join("dev"), 32).ok()?;
        let minor = std::str::from_utf8(&raw)
            .ok()?
            .trim()
            .strip_prefix("13:")?
            .parse::<u32>()
            .ok()?;
        let f = OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK | libc::O_CLOEXEC)
            .open(root.join("dev/input").join(&name))
            .ok()?;
        let m = f.metadata().ok()?;
        if !m.file_type().is_char_device()
            || libc::major(m.rdev() as _) as u32 != 13
            || libc::minor(m.rdev() as _) as u32 != minor
        {
            return None;
        }
        selected = Some(f);
    }
    selected
}
impl Contact {
    pub(super) fn fd(&self) -> Option<i32> {
        self.file.as_ref().map(AsRawFd::as_raw_fd)
    }
    pub(super) fn quiet(&self) -> bool {
        let Some(fd) = self.fd() else {
            return false;
        };
        let mut slot = libc::pollfd {
            fd,
            events: libc::POLLIN,
            revents: 0,
        };
        // SAFETY: one initialized poll slot, descriptor borrowed only here.
        self.had_activity && unsafe { libc::poll(&mut slot, 1, 0) } == 0
    }
    pub(super) fn recent_touch(&self,now:i64)->bool {
        self.had_activity && self.file.is_none() && self.retry==now.saturating_add(1200)
    }
    pub(super) fn reset(&mut self) {
        *self = Self::default();
    }
    pub(super) fn check(&mut self, p: &Paths, now: i64) -> bool {
        if now <= 0 || now < self.last {
            self.reset();
            return false;
        }
        self.last = now;
        if self.file.is_none() && now >= self.retry {
            self.file = discover(&p.root);
            self.opened = now;
            self.retry = now.saturating_add(60_000);
            if self.file.is_none() {
                self.had_activity = false;
            }
        }
        let Some(fd) = self.fd() else {
            return false;
        };
        let mut slot = libc::pollfd {
            fd,
            events: libc::POLLIN,
            revents: 0,
        };
        // SAFETY: this is a single initialized poll slot borrowing a live FD.
        let n = unsafe { libc::poll(&mut slot, 1, 0) };
        if n != 0 {
            self.had_activity = n == 1 && slot.revents == libc::POLLIN;
            self.retry = now.saturating_add(if self.had_activity { 1200 } else { 60_000 });
            self.file = None;
            return false;
        }
        self.had_activity && now - self.opened >= 1200
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn unavailable_or_ambiguous_source_never_means_idle() {
        let p = Paths::at(Path::new("/"));
        let mut c = Contact::default();
        assert!(!c.check(&p, 100));
        assert!(!c.check(&p, 4000));
        assert!(!c.check(&p, 99));
        assert!(c.fd().is_none());
    }
    #[test]
    fn readiness_revokes_without_consuming_input() {
        use std::{
            io::{Read, Write},
            os::unix::{io::OwnedFd, net::UnixStream},
        };
        let (a, mut b) = UnixStream::pair().unwrap();
        let mut verify = a.try_clone().unwrap();
        let mut c = Contact {
            file: Some(File::from(OwnedFd::from(a))),
            opened: 100,
            had_activity: true,
            ..Default::default()
        };
        let p = Paths::at(Path::new("/"));
        assert!(!c.check(&p, 1200));
        assert!(c.check(&p, 1400));
        b.write_all(b"a").unwrap();
        assert!(!c.check(&p, 1500));
        let mut v = [0];
        verify.read_exact(&mut v).unwrap();
        assert_eq!(&v, b"a");
        assert!(!c.check(&p, 2100));
    }
}
