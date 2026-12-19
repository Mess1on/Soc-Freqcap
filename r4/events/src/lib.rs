// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0
//! Single-consumer R3 CPU ceiling observer. A mask requests a fresh readback;
//! it is neither authority nor a value for a frequency change. The scheduler
//! owns patrol, downgrade after a live fault, and backoff.
#![deny(unsafe_op_in_unsafe_fn)]

#[cfg(not(all(
    any(target_os = "android", target_os = "linux"),
    any(target_arch = "aarch64", target_arch = "x86_64"),
    target_pointer_width = "64",
    target_endian = "little"
)))]
compile_error!("sf-events requires little-endian LP64 x86_64 or arm64 Linux/Android");

mod bpf;
mod cli;
mod ring;
mod schema;
mod sys;

pub use cli::probe;
use bpf::Bpf;
use schema::Layout;
use std::os::fd::{AsRawFd, OwnedFd};
use sys::Mapping;

const N: usize = 16;
const GAP: u64 = 150_000_000;
const ONLINE_NS: u64 = 2_000_000_000;
type Result<T> = std::result::Result<T, i32>;

fn errno(err: std::io::Error) -> i32 {
    err.raw_os_error().unwrap_or(libc::EIO)
}

fn now() -> u64 {
    sys::clock().unwrap_or(0)
}

#[derive(Default, Clone, Copy)]
struct Slot {
    goal: u32,
    at: u64,
}

#[derive(Default)]
struct State {
    slots: [Slot; N],
    error: i32,
    seen: u64,
    lost: u64,
}

impl State {
    fn filter(&mut self, cpu: u32, maximum: u32, now: u64, raw: bool) -> u32 {
        let Some(slot) = self.slots.get_mut(cpu as usize) else {
            return 0;
        };
        if slot.goal == 0 || maximum <= slot.goal {
            return 0;
        }
        if raw {
            self.seen = self.seen.wrapping_add(1);
        }
        if slot.at != 0 && now.wrapping_sub(slot.at) < GAP {
            return 0;
        }
        slot.at = now;
        1 << cpu
    }

    fn counts(&mut self, [seen, lost]: [u64; 2]) {
        if lost > self.lost {
            self.error = libc::ENOBUFS;
        }
        self.seen = seen;
        self.lost = lost;
    }
}

enum Driver {
    Bpf(Bpf),
    Perf(OwnedFd),
}

struct Source {
    meta: Option<Mapping>,
    _fd: OwnedFd,
}

struct Stream {
    // Drop perf sources before releasing the program and its maps.
    sources: [Option<Source>; N],
    driver: Driver,
    layout: Layout,
    page: usize,
    check_at: u64,
}

fn reconcile<T>(
    sources: &mut [Option<T>; N],
    online: u32,
    shared: bool,
    mut attach: impl FnMut(usize) -> Result<T>,
) -> Result<()> {
    // A tracepoint program is in a shared program array: keep one online
    // attachment, not one per CPU. cpu_id is the *reported* target CPU.
    for (cpu, source) in sources.iter_mut().enumerate() {
        if online & (1 << cpu) == 0 {
            *source = None;
        }
    }
    if shared && sources.iter().any(Option::is_some) {
        return Ok(());
    }
    for (cpu, source) in sources.iter_mut().enumerate() {
        if online & (1 << cpu) != 0 && source.is_none() {
            *source = Some(attach(cpu)?);
            if shared {
                break;
            }
        }
    }
    Ok(())
}

impl Driver {
    fn attach(&self, layout: Layout, page: usize, cpu: usize) -> Result<Source> {
        let fd = sys::perf(layout.id, cpu, matches!(self, Self::Perf(_)))?;
        let meta = match self {
            Self::Bpf(bpf) => {
                sys::enable(&fd, Some(&bpf.prog))?;
                None
            }
            Self::Perf(ep) => {
                let map = Mapping::new(&fd, 2 * page, 0, true)?;
                ring::validate(&map, page)?;
                sys::add(ep, &fd, cpu)?;
                sys::enable(&fd, None)?;
                Some(map)
            }
        };
        Ok(Source { meta, _fd: fd })
    }
}

impl Stream {
    fn begin(page: usize, layout: Layout, bpf: bool) -> Result<Self> {
        let driver = if bpf {
            Driver::Bpf(Bpf::new(page, layout)?)
        } else {
            Driver::Perf(sys::epoll()?)
        };
        let mut stream = Self {
            sources: std::array::from_fn(|_| None),
            driver,
            layout,
            page,
            check_at: 0,
        };
        stream.online(now())?;
        Ok(stream)
    }

    fn online(&mut self, at: u64) -> Result<()> {
        if at != 0 && at < self.check_at {
            return Ok(());
        }
        self.check_at = at.wrapping_add(ONLINE_NS);
        reconcile(
            &mut self.sources,
            schema::online()?,
            matches!(self.driver, Driver::Bpf(_)),
            |cpu| self.driver.attach(self.layout, self.page, cpu),
        )
    }

    fn target(&mut self, state: &mut State, cpu: usize, goal: u32) -> Result<()> {
        if cpu == 0 {
            self.online(now())?;
        }
        let slot = &mut state.slots[cpu];
        if slot.goal != goal {
            *slot = Slot { goal, at: 0 };
            if let Driver::Bpf(bpf) = &self.driver {
                bpf.target(cpu as u32, goal)?;
            }
        }
        Ok(())
    }

    fn drain(&mut self, state: &mut State, mask: &mut u32) -> Result<()> {
        let now = now();
        match &mut self.driver {
            Driver::Bpf(bpf) => {
                ring::bpf(&mut bpf.consumer, &bpf.producer, self.page, state, mask, now)?;
                state.counts(bpf.counts()?);
            }
            Driver::Perf(ep) => {
                sys::ready(ep)?;
                for source in self.sources.iter_mut().flatten() {
                    if let Some(map) = &mut source.meta {
                        ring::perf(map, self.page, self.layout, state, mask, now)?;
                    }
                }
            }
        }
        self.online(now)
    }
}

// A successful auto fallback retains the first errno. If both fail the
// second errno wins. Never retry another backend under a forced selection.
fn select<T>(mode: i32, mut begin: impl FnMut(bool) -> Result<T>) -> (Option<T>, i32) {
    let mut error = 0;
    if mode != 3 {
        match begin(true) {
            Ok(stream) => return (Some(stream), 0),
            Err(e) if mode == 2 => return (None, e),
            Err(e) => error = e,
        }
    }
    match begin(false) {
        Ok(stream) => (Some(stream), error),
        Err(e) => (None, e),
    }
}

/// Owns all descriptors, maps, attachment lifetimes and counters. Moving it
/// transfers ownership; dropping it also closes a partially drained stream.
pub struct Events {
    stream: Option<Stream>,
    state: State,
}

impl Events {
    /// Modes: 0 off (poll in caller), 1 auto, 2 eBPF only, 3 perf only.
    pub fn start(mode: i32) -> Self {
        let (stream, error) = match mode {
            0 => (None, 0),
            1..=3 => match sys::page_size().and_then(|p| schema::discover().map(|s| (p, s))) {
                Ok((page, layout)) => select(mode, |bpf| Stream::begin(page, layout, bpf)),
                Err(e) => (None, e),
            },
            _ => (None, libc::EINVAL),
        };
        Self { stream, state: State { error, ..State::default() } }
    }

    /// 0 off/unavailable, 1 eBPF, 2 perf. Polling is a scheduler policy.
    pub fn backend(&self) -> i32 {
        match self.stream.as_ref().map(|s| &s.driver) {
            Some(Driver::Bpf(_)) => 1,
            Some(Driver::Perf(_)) => 2,
            None => 0,
        }
    }

    /// Borrowed readiness descriptor, or -1. Do not close or read this fd.
    pub fn fd(&self) -> i32 {
        match self.stream.as_ref().map(|s| &s.driver) {
            Some(Driver::Bpf(bpf)) => bpf.ring.as_raw_fd(),
            Some(Driver::Perf(ep)) => ep.as_raw_fd(),
            None => -1,
        }
    }

    /// Change an observation threshold, not hardware. A zero goal disables it.
    pub fn target(&mut self, cpu: i32, max_khz: u32) {
        if cpu as usize >= N {
            return;
        }
        if let Some(stream) = &mut self.stream {
            if let Err(e) = stream.target(&mut self.state, cpu as usize, max_khz) {
                self.fault(e);
            }
        }
    }

    /// One bounded snapshot per source. Preserve already accepted bits even
    /// if the rest is malformed; runtime failure closes the stream immediately.
    pub fn drain(&mut self) -> u32 {
        let mut mask = 0;
        if let Some(stream) = &mut self.stream {
            if let Err(e) = stream.drain(&mut self.state, &mut mask) {
                self.fault(e);
            }
        }
        mask
    }

    pub fn error(&self) -> i32 {
        self.state.error
    }

    pub fn seen(&self) -> u64 {
        self.state.seen
    }

    pub fn lost(&self) -> u64 {
        self.state.lost
    }

    fn fault(&mut self, error: i32) {
        self.state.error = if error == 0 { libc::EIO } else { error };
        self.state.lost = self.state.lost.saturating_add(1);
        self.stop();
    }

    /// Idempotent. Last errno and cumulative counters stay readable.
    pub fn stop(&mut self) {
        self.stream = None;
        self.state.slots = [Slot::default(); N];
    }
}
