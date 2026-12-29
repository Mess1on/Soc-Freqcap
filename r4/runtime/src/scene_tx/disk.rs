// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0
//! Bounded, non-following I/O under the locked owner-controlled directory.
use super::{check, FILES};
use crate::{config::LIMIT, open_read, same_object};
use std::{
    fs::{self, File, Metadata, OpenOptions},
    io::{self, Read, Write},
    os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt, PermissionsExt},
    path::{Path, PathBuf},
};

#[derive(Clone, Debug, PartialEq)]
pub(super) struct Image {
    pub text: String,
    pub mode: u32,
}
impl Image {
    pub fn private(text: String) -> Self {
        Self { text, mode: 0o600 }
    }
}
pub(super) type Snapshot = [Option<Image>; 3];

fn optional<T>(r: io::Result<T>) -> io::Result<Option<T>> {
    match r {
        Ok(t) => Ok(Some(t)),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e),
    }
}
fn owned(m: &Metadata) -> bool {
    // SAFETY: geteuid has no arguments or preconditions.
    m.uid() == unsafe { libc::geteuid() } && m.mode() & 0o7022 == 0
}
pub(super) fn directory(path: &Path) -> io::Result<File> {
    let f = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW)
        .open(path)?;
    check(owned(&f.metadata()?))?;
    Ok(f)
}
pub(super) fn optional_directory(path: &Path) -> io::Result<Option<File>> {
    optional(directory(path))
}
pub(super) fn private_dir(parent: &Path, kind: &str) -> io::Result<PathBuf> {
    for n in 0..32 {
        let path = parent.join(format!(
            ".{kind}.{}.{}.{}",
            std::process::id(),
            crate::mono_ms(),
            n
        ));
        match fs::DirBuilder::new().mode(0o700).create(&path) {
            Ok(()) => return Ok(path),
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e),
        }
    }
    Err(io::ErrorKind::AlreadyExists.into())
}
fn regular(m: &Metadata) -> bool {
    m.is_file()
        && m.nlink() == 1
        && owned(m)
        && m.len() <= LIMIT as u64
        && m.mode() & 0o511 == 0o400
}
pub(super) fn read(path: &Path) -> io::Result<Option<Image>> {
    let Some(before) = optional(fs::symlink_metadata(path))? else {
        return Ok(None);
    };
    check(regular(&before))?;
    let f = open_read(path)?;
    let m = f.metadata()?;
    check(regular(&m) && same_object(&before, &m))?;
    let mut text = String::new();
    f.take(m.len() + 1).read_to_string(&mut text)?;
    let after = fs::symlink_metadata(path)?;
    check(
        regular(&after)
            && same_object(&m, &after)
            && (m.ctime(), m.ctime_nsec()) == (after.ctime(), after.ctime_nsec())
            && text.len() == m.len() as usize
            && !text.contains('\0'),
    )?;
    Ok(Some(Image {
        text,
        mode: m.mode() & 0o777,
    }))
}
pub(super) fn write(path: &Path, image: &Image) -> io::Result<()> {
    let mut f = OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .custom_flags(libc::O_NOFOLLOW)
        .open(path)?;
    f.write_all(image.text.as_bytes())?;
    f.set_permissions(fs::Permissions::from_mode(image.mode))?;
    f.sync_all()?;
    check(read(path)?.as_ref() == Some(image))
}
pub(super) fn discard_scratch(path: &Path) -> io::Result<()> {
    if let Some(m) = optional(fs::symlink_metadata(path))? {
        check(regular(&m))?;
        fs::remove_file(path)?;
    }
    Ok(())
}
pub(super) fn snapshot(dir: &Path) -> io::Result<Snapshot> {
    let mut files = Snapshot::default();
    for (i, (_, name)) in FILES.iter().enumerate() {
        files[i] = read(&dir.join(name))?;
    }
    Ok(files)
}

// Stable corruption check, not authorization. Only the locked owner may write
// a journal. Never trust a target that matches neither side of a new transaction.
fn fingerprint(value: Option<&Image>) -> String {
    let Some(v) = value else {
        return "absent".to_owned();
    };
    let sum = v.text.bytes().fold(0xcbf29ce484222325u64, |h, b| {
        (h ^ u64::from(b)).wrapping_mul(0x100000001b3)
    });
    format!("{:o}:{}:{sum:016x}", v.mode, v.text.len())
}
pub(super) fn manifest(old: &Snapshot, new: &[Image; 3]) -> Image {
    let mut text = String::from("scene-v1\n");
    for (i, (key, _)) in FILES.iter().enumerate() {
        text.push_str(&format!(
            "{key} {} {}\n",
            fingerprint(old[i].as_ref()),
            fingerprint(Some(&new[i]))
        ));
    }
    Image::private(text)
}
pub(super) fn backups(dir: &Path, current: &Snapshot) -> io::Result<Snapshot> {
    // Retirement removes this directory. Refuse to remove unknown evidence,
    // linked files or subdirectories, even an unused staged file or .back.
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        let name = entry.file_name();
        let name = name.to_str().ok_or(io::ErrorKind::InvalidData)?;
        let known = name == "manifest"
            || FILES.iter().any(|(key, _)| {
                matches!(
                    name.strip_prefix(key),
                    Some("" | ".old" | ".absent" | ".back")
                )
            });
        check(known && regular(&entry.metadata()?))?;
    }
    let record = read(&dir.join("manifest"))?;
    let mut lines = record.as_ref().map(|s| s.text.lines());
    if let Some(v) = &mut lines {
        check(v.next() == Some("scene-v1"))?;
    }
    let mut old = Snapshot::default();
    for (i, (key, _)) in FILES.iter().enumerate() {
        old[i] = read(&dir.join(format!("{key}.old")))?;
        let absent = read(&dir.join(format!("{key}.absent")))?;
        check(old[i].is_some() != absent.is_some() && absent.is_none_or(|a| a.text.is_empty()))?;
        // Older api.sh had no manifest. A complete set of its three mutually
        // exclusive .old/.absent pairs still suffices to resume its rollback.
        if let Some(v) = &mut lines {
            let line = v.next().ok_or(io::ErrorKind::InvalidData)?;
            let mut parts = line.split(' ');
            check(
                parts.next() == Some(*key) && parts.next() == Some(&fingerprint(old[i].as_ref())),
            )?;
            let new = parts.next().ok_or(io::ErrorKind::InvalidData)?;
            check(
                parts.next().is_none()
                    && (old[i] == current[i]
                        || (current[i].is_some() && fingerprint(current[i].as_ref()) == new)),
            )?;
        }
    }
    check(lines.is_none_or(|mut lines| lines.next().is_none()))?;
    Ok(old)
}
