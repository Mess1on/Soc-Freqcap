// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0
//! Single-writer R3 Max transactions. CPU units are kHz; GPU units are Hz.
//! `Engine::new(root)` reads, never restores. `root` is an absolute filesystem
//! root: exactly `/` in production, or an isolated mirror containing `sys/`,
//! `proc/`, `dev/` etc. in tests. Never source it from config, CLI or env.
//! Only the daemon holding socfreqd.lock may call mutating methods. The first
//! mutation also locks the private journal directory until Engine is dropped.
//!
//! 1. Call `recover()`/`handoff()` at startup. Rows carry the boot UUID in
//!    which their `before` baseline was captured: another boot retires them
//!    without a write; `handoff_report()` classifies matched/released rows.
//! 2. Use `topology()`, `cpu(id)`, `gpu()` for read-only sampling. In normal
//!    state only, pass each fresh policy ceiling to `apply_cpu(id, khz)` or
//!    `apply_gpu(hz)`. One write at most; never pass a Cur sample as a cap.
//!    Re-evaluate Pending on the next patrol (>=210 ms for baseline checks).
//!    The second member returned by `gpu_display()` is the read-only answer for a UI frame: the
//!    ceiling backed by the limit node (or gpufreqv2's combined ceiling), or
//!    `None` when the frame holds no such evidence. It never authorizes a
//!    write and is never a goal, hardware peak or instantaneous clock.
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
mod settle;

pub use cpu::{CpuSnapshot, Policy};
pub use gpu::{GpuAxis, GpuSnapshot, GpuUi, ObservedGpu};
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

/// Last non-empty handoff's row outcomes. `submitted` rows are still journaled
/// and count as settling; `unresolved` covers rows retained for other reasons.
/// Retired rows are no longer in the journal. Counters are per Engine process.
#[derive(Default, Debug, Clone, Copy, PartialEq, Eq)]
pub struct HandoffReport {
    pub submitted: u32,
    pub matched: u32,
    pub external_overridden: u32,
    pub released: u32,
    pub stale_boot: u32,
    pub unresolved: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Receipt { Matched, ExternalOverridden, Released, StaleBoot }

enum Release {
    Retired(Receipt),
    Pending { submitted: bool },
}

impl HandoffReport {
    fn add(&mut self, receipt: Receipt) {
        let slot = match receipt {
            Receipt::Matched => &mut self.matched,
            Receipt::ExternalOverridden => &mut self.external_overridden,
            Receipt::Released => &mut self.released,
            Receipt::StaleBoot => &mut self.stale_boot,
        };
        *slot = slot.saturating_add(1);
    }
    fn pending(&mut self, submitted: bool) {
        let slot = if submitted { &mut self.submitted } else { &mut self.unresolved };
        *slot = slot.saturating_add(1);
    }
}

pub struct Engine {
    root: Root,
    journal: Journal,
    startup: bool,
    context: Option<u64>,
    tracks: [cpu::track::Track;16],
    screen_off: bool,
    resume_at: i64,
    samples: [Option<cpu::Sample>; 16],
    confirming: [Option<Policy>; 16],
    cpu_gate: [&'static str;16],
    observed_max: [Option<i64>;16],
    vote_nodes: [Option<(fs::Node, String)>;16],
    expired: [Option<cpu::Expired>;16],
    fqm_deferred: u64,
    denied_siblings: cpu::DeniedSiblings,
    gpu_retry: i64,
    gpu_errors: u8,
    handoff: HandoffReport,
    cooling:settle::Cooling,
}

impl Engine {
    pub fn new(root: &Path) -> io::Result<Self> {
        let root = Root::new(root)?;
        let journal = Journal::load(&root)?;
        if root.is_live() && journal.boot.is_none() {
            return Err(io::Error::new(io::ErrorKind::InvalidData, "boot_id unavailable"));
        }
        Ok(Self {
            cooling:Default::default(), context:None, tracks:Default::default(), startup: !journal.rows.is_empty(), root, journal,
            screen_off: false, resume_at: 0, samples: [None; 16], confirming:Default::default(),
            cpu_gate: ["-";16],observed_max: [None;16], vote_nodes:Default::default(), expired:Default::default(),denied_siblings:Default::default(),fqm_deferred:0, gpu_retry: 0, gpu_errors: 0, handoff: HandoffReport::default(),
        })
    }

    /// Receipts for the last non-empty handoff while this Engine is alive.
    pub fn handoff_report(&self) -> HandoffReport {
        self.handoff
    }

    // Gate off-screen patrols by a pre-existing confirmed request per axis.
    /// Last Max actually read at patrol entry. Diagnostic only, consumed once.
    pub fn cpu_gate(&self,id:u32)->&'static str {
        self.cpu_gate.get(id as usize).copied().unwrap_or("-")
    }
    pub fn clear_patrol_diagnostics(&mut self) {
        self.denied_siblings.begin();
        self.cpu_gate.fill("-"); self.observed_max.fill(None);
    }
    pub fn take_patrol_max(&mut self,id:usize)->Option<i64> {
        self.denied_siblings=Default::default();
        self.observed_max.get_mut(id)?.take()
    }
    pub fn has_cpu_record(&self,id:u32)->bool {
        self.journal.rows.iter().any(|r|r.cpu && cpu::id(&r.path)==Some(id))
    }
    pub fn owns_cpu_request(&self, id:u32)->bool {
        self.journal.rows.iter().any(|r|r.cpu && cpu::id(&r.path)==Some(id) && r.valid() && r.until==0)
    }
    pub fn owns_gpu_request(&self)->bool {
        self.journal.rows.iter().any(|r|!r.cpu && r.valid() && r.until==0)
    }
    pub fn clear_expired(&mut self){self.expired.fill(None);self.denied_siblings=Default::default();}
    /// Cancel only volatile evidence; never discard a live restoration record.
    pub fn reset_cpu_observations(&mut self) {
        self.clear_expired();
        self.samples.fill(None); self.confirming.fill(None);
        self.vote_nodes.fill(None);
    }
    pub fn forget_cpu_observation(&mut self,id:usize) {
        if id<16 { self.tracks[id].interrupt(); self.samples[id]=None; self.confirming[id]=None; self.vote_nodes[id]=None; self.expired[id]=None; }
    }
    pub fn fqm_deferred(&self)->u64{self.fqm_deferred}
    pub fn set_screen_off(&mut self, off: bool) {
        if self.screen_off != off {
            self.cooling.clear();
            self.clear_expired();
            self.samples.fill(None); self.confirming.fill(None);
        }
        self.screen_off = off;
    }

    pub fn defer_cpu(&mut self, duration: Duration) {
        self.clear_expired();
        self.samples.fill(None); self.confirming.fill(None);
        let ms = i64::try_from(duration.as_millis()).unwrap_or(i64::MAX);
        self.resume_at = now_ms().saturating_add(ms);
    }

    /// Row presence only, not evidence of ownership or permission to submit.
    pub fn has_records(&self) -> bool {
        !self.journal.rows.is_empty()
    }

    pub fn pending(&self) -> Pending {
        self.journal.pending(&self.root)
    }

    pub fn recover(&mut self) -> io::Result<Pending> {
        self.handoff()
    }

    pub fn handoff(&mut self) -> io::Result<Pending> {
        self.cooling.clear();
        self.drain(false)
    }
    /// Only for a verified passive screen-off release. Never for shutdown,
    /// recovery, reconfiguration, games, charge changes or a standby lease.
    pub fn dark_handoff(&mut self)->io::Result<Pending>{
        if !self.screen_off || self.startup {return self.handoff();}
        self.drain(true)
    }
    fn drain(&mut self,quiet:bool)->io::Result<Pending>{
        self.clear_expired();
        self.samples.fill(None); self.confirming.fill(None);
        self.gpu_retry = 0;
        self.gpu_errors = 0;
        self.journal.lock(&self.root)?;
        let rows = self.journal.rows.clone();
        let quiet=quiet && rows.len()==1 && rows[0].cpu;
        if !quiet {self.cooling.clear();}
        if !rows.is_empty() {
            let mut report = HandoffReport::default();
            for row in rows {
                match self.restore_impl(&row,true,quiet)? {
                    Release::Retired(receipt) => {
                        self.cooling.clear();
                        self.journal.set(&self.root, &row.path, None)?;
                        report.add(receipt);
                    }
                    Release::Pending { submitted } => {
                        if !submitted { self.cooling.clear(); }
                        report.pending(submitted);
                    },
                }
            }
            self.handoff = report;
        }
        self.forget_positions();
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
        self.cooling.clear();
        self.journal.lock(&self.root)?;
        Ok(!self.startup && !self.journal.blocked(&self.root))
    }

    fn sync(&mut self, path: &str, n: Node) -> io::Result<Ownership> {
        let Some(row) = self.journal.get(path) else {
            return Ok(Ownership::New);
        };
        match row.observe(n) {
            Observation::Wait => {
                // A lower external clamp is not our request. Retire only a valid
                // same-node CPU row, never an unresolved old readback.
                if cpu::id(path).is_some() && self.context.is_some() && row.valid()
                    && row.id==n.id && row.masked(n.raw) && !row.awaiting_readback(n) {
                    self.journal.set(&self.root,path,None)?;
                    return Ok(Ownership::New);
                }
                Ok(Ownership::Pending)
            },
            Observation::Lost => {
                let replaced = row.id != n.id;
                self.journal.set(&self.root, path, None)?;
                // A replacement node requires a new observation on the next patrol.
                Ok(if replaced { Ownership::Pending } else { Ownership::New })
            }
            Observation::Owned => {
                if row.until != 0 {
                    self.journal.set(&self.root, path, Some(row.clone().confirmed()))?;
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
        let got = self.readback(path, original, submitted);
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

    /// Retired means authorization is exhausted and the record may be removed.
    /// Drain mode classifies external overwrites and boot generations for the
    /// handoff receipt; withdrawal mode keeps the old conservative behavior.
    fn restore(&mut self, original: &Row, draining: bool) -> io::Result<Release> {
        self.cooling.clear();
        self.restore_impl(original,draining,false)
    }
    fn restore_impl(&mut self, original:&Row, draining:bool, quiet:bool)->io::Result<Release>{
        if original.obsolete() {
            return Ok(Release::Retired(Receipt::Released));
        }
        if draining {
            if let Some(want) = original.boot {
                match self.journal.boot {
                    Some(now) if now == want => {}
                    Some(_) => return Ok(Release::Retired(Receipt::StaleBoot)),
                    None => return Ok(Release::Pending { submitted: false }),
                }
            }
        }
        let Some(row) = original.prior() else {
            return Ok(Release::Retired(Receipt::Released));
        };
        if &row != original {
            self.journal.set(&self.root, &row.path, Some(row.clone()))?;
        }
        if !row.valid() {
            return Ok(Release::Pending { submitted: false });
        }
        let Ok(node) = self.root.node(&row.path) else {
            return Ok(Release::Pending { submitted: false });
        };
        if row.cpu && !(1..=cpu::MAX).contains(&node.raw) {
            return Ok(Release::Pending { submitted: false });
        }
        if draining && node.id != row.id {
            // A replaced node no longer carries our value or identity.
            return Ok(Release::Retired(Receipt::Released));
        }
        // A delayed exact baseline readback is a match, not another store.
        if quiet && node.raw==row.before && self.cooling.previous_send(&row,node) {
            return Ok(Release::Retired(Receipt::Matched));
        }
        match row.observe(node) {
            Observation::Wait if draining => {
                if row.awaiting_readback(node) {
                    return Ok(Release::Pending { submitted: true });
                }
                if row.masked(node.raw) {
                    // A same-identity value below our own request is an external
                    // clamp (thermal/vendor). Never raise it to our old baseline.
                    return Ok(Release::Retired(Receipt::ExternalOverridden));
                }
                return Ok(Release::Pending { submitted: false });
            }
            Observation::Wait => return Ok(Release::Pending { submitted: false }),
            Observation::Lost if draining => {
                return Ok(Release::Retired(Receipt::ExternalOverridden));
            }
            Observation::Lost => return Ok(Release::Retired(Receipt::Released)),
            Observation::Owned => {}
        }
        if quiet && self.cooling.armed() && self.skip_repeat(&row,node,settle::now_ms()) {
            return Ok(Release::Pending{submitted:true});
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
            return Ok(Release::Pending { submitted: false });
        }
        if draining && row.cpu {self.cooling.writes=self.cooling.writes.saturating_add(1);}
        let Some(got) = self.readback(&row.path, node, row.cpu) else {
            self.cooling.clear();
            return Ok(Release::Pending { submitted: draining });
        };
        if draining {
            return Ok(if got.raw == row.before {
                Release::Retired(Receipt::Matched)
            } else if got.raw == row.wanted {
                if quiet && got==node && self.journal.checked(&self.root).is_ok() {
                    self.remember_repeat(&row,node,settle::now_ms());
                } else { self.cooling.clear(); }
                // The complete write returned but the old requested value is
                // still visible: keep it as a submitted, unresolved row.
                Release::Pending { submitted: true }
            } else {
                // Any other same-identity value after our write was supplied
                // by an external owner (including a lower thermal/vendor cap).
                Release::Retired(Receipt::ExternalOverridden)
            });
        }
        Ok(if got.raw == row.before || (row.cpu && got.raw > row.wanted) {
            Release::Retired(Receipt::Matched)
        } else {
            Release::Pending { submitted: true }
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs as files;
    use std::os::unix::fs::DirBuilderExt;

    // Exercise actual opened descriptors and durable stages without shipping
    // a test hook or any production path/command override.
    #[test]
    fn write_race_and_unavailable_readback_preserve_authority() -> io::Result<()> {
        const PATH: &str = "/sys/devices/system/cpu/cpufreq/policy0/scaling_max_freq";
        let dir = std::env::temp_dir().join(format!("sf-race-{}-{}", std::process::id(), now_ms()));
        files::DirBuilder::new().mode(0o700).create(&dir)?;
        let base = dir.canonicalize()?;
        let max = base.join(&PATH[1..]);
        let saved = base.join("dev/soc_freqcap/caps.saved");
        files::create_dir_all(max.parent().unwrap())?;
        files::write(max.with_file_name("scaling_min_freq"), "400")?;
        files::write(&max, "2000")?;
        let mut e = Engine::new(&base)?;
        e.recover()?;
        let n = e.root.node(PATH)?;
        let submitted = e.journal.submit(&e.root, PATH, n, 1600, || {
            assert!(files::read_to_string(&saved)?.ends_with(" P\n"));
            files::write(&max, "1600") // another writer supplied the wanted value
        })?;
        assert!(!submitted);
        assert!(!saved.exists());
        assert!(e.handoff()?.is_empty());
        assert_eq!(files::read_to_string(&max)?, "1600");

        files::write(&max, "2000")?;
        assert!(e.journal.submit(&e.root, PATH, n, 1600, || Ok(()))?);
        let offline = base.join("detached");
        files::rename(&max, &offline)?;
        let result = e.outcome(PATH, n, 1600, true, Some)?;
        assert_eq!(result.status, Status::Pending);
        assert_eq!(result.actual, None);
        assert_eq!(e.pending().settling, 1);
        assert!(!files::read_to_string(&saved)?.ends_with(" P\n"));
        files::rename(&offline, &max)?;
        let current = e.root.node(PATH)?;
        assert!(matches!(e.sync(PATH, current)?, Ownership::Confirmed));
        let previous = files::read_to_string(&saved)?;
        assert!(!e.journal.submit(&e.root, PATH, current, 1200, || {
            Err(io::ErrorKind::PermissionDenied.into())
        })?);
        assert_eq!(files::read_to_string(&saved)?, previous);
        assert!(e.handoff()?.is_empty());
        assert_eq!(files::read_to_string(&max)?, "2000\n");
        drop(e);
        files::remove_dir_all(dir)
    }
}
