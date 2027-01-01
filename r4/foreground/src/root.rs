// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0
//! Resolve a component at a time. In particular, a fixture cannot redirect a
//! missing file, even an intermediate directory, into the host's proc or sys.
use std::ffi::{CStr, OsStr};
use std::fs::{File, OpenOptions};
use std::io::{self, Read};
use std::os::fd::{AsRawFd, FromRawFd, IntoRawFd};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
use std::path::{Component, Path};

const FLAGS: i32 = libc::O_NOFOLLOW | libc::O_CLOEXEC | libc::O_NONBLOCK;
const DIR: i32 = libc::O_PATH | libc::O_DIRECTORY;
fn invalid() -> io::Error { io::ErrorKind::InvalidData.into() }

fn child(parent: &File, name: &OsStr, flags: i32) -> io::Result<File> {
    let name = name.as_bytes();
    let mut buf = [0; 256];
    if name.is_empty() || name.len() >= buf.len() || name == b"." || name == b".." || name.contains(&b'/') {
        return Err(invalid());
    }
    buf[..name.len()].copy_from_slice(name);
    let name = CStr::from_bytes_with_nul(&buf[..=name.len()]).map_err(|_| invalid())?;
    // SAFETY: the directory and one NUL-terminated component outlive openat.
    let fd = unsafe { libc::openat(parent.as_raw_fd(), name.as_ptr(), FLAGS | flags) };
    if fd < 0 { return Err(io::Error::last_os_error()); }
    // SAFETY: openat returned one new descriptor, transferred exactly once.
    Ok(unsafe { File::from_raw_fd(fd) })
}

fn descend(base: &File, path: &Path) -> io::Result<Option<File>> {
    let mut fd = None;
    for component in path.components() {
        let Component::Normal(name) = component else { return Err(invalid()) };
        fd = Some(child(fd.as_ref().unwrap_or(base), name, DIR)?);
    }
    Ok(fd)
}

pub(crate) struct Root {
    dir: File,
    pub id: (u64, u64),
    pub live: bool,
}

impl Root {
    pub fn new(path: &Path) -> io::Result<Self> {
        let live = path.as_os_str() == "/";
        if !path.is_absolute() { return Err(invalid()); }
        if path == Path::new("/") && (!live || !cfg!(all(target_os = "android", not(test)))) {
            return Err(invalid());
        }
        let top = OpenOptions::new().read(true).custom_flags(FLAGS | DIR).open("/")?;
        let dir = descend(&top, path.strip_prefix("/").map_err(|_| invalid())?)?.unwrap_or(top);
        let meta = dir.metadata()?;
        Ok(Self { dir, live, id: (meta.dev(), meta.ino()) })
    }

    fn open(&self, relative: &str, flags: i32) -> io::Result<File> {
        let path = Path::new(relative);
        let parent = path.parent().ok_or_else(invalid)?;
        let resolved;
        let dir = if self.live && path.starts_with("sys/class") {
            // A real panel is normally an alias into /sys/devices. Reopen
            // the resolved parent without following any more links.
            resolved = std::fs::canonicalize(Path::new("/").join(parent))?;
            if !resolved.starts_with("/sys") { return Err(invalid()); }
            resolved.strip_prefix("/").map_err(|_| invalid())?
        } else {
            parent
        };
        let current = descend(&self.dir, dir)?;
        child(current.as_ref().unwrap_or(&self.dir), path.file_name().ok_or_else(invalid)?, flags)
    }

    pub fn file(&self, relative: &str) -> io::Result<File> {
        let file = self.open(relative, libc::O_RDONLY)?;
        if !file.metadata()?.is_file() { return Err(invalid()); }
        Ok(file)
    }

    pub fn text(&self, relative: &str, limit: usize) -> io::Result<String> {
        let mut buf = String::new();
        self.file(relative)?.take(limit as u64 + 1).read_to_string(&mut buf)?;
        if buf.len() > limit || buf.contains('\0') { return Err(invalid()); }
        Ok(buf)
    }

    // The proc directory handle is local to one scan. No handle, PID or
    // command result is carried into the second or pre-submit snapshot.
    pub(crate) fn proc_dir(&self) -> io::Result<File> {
        child(&self.dir, OsStr::new("proc"), DIR)
    }
    pub(crate) fn process(dir:&File, pid:u32) -> io::Result<File> {
        // Stack decimal digits avoid one temporary allocation per PID on
        // every snapshot read. The bytes still go through the same bounded
        // single-component openat path as any other child name.
        let mut digits=[0u8;10];
        let mut at=digits.len();
        let mut value=pid;
        loop {
            at-=1;
            digits[at]=b'0'+(value%10) as u8;
            value/=10;
            if value==0 {break;}
        }
        child(dir,OsStr::from_bytes(&digits[at..]),DIR)
    }
    pub(crate) fn process_file(dir:&File, name:&str) -> io::Result<File> {
        let f=child(dir,OsStr::new(name),libc::O_RDONLY)?;
        if !f.metadata()?.is_file(){return Err(invalid());}
        Ok(f)
    }

    pub fn panels(&self) -> Vec<String> {
        let Ok(dir) = self.open("sys/class/backlight", libc::O_DIRECTORY) else {
            return Vec::new();
        };
        // SAFETY: fdopendir consumes the descriptor only on success.
        let stream = unsafe { libc::fdopendir(dir.as_raw_fd()) };
        if stream.is_null() { return Vec::new(); }
        let _ = dir.into_raw_fd();
        let mut names = Vec::new();
        for _ in 0..34 {
            // SAFETY: local stream, valid until closed below. Copy before
            // the next readdir invalidates the NUL-terminated name.
            let entry = unsafe { libc::readdir(stream) };
            if entry.is_null() { break; }
            // SAFETY: readdir returned a non-null, still current dirent.
            let name = unsafe { CStr::from_ptr(std::ptr::addr_of!((*entry).d_name).cast()) };
            if let Ok(s) = name.to_str() {
                if !s.starts_with('.') && s.len() <= 128 {
                    names.push(s.to_owned());
                }
            }
        }
        // SAFETY: this is the unique stream owner; closedir also closes fd.
        unsafe { libc::closedir(stream) };
        names.sort_unstable();
        names
    }
}
