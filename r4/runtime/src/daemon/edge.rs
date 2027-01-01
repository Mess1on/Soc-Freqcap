// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0
//! A verified app hint can be *revoked* promptly, never extended by silence.
//! Observe replacement of fg_acc in its parent, not wall-clock heartbeat
//! updates. Disabled without an existing hint and never needed for correctness.
use std::{
    fs::File,
    io::Read,
    os::fd::{AsRawFd, FromRawFd},
    path::Path,
};
#[derive(Default)]
pub(super) struct Edge {
    fd: Option<File>,
    retry: i64,
    last: i64,
}
impl Edge {
    pub(super) fn arm(&mut self, root: &Path, now: i64, enabled: bool) {
        if !enabled || now <= 0 || now < self.last {
            self.fd = None;
            self.retry = 0;
            self.last = now;
            return;
        }
        self.last = now;
        if !enabled
            || self.fd.is_some()
            || now < self.retry
            || root != Path::new("/")
            || !cfg!(all(target_os = "android", not(test)))
        {
            return;
        }
        self.retry = now.saturating_add(60_000);
        let Ok(dir) = std::fs::canonicalize("/data/user/0/com.mess1on.socfreqcap/files") else {
            return;
        };
        if ![
            "/data/data/com.mess1on.socfreqcap/files",
            "/data/user/0/com.mess1on.socfreqcap/files",
        ]
        .iter()
        .any(|p| dir == Path::new(p))
        {
            return;
        }
        use std::os::unix::fs::MetadataExt;
        let (Ok(d), Ok(m)) = (
            dir.symlink_metadata(),
            dir.join("fg_acc").symlink_metadata(),
        ) else {
            return;
        };
        if !d.is_dir()
            || d.uid() < 10000
            || !m.is_file()
            || m.uid() != d.uid()
            || m.nlink() != 1
            || m.mode() & 0o022 != 0
            || m.len() > 272
        {
            return;
        }
        let Ok(c) = std::ffi::CString::new(dir.as_os_str().as_encoded_bytes()) else {
            return;
        };
        // SAFETY: only kernel-provided descriptors are wrapped, once. The
        // directory C string remains live during the call and is not retained.
        let raw = unsafe { libc::inotify_init1(libc::IN_CLOEXEC | libc::IN_NONBLOCK) };
        if raw < 0 {
            return;
        }
        // SAFETY: raw was just returned successfully and has no other owner.
        let file = unsafe { File::from_raw_fd(raw) };
        let flags = libc::IN_MOVED_TO
            | libc::IN_MOVED_FROM
            | libc::IN_DELETE
            | libc::IN_MOVE_SELF
            | libc::IN_DELETE_SELF
            | libc::IN_ONLYDIR
            | libc::IN_DONT_FOLLOW;
        // SAFETY: raw is open and c is a live, NUL-terminated path.
        if unsafe { libc::inotify_add_watch(raw, c.as_ptr(), flags) } >= 0 {
            self.fd = Some(file);
        }
    }
    pub(super) fn fd(&self) -> i32 {
        self.fd.as_ref().map_or(-1, AsRawFd::as_raw_fd)
    }
    /// None: no event. Some(false): strictly unrelated directory event.
    /// Some(true): invalidate on a hint change or any watcher failure.
    pub(super) fn changed(&mut self, now: i64) -> Option<bool> {
        let file = self.fd.as_mut()?;
        let mut bytes = [0u8; 2048];
        match file.read(&mut bytes) {
            Ok(n) if n > 0 && n < bytes.len() => {
                if let Some(b) = relevant(&bytes[..n]) {
                    return Some(b);
                }
            }
            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => return None,
            _ => (),
        }
        self.fd = None;
        self.retry = now.saturating_add(60_000);
        Some(true)
    }
}
fn relevant(mut b: &[u8]) -> Option<bool> {
    if b.is_empty() {return None;}
    let mut hit = false;
    while !b.is_empty() {
        let mask = u32::from_ne_bytes(b.get(4..8)?.try_into().ok()?);
        if mask
            & (libc::IN_Q_OVERFLOW
                | libc::IN_IGNORED
                | libc::IN_MOVE_SELF
                | libc::IN_DELETE_SELF
                | libc::IN_UNMOUNT)
            != 0
        {
            return None;
        }
        let n = u32::from_ne_bytes(b.get(12..16)?.try_into().ok()?) as usize;
        let names = b.get(16..16usize.checked_add(n)?)?;
        let end = names.iter().position(|c| *c == 0)?;
        if end==0 || mask & (libc::IN_MOVED_TO|libc::IN_MOVED_FROM|libc::IN_DELETE)==0 {return None;}
        hit |= &names[..end] == b"fg_acc";
        b = &b[16 + n..];
    }
    Some(hit)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn replacement_and_overflow_only_invalidate() {
        let mut b = [0u8; 32];
        b[4..8].copy_from_slice(&libc::IN_MOVED_TO.to_ne_bytes());
        b[12..16].copy_from_slice(&16u32.to_ne_bytes());
        b[16..22].copy_from_slice(b"fg_acc");
        assert_eq!(relevant(&b), Some(true));
        b[21] = b'x';
        assert_eq!(relevant(&b), Some(false));
        let mut paired=b.to_vec(); b[21]=b'c';paired.extend_from_slice(&b);
        assert_eq!(relevant(&paired),Some(true));
        assert_eq!(relevant(&[]),None);
        b[4..8].copy_from_slice(&libc::IN_Q_OVERFLOW.to_ne_bytes());
        assert_eq!(relevant(&b), None);
        assert_eq!(relevant(&b[..5]), None);
    }
}
