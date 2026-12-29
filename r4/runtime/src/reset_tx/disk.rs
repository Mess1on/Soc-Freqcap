// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0
//! Pin parents, reject links, bound I/O and recheck names after each read.
use super::{check, FILES};
use crate::{config::LIMIT, open_read, same_object};
use std::{
    fs::{self, File, Metadata, OpenOptions},
    io::{self, Read, Write},
    os::{
        fd::AsRawFd,
        unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt, PermissionsExt},
    },
    path::{Path, PathBuf},
};

fn optional<T>(result: io::Result<T>) -> io::Result<Option<T>> {
    match result {
        Ok(t) => Ok(Some(t)),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e),
    }
}
pub(super) fn absent(path: &Path) -> io::Result<()> {
    check(optional(path.symlink_metadata())?.is_none())
}
fn owned(m: &Metadata) -> bool {
    // SAFETY: geteuid has no arguments or preconditions.
    m.uid() == unsafe { libc::geteuid() } && m.mode() & 0o7022 == 0
}
fn regular(m: &Metadata) -> bool {
    m.is_file() && owned(m) && m.nlink() == 1 && m.mode() & 0o400 != 0 && m.len() <= LIMIT as u64
}

pub(super) struct Dir {
    fd: File,
    pub path: PathBuf,
}
impl Dir {
    pub fn open(path: &Path) -> io::Result<Self> {
        let fd = OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW)
            .open(path)?;
        let dir = Self {
            path: format!("/proc/self/fd/{}", fd.as_raw_fd()).into(),
            fd,
        };
        dir.verify(path)?;
        Ok(dir)
    }
    pub fn optional(path: &Path) -> io::Result<Option<Self>> {
        optional(Self::open(path))
    }
    pub fn verify(&self, path: &Path) -> io::Result<()> {
        let m = path.symlink_metadata()?;
        check(m.is_dir() && owned(&m) && same_object(&m, &self.fd.metadata()?))
    }
    pub fn sync(&self) -> io::Result<()> {
        self.fd.sync_all()
    }
    pub fn snapshot(&self) -> io::Result<Snapshot> {
        let mut result = Snapshot::default();
        for (i, name) in FILES.iter().enumerate() {
            result[i] = read(&self.path.join(name))?;
        }
        Ok(result)
    }
    pub fn private_dir(&self) -> io::Result<(PathBuf, Self)> {
        for n in 0..32 {
            let path = self.path.join(format!(
                ".reset.{}.{}.{n}",
                std::process::id(),
                crate::mono_ms()
            ));
            match fs::DirBuilder::new().mode(0o700).create(&path) {
                Ok(()) => return Ok((path.clone(), Self::open(&path)?)),
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
                Err(e) => return Err(e),
            }
        }
        Err(io::ErrorKind::AlreadyExists.into())
    }
    pub fn cleanup(&self, path: &Path) {
        if self.verify(path).is_ok() && self.check_entries().is_ok() {
            let _ = fs::remove_dir_all(path);
        }
    }
    fn check_entries(&self) -> io::Result<()> {
        check(self.fd.metadata()?.mode() & 0o777 == 0o700)?;
        for entry in fs::read_dir(&self.path)? {
            let entry = entry?;
            let name = entry.file_name();
            let name = name.to_str().ok_or(io::ErrorKind::InvalidData)?;
            let known = matches!(name, "manifest" | "next")
                || FILES
                    .iter()
                    .enumerate()
                    .any(|(i, key)| match name.strip_prefix(key) {
                        Some(".old" | ".absent") => true,
                        Some(".new") => i < 4,
                        _ => false,
                    });
            check(known && regular(&entry.metadata()?))?;
        }
        Ok(())
    }
}

#[derive(Debug, PartialEq)]
pub(super) struct Image {
    pub text: String,
    pub mode: u32,
    stamp: (u64, u64, i64, i64),
}
pub(super) type Snapshot = [Option<Image>; FILES.len()];
fn stamp(m: &Metadata) -> (u64, u64, i64, i64) {
    (m.dev(), m.ino(), m.ctime(), m.ctime_nsec())
}
pub(super) fn equal(a: &Option<Image>, b: &Option<Image>) -> bool {
    match (a, b) {
        (Some(a), Some(b)) => a.text == b.text && a.mode == b.mode,
        (None, None) => true,
        _ => false,
    }
}
impl Image {
    pub fn new(text: String, mode: u32) -> Self {
        Self {
            text,
            mode,
            stamp: (0, 0, 0, 0),
        }
    }
    pub fn identity(&self) -> (u64, u64) {
        (self.stamp.0, self.stamp.1)
    }
    pub fn write(&self, path: &Path) -> io::Result<Self> {
        check(self.text.len() <= LIMIT && self.mode & 0o111 == 0)?;
        let mut f = OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .custom_flags(libc::O_NOFOLLOW)
            .open(path)?;
        f.write_all(self.text.as_bytes())?;
        f.set_permissions(fs::Permissions::from_mode(self.mode))?;
        f.sync_all()?;
        let image = read(path)?.ok_or(io::ErrorKind::InvalidData)?;
        check(
            image.stamp == stamp(&f.metadata()?)
                && image.text == self.text
                && image.mode == self.mode,
        )?;
        Ok(image)
    }
}
pub(super) fn read(path: &Path) -> io::Result<Option<Image>> {
    let Some(before) = optional(path.symlink_metadata())? else {
        return Ok(None);
    };
    check(regular(&before) && (before.mode() & 0o111 == 0 || path.ends_with("deep_sleep.sh")))?;
    let f = open_read(path)?;
    let m = f.metadata()?;
    check(regular(&m) && stamp(&m) == stamp(&before))?;
    let mut text = String::new();
    f.take(m.len() + 1).read_to_string(&mut text)?;
    let after = path.symlink_metadata()?;
    check(
        regular(&after)
            && stamp(&m) == stamp(&after)
            && text.len() == m.len() as usize
            && !text.contains('\0'),
    )?;
    Ok(Some(Image {
        text,
        mode: m.mode() & 0o777,
        stamp: stamp(&m),
    }))
}
pub(super) fn discard(path: &Path) -> io::Result<()> {
    if let Some(m) = optional(path.symlink_metadata())? {
        check(regular(&m))?;
        fs::remove_file(path)?;
    }
    Ok(())
}

pub(super) struct Journal {
    pub old: Snapshot,
    pub new: Snapshot,
}
// Corruption detection, not authorization. Only the locked owner writes here.
fn fingerprint(image: &Option<Image>) -> String {
    let Some(v) = image else {
        return "absent".into();
    };
    let sum = v.text.bytes().fold(0xcbf29ce484222325u64, |h, b| {
        (h ^ u64::from(b)).wrapping_mul(0x100000001b3)
    });
    format!("{:o}:{}:{sum:016x}", v.mode, v.text.len())
}
impl Journal {
    fn manifest(&self) -> Image {
        let mut text = String::from("reset-v1\n");
        for (i, name) in FILES.iter().enumerate() {
            text.push_str(&format!(
                "{name} {} {}\n",
                fingerprint(&self.old[i]),
                fingerprint(&self.new[i])
            ));
        }
        Image::new(text, 0o600)
    }
    pub fn save(&self, dir: &Dir) -> io::Result<()> {
        for (i, name) in FILES.iter().enumerate() {
            if let Some(v) = &self.old[i] {
                v.write(&dir.path.join(format!("{name}.old")))?;
            } else {
                Image::new(String::new(), 0o600).write(&dir.path.join(format!("{name}.absent")))?;
            }
            if let Some(v) = &self.new[i] {
                v.write(&dir.path.join(format!("{name}.new")))?;
            }
        }
        self.manifest().write(&dir.path.join("manifest"))?;
        Ok(())
    }
    pub fn validate(&self, dir: &Dir) -> io::Result<()> {
        let actual = Self::load(dir)?;
        check(
            (0..FILES.len()).all(|i| {
                equal(&actual.old[i], &self.old[i]) && equal(&actual.new[i], &self.new[i])
            }),
        )
    }
    pub fn load(dir: &Dir) -> io::Result<Self> {
        dir.check_entries()?;
        let mut journal = Self {
            old: Snapshot::default(),
            new: Snapshot::default(),
        };
        for (i, name) in FILES.iter().enumerate() {
            journal.old[i] = read(&dir.path.join(format!("{name}.old")))?;
            let missing = read(&dir.path.join(format!("{name}.absent")))?;
            check(
                missing.is_some() != journal.old[i].is_some()
                    && missing.is_none_or(|v| v.text.is_empty() && v.mode == 0o600),
            )?;
            if i < 4 {
                journal.new[i] = read(&dir.path.join(format!("{name}.new")))?;
                check(journal.new[i].is_some())?;
            }
        }
        check(equal(
            &read(&dir.path.join("manifest"))?,
            &Some(journal.manifest()),
        ))?;
        Ok(journal)
    }
}
