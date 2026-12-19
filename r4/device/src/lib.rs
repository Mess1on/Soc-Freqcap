// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0
//! Single-writer R3 Max transactions. CPU units are kHz; GPU units are Hz.
//! `Engine::new(root)` reads, never restores. `root` is an absolute filesystem
//! root: exactly `/` in production, or an isolated mirror containing `sys/`,
//! `proc/`, `dev/` etc. in tests. Never source it from config, CLI or env.
//! Only the daemon holding socfreqd.lock may call mutating methods. The first
//! mutation also locks the private journal directory until Engine is dropped.
//!
//! 1. Call `recover()` at startup. Retry `handoff()` for residual records;
//!    `only_masked()` permits game entry, not forgetting the journal.
//! 2. Use `topology()`, `cpu(id)`, `gpu()` for read-only sampling. In normal
//!    state only, pass each fresh policy ceiling to `apply_cpu(id, khz)` or
//!    `apply_gpu(hz)`. One write at most; never pass a Cur sample as a cap.
//!    Re-evaluate Pending on the next patrol (>=210 ms for baseline checks).
//! 3. On pause, game, full, stop or error stop submitting, then `handoff()`.
//!    Drop does NOT restore. `defer_cpu(Duration::from_secs(3))` on game exit
//!    or reload recovery. `set_screen_off` controls non-boost attribution;
//!    screen-off eligibility, event pacing and foreground are caller-owned.
//!
//! `Err` is not a successful write, nor evidence no write took place. Retain
//! the journal, stop submission and retry recovery; never synthesize a value.
//! CPU Min, WALT, MSM, governors, permissions and MTK v2 combined ceiling/floor
//! commands are never written. Unresolved legacy side journals remain visible.

mod cpu;
mod fs;
mod gpu;
mod ledger;

pub use cpu::{CpuSnapshot, Policy};
pub use gpu::{GpuAxis, GpuSnapshot};
use fs::{now_ms, Root};
use ledger::{Journal, Row};
use std::io;
use std::path::Path;
use std::time::Duration;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Status {
    /// Full single write with exact readback and a confirmed journal row.
    Applied,
    Matched,
    Lower,
    Floor,
    Pending,
    Locked,
    Rejected,
    Unconfirmed,
    Unsupported,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Outcome {
    pub status: Status,
    /// Selected OPP after snapping downward, or 0 if none.
    pub target: i64,
    /// Last observed Max, not Cur or an inferred goal.
    pub actual: Option<i64>,
    /// A complete node write was submitted, even if not yet confirmed.
    pub submitted: bool,
}

impl Outcome {
    fn new(status: Status, target: i64, actual: Option<i64>) -> Self {
        Self { status, target, actual, submitted: false }
    }
}

#[derive(Default, Debug, Clone, Copy, PartialEq, Eq)]
pub struct Pending {
    /// All live journal rows, including confirmed active requests.
    pub records: usize,
    pub settling: usize,
    pub masked: usize,
    pub walt: bool,
    pub msm: bool,
    pub mtk: bool,
    pub fault: bool,
}

impl Pending {
    pub fn is_empty(self) -> bool {
        self.records == 0 && !self.blocked()
    }

    pub fn only_masked(self) -> bool {
        self.records > 0 && self.records == self.masked && !self.blocked()
    }

    fn blocked(self) -> bool {
        self.walt || self.msm || self.mtk || self.fault
    }
}

pub struct Engine {
    root: Root,
    journal: Journal,
    startup: bool,
    screen_off: bool,
    resume_at: i64,
    samples: [Option<cpu::Sample>; 16],
    gpu_retry: i64,
    gpu_errors: u8,
}

impl Engine {
    pub fn new(root: &Path) -> io::Result<Self> {
        let root = Root::new(root)?;
        let journal = Journal::load(&root)?;
        Ok(Self {
            startup: !journal.rows.is_empty(), root, journal,
            screen_off: false, resume_at: 0, samples: [None; 16],
            gpu_retry: 0, gpu_errors: 0,
        })
    }

    pub fn set_screen_off(&mut self, off: bool) {
        if self.screen_off != off {
            self.samples.fill(None);
        }
        self.screen_off = off;
    }

    pub fn defer_cpu(&mut self, duration: Duration) {
        self.samples.fill(None);
        let ms = i64::try_from(duration.as_millis()).unwrap_or(i64::MAX);
        self.resume_at = now_ms().saturating_add(ms);
    }

    pub fn pending(&self) -> Pending {
        self.journal.pending(&self.root)
    }

    pub fn recover(&mut self) -> io::Result<Pending> {
        self.handoff()
    }

    pub fn handoff(&mut self) -> io::Result<Pending> {
        self.samples.fill(None);
        self.gpu_retry = 0;
        self.gpu_errors = 0;
        self.journal.lock(&self.root)?;
        for row in self.journal.rows.clone() {
            if self.restore(&row)? {
                self.journal.set(&self.root, &row.path, None)?;
            }
        }
        self.startup = false;
        Ok(self.pending())
    }
}

use fs::Node;
use ledger::Observation;

enum Ownership {
    New,
    Confirmed,
    Pending,
}

impl Engine {
    fn can_apply(&mut self) -> io::Result<bool> {
        self.journal.lock(&self.root)?;
        Ok(!self.startup && !self.pending().blocked())
    }

    fn sync(&mut self, path: &str, n: Node) -> io::Result<Ownership> {
        let Some(row) = self.journal.get(path).cloned() else {
            return Ok(Ownership::New);
        };
        match row.observe(n) {
            Observation::Wait => Ok(Ownership::Pending),
            Observation::Lost => {
                self.journal.set(&self.root, path, None)?;
                // Never reuse either the old before or the old permission on a
                // replacement node. Require a new sample on the next patrol.
                Ok(if row.id == n.id { Ownership::New } else { Ownership::Pending })
            }
            Observation::Owned => {
                if row.until != 0 {
                    self.journal.set(&self.root, path, Some(row.confirmed()))?;
                }
                Ok(Ownership::Confirmed)
            }
        }
    }

    fn readback(&self, path: &str, original: Node, wait: bool) -> Option<Node> {
        let cpu = cpu::id(path).is_some();
        let read = || self.root.node(path).ok().filter(|n| {
            n.id == original.id && (!cpu || (1..=cpu::MAX).contains(&n.raw))
        });
        let mut got = read();
        if wait && cpu {
            for _ in 0..7 {
                if got.is_some_and(|n| n.raw != original.raw) {
                    break;
                }
                std::thread::sleep(Duration::from_millis(5));
                got = read();
            }
        }
        got
    }

    fn outcome(
        &mut self, path: &str, original: Node, target: i64, submitted: bool,
        decode: impl Fn(i64) -> Option<i64>,
    ) -> io::Result<Outcome> {
        let got = self.readback(path, original, submitted && cpu::id(path).is_some());
        let actual = got.and_then(|n| decode(n.raw));
        let status = if !submitted {
            Status::Rejected
        } else if let (Some(node), Some(hz)) = (got, actual) {
            let owner = self.sync(path, node)?;
            if hz < target {
                Status::Lower
            } else if hz == target && matches!(owner, Ownership::Confirmed) {
                Status::Applied
            } else if matches!(owner, Ownership::Pending) {
                Status::Pending
            } else {
                Status::Unconfirmed
            }
        } else {
            Status::Pending
        };
        Ok(Outcome { status, target, actual, submitted })
    }

    /// true means authorization is exhausted and the record may be retired.
    fn restore(&mut self, original: &Row) -> io::Result<bool> {
        if original.obsolete() {
            return Ok(true);
        }
        let Some(row) = original.prior() else { return Ok(true) };
        if &row != original {
            self.journal.set(&self.root, &row.path, Some(row.clone()))?;
        }
        if !row.valid() {
            return Ok(false);
        }
        let Ok(node) = self.root.node(&row.path) else { return Ok(false) };
        match row.observe(node) {
            Observation::Wait => return Ok(false),
            Observation::Lost => return Ok(true),
            Observation::Owned => {}
        }
        // Only the last confirmed request on the original node authorizes a
        // release. No policy percentage, hardware peak or cached owner does.
        let result = self.root.submit(&row.path, node, row.before, || {
            self.journal.checked(&self.root)?;
            if let Some(id) = cpu::id(&row.path) {
                cpu::release_check(&self.root, id, row.before)
            } else {
                gpu::release_check(&self.root, &row, node)
            }
        });
        if result.is_err() {
            return Ok(false);
        }
        let Some(got) = self.readback(&row.path, node, row.cpu) else { return Ok(false) };
        Ok(got.raw == row.before || (row.cpu && got.raw > row.wanted))
    }
}
