// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0
//! Keep only the current pass's target UIDs. A stat tuple alone cannot prove
//! freshness: same-length in-place updates may share a filesystem clock tick.
use super::{app_uid, err, parse_num, text, Paths};
use std::{
    collections::{BTreeMap, BTreeSet},
    io,
    os::unix::fs::MetadataExt,
};

const LIMIT: usize = 4 * 1024 * 1024;
const FILE: &str = "data/system/packages.list";

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) struct Version {
    dev: u64,
    ino: u64,
    len: u64,
    modified: (i64, i64),
    changed: (i64, i64),
}

impl Version {
    fn read(p: &Paths) -> io::Result<Self> {
        let m = p.root.join(FILE).symlink_metadata()?;
        if !m.is_file() || m.len() > LIMIT as u64 {
            return Err(err("invalid package registry"));
        }
        Ok(Self {
            dev: m.dev(),
            ino: m.ino(),
            len: m.len(),
            modified: (m.mtime(), m.mtime_nsec()),
            changed: (m.ctime(), m.ctime_nsec()),
        })
    }
    pub(super) fn current(self, p: &Paths) -> bool {
        Self::read(p).is_ok_and(|v| self == v)
    }
}

pub(super) struct Registry {
    pub(super) version: Version,
    ids: BTreeMap<String, Option<u32>>,
}

impl Registry {
    pub(super) fn read(p: &Paths, packages: &BTreeSet<&str>) -> io::Result<Self> {
        let version = Version::read(p)?;
        let mut ids = packages
            .iter()
            .map(|name| (crate::config::package(name).to_owned(), None))
            .collect::<BTreeMap<_, _>>();
        let raw = text(&p.root.join(FILE), LIMIT)?;
        if raw.len() as u64 != version.len || !version.current(p) {
            return Err(err("package registry changed"));
        }
        for line in raw.split(|b| *b == b'\n') {
            let mut fields = line.split(|b| *b == b' ');
            let Some(name) = fields.next().and_then(|s| std::str::from_utf8(s).ok()) else {
                continue;
            };
            let Some(slot) = ids.get_mut(name) else {
                continue;
            };
            let uid = fields
                .next()
                .and_then(parse_num)
                .and_then(|n| u32::try_from(n).ok())
                .filter(|&id| app_uid(id));
            if let Some(uid) = uid {
                *slot = Some(uid);
            }
        }
        Ok(Self { version, ids })
    }

    /// Negative filter only. Unknown registrations can never authorize a task.
    pub(super) fn any_registered(&self)->bool {self.ids.values().any(Option::is_some)}
    pub(super) fn target_uids(&self)->BTreeSet<u32>{
        self.ids.values().filter_map(|v|*v).collect()
    }
    pub(super) fn confirm(&self, p: &Paths) -> bool {
        let packages = self.ids.keys().map(String::as_str).collect();
        Self::read(p, &packages).is_ok_and(|v| self.version == v.version && self.ids == v.ids)
    }

    pub(super) fn lookup(&self, package: &str) -> Option<u32> {
        self.ids
            .get(crate::config::package(package))
            .copied()
            .flatten()
    }
}
