// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0
//! Fixed internal names only. A fixture never falls back to host paths, even
//! through a symlink. Android resolves sysfs class aliases only in real mode.
use std::ffi::CStr;
use std::fs::{self, File, Metadata, OpenOptions};
use std::io::{self, Read, Write};
use std::os::fd::{AsRawFd, FromRawFd};
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
use std::path::Path;

pub(crate) fn invalid() -> io::Error {
    io::ErrorKind::InvalidData.into()
}

pub(crate) fn now_ms() -> i64 {
    let mut t = libc::timespec { tv_sec: 0, tv_nsec: 0 };
    // SAFETY: t is a live writable timespec on both supported LP64 targets.
    if unsafe { libc::clock_gettime(libc::CLOCK_MONOTONIC, &mut t) } != 0 {
        return 0;
    }
    t.tv_sec * 1000 + t.tv_nsec / 1_000_000
}

pub(crate) fn decimal(text: &str) -> io::Result<i64> {
    if !text.bytes().all(|b| b.is_ascii_digit()) {
        return Err(invalid());
    }
    text.parse().map_err(|_| invalid())
}

/// Parse a Linux boot UUID (with or without hyphens) into 16 raw bytes.
/// Case is normalised; anything except 32 hex digits is invalid, never zero.
pub(crate) fn boot_id(text: &str) -> io::Result<[u8; 16]> {
    let mut out = [0u8; 16];
    let mut nibbles = 0usize;
    for b in text.bytes() {
        if b == b'-' {
            continue;
        }
        let v = match b {
            b'0'..=b'9' => b - b'0',
            b'a'..=b'f' => b - b'a' + 10,
            b'A'..=b'F' => b - b'A' + 10,
            _ => return Err(invalid()),
        };
        if nibbles >= 32 {
            return Err(invalid());
        }
        if nibbles & 1 == 0 {
            out[nibbles / 2] = v << 4;
        } else {
            out[nibbles / 2] |= v;
        }
        nibbles += 1;
    }
    if nibbles != 32 || out.iter().all(|&b| b == 0) {
        return Err(invalid());
    }
    Ok(out)
}

pub(crate) fn boot_hex(id: &[u8; 16]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut s = String::with_capacity(32);
    for b in id {
        s.push(HEX[(b >> 4) as usize] as char);
        s.push(HEX[(b & 15) as usize] as char);
    }
    s
}

pub(crate) fn optional<T>(r: io::Result<T>) -> io::Result<Option<T>> {
    match r {
        Ok(v) => Ok(Some(v)),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e),
    }
}

const EXTRA: i32 = libc::O_CLOEXEC | libc::O_NOFOLLOW | libc::O_NONBLOCK;
const DIRECTORY: i32 = libc::O_DIRECTORY; // O_RDONLY is zero on Linux/Android

fn name<'a>(s: &str, buf: &'a mut [u8; 256]) -> io::Result<&'a CStr> {
    if matches!(s, "" | "." | "..") || s.len() >= buf.len() || s.contains('/') {
        return Err(invalid());
    }
    buf[..s.len()].copy_from_slice(s.as_bytes());
    buf[s.len()] = 0;
    CStr::from_bytes_with_nul(&buf[..=s.len()]).map_err(|_| invalid())
}

pub(crate) fn open(dir: &File, leaf: &str, flags: i32) -> io::Result<File> {
    let mut buf = [0; 256];
    let leaf = name(leaf, &mut buf)?;
    // SAFETY: the one-component CStr and the directory fd are live;
    // mode applies only to newly created private journal files.
    let fd = unsafe { libc::openat(dir.as_raw_fd(), leaf.as_ptr(), flags | EXTRA, 0o600u32) };
    if fd < 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: a successful openat gives one new descriptor to this owner.
    Ok(unsafe { File::from_raw_fd(fd) })
}

pub(crate) fn read(file: &File, limit: usize) -> io::Result<String> {
    if !file.metadata()?.is_file() {
        return Err(invalid());
    }
    let mut data = String::with_capacity(if limit > 1_000_000 { 16_384 } else { limit.min(128) });
    file.take(limit as u64 + 1).read_to_string(&mut data)?;
    if data.len() > limit || data.contains('\0') {
        return Err(invalid());
    }
    Ok(data)
}

// Read through EOF or one overflow byte; never accept a truncated prefix.
fn number(file: &File) -> io::Result<i64> {
    if !file.metadata()?.is_file() { return Err(invalid()); }
    let mut file=file;
    let mut buf = [0; 64];
    let mut used = 0;
    while used < buf.len() {
        match file.read(&mut buf[used..]) {
            Ok(0) => return decimal(std::str::from_utf8(&buf[..used]).map_err(|_| invalid())?.trim_end()),
            Ok(n) => used += n,
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            Err(e) => return Err(e),
        }
    }
    Err(invalid())
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Id(pub u64, pub u64);

impl Id {
    pub fn of(m: &Metadata) -> Self {
        Self(m.dev(), m.ino())
    }

    pub fn known(self) -> bool {
        self.0 != 0 && self.1 != 0
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Node {
    pub id: Id,
    pub raw: i64,
    mode: u32,
    uid: u32,
    gid: u32,
}

impl Node {
    fn from(file: &File, raw: i64) -> io::Result<Self> {
        let m = file.metadata()?;
        if !m.is_file() || m.nlink() != 1 || !Id::of(&m).known() {
            return Err(invalid());
        }
        Ok(Self { id: Id::of(&m), raw, mode: m.mode(), uid: m.uid(), gid: m.gid() })
    }

    pub fn writable(self) -> bool {
        self.mode & 0o222 != 0
    }
}

/// Read-only view of one opened directory. Child names still go through
/// `open` and its single-component and O_NOFOLLOW checks. Never used to submit.
pub(crate) struct Reader(File);

impl Reader {
    pub(crate) fn identity(&self) -> io::Result<Id> {
        let id = Id::of(&self.0.metadata()?);
        if !id.known() { return Err(invalid()); }
        Ok(id)
    }

    // Enumerate the pinned directory, not an app-supplied path or an untrusted
    // mirror's symlink. Names are separately allowlisted before reopening.
    pub(crate) fn entry_names(&self, max: usize) -> io::Result<Vec<String>> {
        let path = format!("/proc/self/fd/{}", self.0.as_raw_fd());
        let mut names = Vec::new();
        for (i, entry) in fs::read_dir(path)?.enumerate() {
            if i >= max { return Err(invalid()); }
            if let Ok(name) = entry?.file_name().into_string() { names.push(name); }
        }
        names.sort_unstable();
        Ok(names)
    }

    pub fn child(&self, name: &str) -> io::Result<Self> {
        open(&self.0, name, DIRECTORY).map(Self)
    }

    pub fn text(&self, name: &str, limit: usize) -> io::Result<String> {
        read(&open(&self.0, name, libc::O_RDONLY)?, limit)
    }

    pub fn identified(&self,name:&str)->io::Result<(i64,Option<Node>)>{
        let f=open(&self.0,name,libc::O_RDONLY)?;
        let value=number(&f)?;
        Ok((value,Node::from(&f,value).ok()))
    }
    pub fn number(&self, name: &str) -> io::Result<i64> {
        number(&open(&self.0, name, libc::O_RDONLY)?)
    }
}

// Read-only acceleration for multi-component directories. Never cache a
// resolved pathname, a file descriptor or an authorization across probes.
// Keep every original leaf open (including all submission checks) intact.
#[cfg(any(target_os="linux",target_os="android"))]
fn pinned_dir(base:&File, path:&str) -> Option<io::Result<File>> {
    use std::sync::atomic::{AtomicU8, Ordering::Relaxed};
    static AVAILABLE:AtomicU8=AtomicU8::new(0);
    if !path.contains('/') || path.len()>=512 {return None;}
    match AVAILABLE.load(Relaxed) {
        2=>return None,
        0=>{
            // Do not probe an optional syscall inside a filtered process.
            // SAFETY: PR_GET_SECCOMP takes no pointer arguments.
            if unsafe{libc::prctl(libc::PR_GET_SECCOMP,0,0,0,0)}!=0 {
                AVAILABLE.store(2,Relaxed);return None;
            }
            AVAILABLE.store(1,Relaxed);
        }
        _=>{}
    }
    if path.split('/').any(|p| matches!(p,""|"."|"..") || p.len()>255) || path.as_bytes().contains(&0) {
        return Some(Err(invalid()));
    }
    let mut name=[0u8;512];name[..path.len()].copy_from_slice(path.as_bytes());
    // Linux open_how v0, RESOLVE_BENEATH | RESOLVE_NO_SYMLINKS. This also
    // rejects magic links. A missing node or a link is never a retry hint.
    let how=[(EXTRA|DIRECTORY) as u64,0,0x08|0x04];
    // SAFETY: base remains borrowed, the terminated path and three aligned
    // u64s outlive this call. Only a successfully opened fd changes owner.
    let fd=unsafe{libc::syscall(libc::SYS_openat2,base.as_raw_fd(),name.as_ptr(),how.as_ptr(),std::mem::size_of_val(&how))};
    if fd>=0 {
        // SAFETY: openat2 has returned a unique descriptor.
        return Some(Ok(unsafe{File::from_raw_fd(fd as i32)}));
    }
    let err=io::Error::last_os_error();
    if matches!(err.raw_os_error(), Some(libc::ENOSYS|libc::EINVAL|libc::E2BIG)) {
        AVAILABLE.store(2,Relaxed);return None;
    }
    Some(Err(err))
}

pub(crate) struct Root {
    base: File,
    live: bool,
}

impl Root {
    pub fn new(path: &Path) -> io::Result<Self> {
        if !path.is_absolute() || fs::canonicalize(path)? != path {
            return Err(invalid());
        }
        let base = OpenOptions::new().read(true).custom_flags(EXTRA | DIRECTORY).open(path)?;
        let live = path.as_os_str() == "/";
        if !live && path == Path::new("/") {
            return Err(invalid());
        }
        Ok(Self { base, live })
    }

    fn dir(&self, path: &str) -> io::Result<File> {
        let resolved;
        let absolute = if self.live && path.starts_with("/sys/class/") {
            resolved = fs::canonicalize(path)?;
            if !resolved.starts_with("/sys") || resolved.starts_with("/sys/devices/system/cpu")
                || resolved.starts_with("/sys/module/msm_performance") {
                return Err(invalid());
            }
            resolved.to_str().ok_or_else(invalid)?
        } else {
            path
        };
        let relative=absolute.strip_prefix('/').ok_or_else(invalid)?;
        #[cfg(any(target_os="android",target_os="linux"))]
        if let Some(dir)=pinned_dir(&self.base,relative) {return dir;}
        let mut parts = relative.split('/');
        let first = open(&self.base, parts.next().ok_or_else(invalid)?, DIRECTORY)?;
        parts.try_fold(first, |fd, part| open(&fd, part, DIRECTORY))
    }

    pub fn reader(&self, path: &str) -> io::Result<Reader> {
        self.dir(path).map(Reader)
    }

    fn file(&self, path: &str, flags: i32) -> io::Result<File> {
        let (parent, leaf) = path.rsplit_once('/').ok_or_else(invalid)?;
        open(&self.dir(parent)?, leaf, flags)
    }

    pub fn exists(&self, path: &str) -> io::Result<bool> {
        Ok(optional(self.file(path, libc::O_RDONLY))?.is_some())
    }

    pub fn text(&self, path: &str, limit: usize) -> io::Result<String> {
        read(&self.file(path, libc::O_RDONLY)?, limit)
    }

    pub fn number(&self, path: &str) -> io::Result<i64> {
        number(&self.file(path, libc::O_RDONLY)?)
    }

    pub fn is_live(&self) -> bool {
        self.live
    }

    /// `/proc/sys/kernel/random/boot_id`. Missing is reported separately
    /// so callers can fail closed on the live root and tolerate old fixtures.
    pub fn boot_id(&self) -> io::Result<Option<[u8; 16]>> {
        let Some(text) = optional(self.text("/proc/sys/kernel/random/boot_id", 64))? else {
            return Ok(None);
        };
        let text = text.trim_end_matches(['\r', '\n']);
        boot_id(text).map(Some)
    }

    pub fn node(&self, path: &str) -> io::Result<Node> {
        let f = self.file(path, libc::O_RDONLY)?;
        Node::from(&f, number(&f)?)
    }

    /// The caller has already journaled its intent. Never retry a short write.
    pub fn submit(
        &self, path: &str, expected: Node, value: i64,
        check: impl FnOnce() -> io::Result<()>,
    ) -> io::Result<()> {
        if !expected.writable() || value < 0 {
            return Err(invalid());
        }
        let mut fd = self.file(path, libc::O_WRONLY)?;
        let bytes = format!("{value}\n");
        check()?;
        if Node::from(&fd, expected.raw)? != expected || self.node(path)? != expected {
            return Err(invalid());
        }
        if fd.write(bytes.as_bytes())? != bytes.len() {
            return Err(io::ErrorKind::WriteZero.into());
        }
        // Regular fixtures aren't sysfs. Remove an old longer tail only after
        // a complete write. A failed trim must still take the readback path.
        if !self.live {
            let _ = fd.set_len(bytes.len() as u64);
        }
        Ok(())
    }

    pub fn runtime(&self, create: bool) -> io::Result<File> {
        fn subdir(parent: &File, leaf: &str, create: bool) -> io::Result<File> {
            if create {
                let mut buf = [0; 256];
                let child = name(leaf, &mut buf)?;
                // SAFETY: child is a validated component and parent stays open.
                if unsafe { libc::mkdirat(parent.as_raw_fd(), child.as_ptr(), 0o700) } != 0 {
                    let e = io::Error::last_os_error();
                    if e.kind() != io::ErrorKind::AlreadyExists {
                        return Err(e);
                    }
                }
            }
            open(parent, leaf, DIRECTORY)
        }
        let dev = subdir(&self.base, "dev", create && !self.live)?;
        let dir = subdir(&dev, "soc_freqcap", create)?;
        let meta = dir.metadata()?;
        // SAFETY: geteuid takes no arguments, has no preconditions.
        if meta.mode() & 0o022 != 0 || meta.uid() != unsafe { libc::geteuid() } {
            return Err(invalid());
        }
        Ok(dir)
    }
}

#[cfg(test)]
mod p10_checks {
    use super::*;
    #[test]
    fn no_directory_cache_or_link_fallback() -> io::Result<()> {
        use std::os::unix::fs::symlink;
        let temp=std::env::temp_dir().join(format!("sfc-dir-check-{}",std::process::id()));
        fs::create_dir(&temp)?;
        let t=temp.canonicalize()?;
        fs::create_dir_all(t.join("a/b/c"))?;
        fs::write(t.join("a/b/c/value"),"90")?;
        let r=Root::new(&t)?;
        assert_eq!(r.number("/a/b/c/value")?,90);
        for bad in ["/a/b/../b/c/value","/a//b/c/value","/a/./b/c/value","/a/b/c/val\0ue"] {
            assert!(r.number(bad).is_err());
        }
        fs::rename(t.join("a/b"),t.join("a/orig"))?;
        symlink("orig",t.join("a/b"))?;
        assert!(r.number("/a/b/c/value").is_err());
        fs::remove_file(t.join("a/b"))?;
        fs::create_dir_all(t.join("a/b/c"))?;
        fs::write(t.join("a/b/c/value"),"100")?;
        assert_eq!(r.number("/a/b/c/value")?,100);
        fs::remove_dir_all(&t)
    }
}
