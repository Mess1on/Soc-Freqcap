// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0
//! Fixed internal names only. A fixture never falls back to host paths, even
//! through a symlink. Android resolves sysfs class aliases only in real mode.
use std::ffi::CString;
use std::fs::{self, File, Metadata, OpenOptions};
use std::io::{self, Read, Write};
use std::os::fd::{AsRawFd, FromRawFd};
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
use std::path::Path;

pub(crate) fn invalid() -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, "unsafe or incomplete device state")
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

pub(crate) fn optional<T>(r: io::Result<T>) -> io::Result<Option<T>> {
    match r {
        Ok(v) => Ok(Some(v)),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e),
    }
}

const EXTRA: i32 = libc::O_CLOEXEC | libc::O_NOFOLLOW | libc::O_NONBLOCK;
const DIRECTORY: i32 = libc::O_DIRECTORY; // O_RDONLY is zero on Linux/Android

fn name(s: &str) -> io::Result<CString> {
    if matches!(s, "" | "." | "..") || s.contains('/') {
        return Err(invalid());
    }
    CString::new(s).map_err(|_| invalid())
}

pub(crate) fn open(dir: &File, leaf: &str, flags: i32) -> io::Result<File> {
    let leaf = name(leaf)?;
    // SAFETY: the one-component CString and the directory fd are live;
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
    let mut data = String::new();
    file.take(limit as u64 + 1).read_to_string(&mut data)?;
    if data.len() > limit || data.contains('\0') {
        return Err(invalid());
    }
    Ok(data)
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
    pub fn child(&self, name: &str) -> io::Result<Self> {
        open(&self.0, name, DIRECTORY).map(Self)
    }

    pub fn text(&self, name: &str, limit: usize) -> io::Result<String> {
        read(&open(&self.0, name, libc::O_RDONLY)?, limit)
    }

    pub fn number(&self, name: &str) -> io::Result<i64> {
        decimal(self.text(name, 63)?.trim_end())
    }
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
        let mut fd = self.base.try_clone()?;
        for component in absolute.strip_prefix('/').ok_or_else(invalid)?.split('/') {
            fd = open(&fd, component, DIRECTORY)?;
        }
        Ok(fd)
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
        decimal(self.text(path, 63)?.trim_end())
    }

    pub fn node(&self, path: &str) -> io::Result<Node> {
        let f = self.file(path, libc::O_RDONLY)?;
        Node::from(&f, decimal(read(&f, 63)?.trim_end())?)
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
                let child = name(leaf)?;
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
