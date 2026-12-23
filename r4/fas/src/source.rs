// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0
//! Identical parsers for fixed Android queries and an explicit offline mirror.
use crate::window::Owner;
use std::fs::{File, Metadata, OpenOptions};
use std::io::{self, Read};
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
use std::path::{Component, Path};

#[cfg(all(target_os = "android", not(test)))]
mod android;

pub(crate) enum Dump<'a> {
    Thermal,
    Displays,
    Visible,
    List,
    Latency(&'a str),
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) struct Stamp(u64, u64, i64, i64, u64);

fn stamp(m: &Metadata) -> Stamp {
    Stamp(m.dev(), m.ino(), m.mtime(), m.mtime_nsec(), m.len())
}

pub(crate) struct Source {
    dir: File,
    pub live: bool,
    #[cfg(all(target_os = "android", not(test)))]
    deadline: std::time::Instant,
}

// Every component is opened relative to its pinned parent. No path from a
// surface, package name or config value is ever interpreted as a file name.
fn open(parent: &File, name: &str, directory: bool) -> io::Result<File> {
    use std::os::fd::{AsRawFd, FromRawFd};
    let name = std::ffi::CString::new(name)?;
    let mut flags = libc::O_RDONLY | libc::O_CLOEXEC | libc::O_NONBLOCK | libc::O_NOFOLLOW;
    // Only traverse parent directories, never enumerate them. Android app
    // sandboxes can search their ancestors without permission to list them.
    if directory { flags |= libc::O_DIRECTORY | libc::O_PATH; }
    // SAFETY: a valid pinned directory, NUL-terminated component and read-only flags.
    let fd = unsafe { libc::openat(parent.as_raw_fd(), name.as_ptr(), flags) };
    if fd < 0 { return Err(io::Error::last_os_error()); }
    // SAFETY: the successful open above transferred a new fd to us.
    Ok(unsafe { File::from_raw_fd(fd) })
}

fn invalid() -> io::Error { io::ErrorKind::InvalidData.into() }

impl Source {
    pub fn new(root: &Path) -> Option<Self> {
        if !root.is_absolute() || root.components().any(|c| c == Component::ParentDir) {
            return None;
        }
        // Do not canonicalize a mirror into the live backend. Even // and /.
        // are not valid selections of Android.
        let live = root.as_os_str() == "/";
        if (live && !cfg!(all(target_os = "android", not(test))))
            || (!live && root == Path::new("/")) { return None; }
        let mut dir = OpenOptions::new().read(true)
            .custom_flags(libc::O_NOFOLLOW | libc::O_DIRECTORY | libc::O_NONBLOCK)
            .open("/").ok()?;
        for component in root.components() {
            if let Component::Normal(name) = component {
                dir = open(&dir, name.to_str()?, true).ok()?;
            }
        }
        Some(Self {
            dir, live,
            #[cfg(all(target_os = "android", not(test)))]
            deadline: std::time::Instant::now() + std::time::Duration::from_millis(460),
        })
    }

    fn file(&self, path: &str) -> io::Result<File> {
        let mut parent = None;
        let mut parts = path.split('/').peekable();
        while let Some(name) = parts.next() {
            if matches!(name, "" | "." | "..") { return Err(invalid()); }
            parent = Some(open(parent.as_ref().unwrap_or(&self.dir), name, parts.peek().is_some())?);
        }
        parent.ok_or_else(invalid)
    }

    fn bytes(&self, path: &str, max: usize, private: bool) -> io::Result<(Vec<u8>, Stamp)> {
        let mut file = self.file(path)?;
        let meta = file.metadata()?;
        // procfs/cgroupfs may advertise zero or one page regardless of the
        // amount of text. Bound the actual read unconditionally below.
        if !meta.is_file() || (private && meta.len() > max as u64) { return Err(invalid()); }
        if private {
            // SAFETY: geteuid has no arguments or memory effects.
            let uid = unsafe { libc::geteuid() };
            if meta.uid() != uid || meta.mode() & 0o022 != 0 || meta.nlink() != 1 {
                return Err(invalid());
            }
        }
        let mut buf = Vec::with_capacity(meta.len().min(max as u64) as usize);
        (&mut file).take(max as u64 + 1).read_to_end(&mut buf)?;
        if buf.len() > max || stamp(&file.metadata()?) != stamp(&meta)
            || (private && meta.len() != buf.len() as u64) { return Err(invalid()); }
        Ok((buf, stamp(&meta)))
    }

    pub fn optional(&self, path: &str, max: usize, private: bool) -> io::Result<Option<(String, Stamp)>> {
        match self.bytes(path, max, private) {
            Ok((b, id)) if !b.contains(&0) => Ok(Some((String::from_utf8(b).map_err(|_| invalid())?, id))),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
            _ => Err(invalid()),
        }
    }

    pub fn clear(&self, marker: &str) -> bool {
        matches!(self.file(marker), Err(e) if e.kind() == io::ErrorKind::NotFound)
    }

    pub fn dump(&self, cmd: Dump<'_>) -> Option<String> {
        let (file, limit) = match cmd {
            Dump::Thermal => ("thermalservice", 128 * 1024),
            Dump::Displays => ("window_displays", 384 * 1024),
            Dump::Visible => ("window_visible", 384 * 1024),
            Dump::List => ("surface_list", 384 * 1024),
            Dump::Latency(name) => {
                if name.is_empty() || name.len() >= 1024 || name.starts_with('-')
                    || name.bytes().any(|b| b.is_ascii_control()) { return None; }
                ("surface_latency", 16384)
            }
        };
        let bytes = if self.live {
            #[cfg(all(target_os = "android", not(test)))]
            { android::run(cmd, limit, self.deadline)? }
            #[cfg(not(all(target_os = "android", not(test))))]
            { return None; }
        } else {
            self.bytes(&format!("dev/soc_freqcap/{file}"), limit - 2, false).ok()?.0
        };
        let text = String::from_utf8(bytes).ok()?;
        if text.is_empty() || text.contains('\0') || text.contains("DUMP TIMEOUT")
            || text.contains("Permission Denial") { return None; }
        Some(text)
    }

    // Live samples require an independently identified package leader. A
    // dump-only fixture may omit the entire process tree; if present it must
    // be complete, and both probes must agree with the visible window.
    pub fn identity(&self, pkg: &str) -> Option<Option<(Owner, u64)>> {
        let mut group = self.optional("dev/cpuset/top-app/cgroup.procs", 2046, false).ok()?;
        if group.is_none() {
            if self.live { self.file("sys/fs/cgroup/top-app/cpuset.cpus.effective").ok()?; }
            group = self.optional("sys/fs/cgroup/top-app/cgroup.procs", 2046, false).ok()?;
        }
        let Some((ids, _)) = group else { return (!self.live).then_some(None) };
        let mut found = None;
        for (i, s) in ids.split_ascii_whitespace().enumerate() {
            if i >= 63 || !s.bytes().all(|c| c.is_ascii_digit()) { return None; }
            let pid: i32 = s.parse().ok()?;
            if !(2..=4_194_304).contains(&pid) { return None; }
            let (cmd, _) = self.bytes(&format!("proc/{pid}/cmdline"), 4096, false).ok()?;
            let name = std::str::from_utf8(cmd.split(|b| *b == 0).next()?).ok()?;
            if name.is_empty() || name.len() >= 256 { return None; }
            if name == pkg {
                if found.replace(pid).is_some() { return None; }
            } else {
                let base = name.split(':').next()?;
                if base != pkg && super::package(base) && !auxiliary(base, name) { return None; }
            }
        }
        let pid = found?;
        let (status, _) = self.optional(&format!("proc/{pid}/status"), 32 * 1024, false).ok()??;
        let mut rows = status.lines().filter_map(|s| s.strip_prefix("Uid:"));
        let mut values = rows.next()?.split_ascii_whitespace();
        let uid = values.next()?.parse::<i32>().ok()?;
        if rows.next().is_some() || !(10_000..20_000).contains(&uid) { return None; }
        for _ in 0..3 {
            if values.next()?.parse::<i32>().ok()? != uid { return None; }
        }
        if values.next().is_some() { return None; }
        let (stat, _) = self.optional(&format!("proc/{pid}/stat"), 4096, false).ok()??;
        if !stat.starts_with(&format!("{pid} (")) { return None; }
        let start = stat.rsplit_once(") ")?.1.split_ascii_whitespace().nth(19)?.parse::<u64>().ok()?;
        (start > 0).then_some(Some((Owner { pid, uid }, start)))
    }

    pub fn times(&self, now_ms: i64) -> Option<(i64, i64)> {
        #[cfg(all(target_os = "android", not(test)))]
        if self.live {
            if std::time::Instant::now() >= self.deadline { return None; }
            return Some((android::clock(libc::CLOCK_MONOTONIC)?, android::clock(libc::CLOCK_BOOTTIME)? / 1_000_000));
        }
        Some((now_ms.checked_mul(1_000_000)?, now_ms))
    }
}

fn auxiliary(base: &str, name: &str) -> bool {
    if matches!(base, "com.android.systemui" | "com.oplus.systemui" | "com.coloros.systemui"
        | "com.tencent.wetype" | "com.tencent.qqpinyin" | "com.oplus.keyboard"
        | "com.android.inputmethod.latin" | "com.google.android.inputmethod.latin")
        || name == "com.oplus.ttsaccessibilityengine:tts" { return true; }
    let suffix = &name[base.len()..];
    [":sandboxed_process", ":privileged_process"].iter().any(|p| {
        suffix.strip_prefix(*p).is_some_and(|s| {
            let n = s.split(':').next().unwrap_or_default();
            !n.is_empty() && n.bytes().all(|c| c.is_ascii_digit())
        })
    })
}
