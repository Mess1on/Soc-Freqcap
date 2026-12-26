// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0
//! `caps.saved` stores logical Android paths, never a fixture prefix.
use crate::fs::{boot_hex, boot_id, decimal, invalid, now_ms, open, optional, read, Id, Node, Root};
use crate::{cpu, gpu, Pending};
use std::fs::File;
use std::io::{self, Write};
use std::os::fd::AsRawFd;
use std::os::unix::fs::MetadataExt;

const MAX: usize = 69;
const LINE_MAX: usize = 600;
const FILE: &str = "caps.saved";
const TMP: &str = "caps.saved.tmp";
const WINDOW: i64 = 3000;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Row {
    pub path: String,
    pub before: i64,
    pub previous: i64,
    pub wanted: i64,
    pub cpu: bool,
    pub until: i64,
    pub id: Id,
    /// Boot in which `before` was captured. None is a legacy row written
    /// before boot-bound baselines; that format keeps its old semantics.
    pub boot: Option<[u8; 16]>,
    pub(crate) preparing: bool,
}

#[derive(PartialEq, Eq)]
pub(crate) enum Observation {
    Wait,
    Owned,
    Lost,
}

impl Row {
    fn parse(s: &str) -> io::Result<Self> {
        let t: Vec<_> = s.split_ascii_whitespace().collect();
        if !matches!(t.len(), 5 | 6 | 8 | 9 | 10) || s.len() > LINE_MAX || t[0].len() >= 320
            || s.ends_with(char::is_whitespace) || !matches!(t[4], "0" | "1") {
            return Err(invalid());
        }
        let cpu = t[4] == "1";
        let id = if t.len() >= 8 {
            Id(t[6].parse().map_err(|_| invalid())?, t[7].parse().map_err(|_| invalid())?)
        } else {
            Id(0, 0)
        };
        // Legacy: path .. [P]. New trailing token is a 32-hex boot UUID.
        // A lone 9th token "P" is the old preparing form, never a boot id.
        let (preparing, boot) = match t.len() {
            5 | 6 | 8 => (false, None),
            9 if t[8] == "P" => (true, None),
            9 => (false, Some(boot_id(t[8])?)),
            10 if t[8] == "P" => (true, Some(boot_id(t[9])?)),
            _ => return Err(invalid()),
        };
        let row = Self {
            path: t[0].to_owned(), before: decimal(t[1])?, previous: decimal(t[2])?,
            wanted: decimal(t[3])?, cpu, id,
            until: t.get(5).map_or(Ok(0), |v| decimal(v))?, boot, preparing,
        };
        let allowed = if cpu { cpu::id(&row.path).is_some() } else { gpu::allowed(&row.path) };
        if (id.1 == 0 && id.0 != 0)
            || (row.boot.is_some() && id.1 == 0)
            || (row.preparing && (id.1 == 0 || row.until == 0
                || if cpu { row.wanted >= row.previous || row.previous > row.before } else {
                    !gpu::down(&row.path, row.previous, row.wanted)
                    || (row.previous != row.before && !gpu::down(&row.path, row.before, row.previous))
                }))
            || (cpu && (row.before == 0 || row.previous == 0 || row.wanted == 0))
            || (!row.obsolete() && !allowed) {
            return Err(invalid());
        }
        Ok(row)
    }

    /// Obsolete R3 Min/WALT records are retired without opening their paths.
    pub fn obsolete(&self) -> bool {
        matches!(self.path.rsplit_once('/'), Some((_, "scaling_min_freq" | "rtg_boost_freq" | "hispeed_cond_freq")))
    }

    pub fn valid(&self) -> bool {
        if !self.id.known() || self.preparing {
            return false;
        }
        if self.cpu {
            self.wanted > 0 && self.wanted < self.before && self.before <= cpu::MAX
        } else {
            gpu::down(&self.path, self.before, self.wanted)
        }
    }

    /// P is not a request. The only recoverable authority is the previous
    /// *confirmed* target of an existing session, never the new target.
    pub fn prior(&self) -> Option<Self> {
        let mut row = self.clone();
        if row.preparing {
            if row.previous == row.before {
                return None;
            }
            row.wanted = row.previous;
            row.until = 0;
            row.preparing = false;
        }
        Some(row)
    }

    pub fn masked(&self, current: i64) -> bool {
        self.cpu && current > 0 && current < self.wanted && self.wanted < self.before
    }

    /// True when the currently visible value is the previous value of a
    /// submitted write that is still awaiting readback.
    pub fn awaiting_readback(&self, node: Node) -> bool {
        self.until != 0 && node.raw == self.previous
            && (self.cpu || (1..=WINDOW).contains(&self.until.saturating_sub(now_ms())))
    }

    pub fn observe(&self, node: Node) -> Observation {
        if !self.valid() || (self.cpu && !(1..=cpu::MAX).contains(&node.raw)) {
            return Observation::Wait;
        }
        if node.id != self.id {
            return Observation::Lost;
        }
        if node.raw == self.wanted {
            return Observation::Owned;
        }
        if self.masked(node.raw) || self.awaiting_readback(node) {
            return Observation::Wait;
        }
        Observation::Lost
    }

    pub fn confirmed(mut self) -> Self {
        self.previous = self.wanted;
        self.until = 0;
        self
    }

    fn line(&self) -> String {
        let mut line = format!("{} {} {} {} {} {} {} {}{}", self.path, self.before, self.previous,
            self.wanted, u8::from(self.cpu), self.until, self.id.0, self.id.1,
            if self.preparing { " P" } else { "" });
        if let Some(boot) = &self.boot {
            line.push(' ');
            line.push_str(&boot_hex(boot));
        }
        line.push('\n');
        line
    }
}

fn parse(data: &str) -> io::Result<Vec<Row>> {
    if !data.is_empty() && !data.ends_with('\n') {
        return Err(invalid());
    }
    let mut rows: Vec<Row> = Vec::new();
    for line in data.split_terminator('\n') {
        let row = Row::parse(line)?;
        if rows.len() == MAX || rows.iter().any(|r| r.path == row.path) {
            return Err(invalid());
        }
        rows.push(row);
    }
    Ok(rows)
}

fn load(dir: &File) -> io::Result<Option<String>> {
    let Some(file) = optional(open(dir, FILE, libc::O_RDONLY))? else { return Ok(None) };
    let m = file.metadata()?;
    if m.uid() != dir.metadata()?.uid() || m.nlink() != 1 || m.mode() & 0o022 != 0 {
        return Err(invalid());
    }
    read(&file, (LINE_MAX + 1) * MAX).map(Some)
}

fn unlink(dir: &File, file: &std::ffi::CStr) -> io::Result<()> {
    // SAFETY: a fixed, terminated name relative to a pinned private directory.
    if unsafe { libc::unlinkat(dir.as_raw_fd(), file.as_ptr(), 0) } == 0 {
        return Ok(());
    }
    optional::<()>(Err(io::Error::last_os_error())).map(|_| ())
}

fn stage(dir: &File, data: &str) -> io::Result<()> {
    // Discard stale, uncommitted scratch space. Never truncate an existing fd.
    unlink(dir, c"caps.saved.tmp")?;
    let mut f = open(dir, TMP, libc::O_CREAT | libc::O_EXCL | libc::O_WRONLY)?;
    f.write_all(data.as_bytes())?;
    f.sync_all()?;
    dir.sync_all()
}

fn publish(dir: &File, data: Option<&str>) -> io::Result<()> {
    if let Some(bytes) = data {
        let staged = open(dir, TMP, libc::O_RDONLY)?;
        if read(&staged, (LINE_MAX + 1) * MAX)? != bytes {
            return Err(invalid());
        }
        let fd = dir.as_raw_fd();
        // SAFETY: both leaf names are fixed, fd stays open through renameat.
        if unsafe { libc::renameat(fd, c"caps.saved.tmp".as_ptr(), fd, c"caps.saved".as_ptr()) } != 0 {
            return Err(io::Error::last_os_error());
        }
    } else {
        unlink(dir, c"caps.saved")?;
    }
    dir.sync_all()
}

pub(crate) struct Journal {
    pub rows: Vec<Row>,
    pub boot: Option<[u8; 16]>,
    disk: Option<String>,
    lock: Option<File>,
    fault: bool,
}

impl Journal {
    pub fn load(root: &Root) -> io::Result<Self> {
        let disk = match optional(root.runtime(false))? {
            Some(dir) => load(&dir)?,
            None => None,
        };
        let rows = parse(disk.as_deref().unwrap_or_default())?;
        let boot = root.boot_id()?;
        Ok(Self { disk, rows, boot, lock: None, fault: false })
    }

    pub fn get(&self, path: &str) -> Option<&Row> {
        self.rows.iter().find(|r| r.path == path)
    }

    // Authorization uses only these flags, never the diagnostic masked count.
    fn flags(&self, root: &Root) -> Pending {
        Pending {
            records: self.rows.len(),
            fault: self.fault,
            walt: root.exists("/dev/soc_freqcap/soc-walt.saved").unwrap_or(true),
            msm: root.exists("/dev/soc_freqcap/msm.owned.saved").unwrap_or(true),
            mtk: root.exists("/data/adb/soc_freqcap/run/gpu_mtk.saved").unwrap_or(true),
            ..Pending::default()
        }
    }

    pub fn blocked(&self, root: &Root) -> bool {
        self.flags(root).blocked()
    }

    pub fn pending(&self, root: &Root) -> Pending {
        let mut p = self.flags(root);
        for r in &self.rows {
            if r.preparing || r.until != 0 || !r.valid() {
                p.settling += 1;
            }
            if r.cpu && r.valid() && root.node(&r.path).is_ok_and(|n| n.id == r.id && r.masked(n.raw)) {
                p.masked += 1;
            }
        }
        p
    }

    pub fn lock(&mut self, root: &Root) -> io::Result<()> {
        if self.lock.is_none() {
            let dir = root.runtime(true)?;
            // SAFETY: valid fd pinned until Engine drop. Does not replace the
            // process-wide singleton lock owned by the daemon.
            if unsafe { libc::flock(dir.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) } != 0 {
                return Err(io::Error::last_os_error());
            }
            self.lock = Some(dir);
        }
        self.checked(root).map(|_| ())
    }

    pub fn checked(&self, root: &Root) -> io::Result<&File> {
        let dir = self.lock.as_ref().ok_or_else(invalid)?;
        if self.fault || Id::of(&dir.metadata()?) != Id::of(&root.runtime(false)?.metadata()?)
            || load(dir)? != self.disk {
            return Err(invalid());
        }
        Ok(dir)
    }

    fn replace(&self, path: &str, row: Option<Row>) -> io::Result<Vec<Row>> {
        let mut rows = self.rows.clone();
        rows.retain(|r| r.path != path);
        if let Some(row) = row {
            if rows.len() >= MAX || row.path != path {
                return Err(invalid());
            }
            rows.push(row);
        }
        Ok(rows)
    }

    fn save(&mut self, root: &Root, rows: Vec<Row>, staged: bool) -> io::Result<()> {
        let data = (!rows.is_empty()).then(|| rows.iter().map(Row::line).collect::<String>());
        let dir = self.checked(root)?;
        if !staged {
            if let Some(bytes) = data.as_deref() {
                stage(dir, bytes)?;
            }
        }
        if let Err(e) = publish(dir, data.as_deref()) {
            self.fault = true;
            return Err(e);
        }
        self.disk = data;
        self.rows = rows;
        Ok(())
    }

    pub fn set(&mut self, root: &Root, path: &str, row: Option<Row>) -> io::Result<()> {
        let rows = self.replace(path, row)?;
        self.save(root, rows, false)
    }

    /// Persist intent on both axes. Only a confirmed row authorizes release.
    pub fn submit(
        &mut self, root: &Root, path: &str, current: Node, wanted: i64,
        check: impl FnOnce() -> io::Result<()>,
    ) -> io::Result<bool> {
        let old = self.get(path).cloned();
        if old.as_ref().is_some_and(|r| r.observe(current) != Observation::Owned || r.until != 0) {
            return Err(invalid());
        }
        let row = Row {
            path: path.to_owned(), id: current.id, cpu: cpu::id(path).is_some(),
            before: old.as_ref().map_or(current.raw, |r| r.before),
            previous: current.raw, wanted, until: now_ms().saturating_add(WINDOW), preparing: false,
            boot: old.as_ref().and_then(|r| r.boot).or(self.boot),
        };
        let lower = if row.cpu { wanted < current.raw } else { gpu::down(path, current.raw, wanted) };
        if !row.valid() || !lower {
            return Err(invalid());
        }
        self.set(root, path, Some(Row { preparing: true, ..row.clone() }))?;
        self.commit(root, current, row, old, check)
    }

    pub fn withdraw_cpu(
        &mut self, root: &Root, current: Node, old: Row, goal: i64,
        check: impl FnOnce() -> io::Result<()>,
    ) -> io::Result<bool> {
        if !old.cpu || old.until != 0 || old.observe(current) != Observation::Owned
            || self.get(&old.path) != Some(&old) || goal <= current.raw || goal >= old.before {
            return Err(invalid());
        }
        let mut row = old.clone();
        row.previous = current.raw;
        row.wanted = goal;
        row.until = now_ms().saturating_add(WINDOW);
        row.boot = old.boot.or(self.boot);
        self.commit(root, current, row, None, check)
    }

    fn commit(&mut self, root: &Root, current: Node, row: Row, previous: Option<Row>,
              check: impl FnOnce() -> io::Result<()>) -> io::Result<bool> {
        let path = row.path.as_str();
        let wanted = row.wanted;
        let next = self.replace(path, Some(row.clone()))?;
        let bytes = next.iter().map(Row::line).collect::<String>();
        if let Err(e) = stage(self.checked(root)?, &bytes) {
            self.fault = true;
            return Err(e);
        }
        let mut attempted = false;
        let result = root.submit(path, current, wanted, &mut attempted, || {
            self.checked(root)?;
            if self.blocked(root) {
                return Err(invalid());
            }
            check()
        });
        if let Err(error) = result {
            if attempted {
                self.fault = true;
                return Err(error);
            }
            if row.preparing || !row.cpu || wanted < current.raw {
                if let Err(e) = self.set(root, path, previous) {
                    self.fault = true;
                    return Err(e);
                }
            }
            unlink(self.checked(root)?, c"caps.saved.tmp")?;
            return Ok(false);
        }
        if let Err(e) = self.save(root, next, true) {
            self.fault = true;
            return Err(e);
        }
        Ok(true)
    }
}
