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
struct Batch { cpus:u32, maximum:Option<u32>, mixed:bool }
impl Batch {
    fn record(&mut self,cpu:u32,maximum:u32){
        if cpu>=N as u32 || maximum==0 {self.mixed=true;return;}
        self.cpus|=1<<cpu;
        self.mixed|=self.maximum.is_some_and(|v|v!=maximum);
        self.maximum=Some(maximum);
    }
    fn only(&self,domain:u32,maximum:i64)->bool {
        !self.mixed && self.cpus!=0 && self.cpus & !domain==0
            && self.maximum.is_some_and(|v|i64::from(v)==maximum)
    }
}

#[derive(Default)]
struct State {
    slots: [Slot; N],
    // Per-drain diagnostics only. Even suppressed siblings invalidate an
    // equality proof. Never use these values to issue frequency requests.
    batch: Batch,
    error: i32,
    seen: u64,
    lost: u64,
}

impl State {
    fn filter(&mut self, cpu: u32, maximum: u32, now: u64, raw: bool) -> u32 {
        self.batch.record(cpu, maximum);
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
        self.state.batch = Batch::default();
        let mut mask = 0;
        if let Some(stream) = &mut self.stream {
            if let Err(e) = stream.drain(&mut self.state, &mut mask) {
                self.fault(e);
            }
        }
        mask
    }

    /// True only for an entire successfully drained, nonempty equal-value batch.
    pub fn repeated_only(&self,domain:u32,maximum:i64)->bool {
        self.stream.is_some() && self.state.batch.only(domain,maximum)
    }

    /// A complete, homogeneous batch of currently suppressed values only.
    /// Do not absorb above-goal events throttled by GAP, unknown or busy rings.
    pub fn below_threshold_batch(&self)->bool {
        let b=&self.state.batch;
        let Some(value)=b.maximum else{return false};
        self.stream.is_some() && !b.mixed && b.cpus!=0 && value>0 &&
            self.state.slots.iter().enumerate().all(|(i,s)|b.cpus&(1<<i)==0 || s.goal>=value)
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

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Read;
    use std::os::unix::net::UnixStream;

    #[test]
    fn disabled_invalid_and_double_stop_never_open_a_tracepoint() {
        let mut e = Events::start(0);
        e.target(1, 100);
        assert_eq!((e.backend(), e.fd(), e.drain(), e.error()), (0, -1, 0, 0));
        e.stop();
        e.stop();
        for mode in [-1, 4, i32::MAX] {
            let e = Events::start(mode);
            assert_eq!((e.fd(), e.backend(), e.error()), (-1, 0, libc::EINVAL));
        }
    }

    #[test]
    fn requested_and_actual_backends_do_not_share_numbering() {
        for (mode, fail_bpf, fail_perf, calls, expected) in [
            (1, false, false, "b", (Some(1), 0)),
            (1, true, false, "bp", (Some(2), libc::EPERM)),
            (1, true, true, "bp", (None, libc::EACCES)),
            (2, true, false, "b", (None, libc::EPERM)),
            (3, false, true, "p", (None, libc::EACCES)),
            (3, false, false, "p", (Some(2), 0)),
        ] {
            let mut path = String::new();
            let got = select(mode, |bpf| {
                path.push(if bpf { 'b' } else { 'p' });
                if bpf && fail_bpf {
                    Err(libc::EPERM)
                } else if !bpf && fail_perf {
                    Err(libc::EACCES)
                } else {
                    Ok(if bpf { 1 } else { 2 })
                }
            });
            assert_eq!(got, expected);
            assert_eq!(path, calls);
        }
    }

    #[test]
    fn batch_identity_includes_events_filtered_by_gap(){
        let mut s=State::default(); s.slots[0].goal=1000;
        assert!(!s.batch.only(1,2000));assert_eq!(s.filter(0,2000,10,true),1);
        assert_eq!(s.filter(0,2000,11,true),0);assert!(s.batch.only(1,2000));
        assert_eq!(s.filter(0,3000,12,true),0);assert!(!s.batch.only(1,2000));
        assert!(!s.batch.only(1,3000));s.batch=Batch::default();
        s.filter(0,2000,13,true);s.filter(6,2000,13,true);assert!(!s.batch.only(1,2000));
        s.filter(17,2000,14,true);assert!(!s.batch.only(u32::MAX,2000));
    }

    #[test]
    fn r3_threshold_coalescing_and_independent_cpu_masks() {
        let mut state = State::default();
        state.slots[6].goal = 2_112_000;
        assert_eq!(state.filter(6, 2_112_000, 1, true), 0);
        assert_eq!(state.filter(6, 4_396_800, 2, true), 64);
        assert_eq!(state.filter(6, 4_396_800, GAP + 1, true), 0);
        assert_eq!(state.filter(6, 4_396_800, GAP + 2, true), 64);
        assert_eq!(state.filter(0, 4_396_800, 3, true), 0);
        assert_eq!(state.filter(u32::MAX, u32::MAX, 4, true), 0);
        assert_eq!((state.seen, state.lost), (3, 0));
        state.slots[15].goal = 1;
        assert_eq!(state.filter(15, 2, GAP + 2, false), 0x8000);
        assert_eq!(state.seen, 3);
        state.counts([8, 2]);
        assert_eq!((state.seen, state.lost, state.error), (8, 2, libc::ENOBUFS));
    }

    #[test]
    fn single_bpf_attachment_and_all_perf_sources_follow_hotplug() {
        let mut sources = [None; N];
        reconcile(&mut sources, 0b110, true, Ok).unwrap();
        assert_eq!(sources[1], Some(1));
        assert_eq!(sources[2], None);
        reconcile(&mut sources, 0b111, true, |_| Err(libc::EEXIST)).unwrap();
        assert_eq!(sources[0], None);
        reconcile(&mut sources, 0b101, true, Ok).unwrap();
        assert_eq!(&sources[..3], &[Some(0), None, None]);
        reconcile(&mut sources, 0b111, false, Ok).unwrap();
        assert_eq!(&sources[..3], &[Some(0), Some(1), Some(2)]);
        reconcile(&mut sources, 0b010, false, Ok).unwrap();
        assert_eq!(&sources[..3], &[None, Some(1), None]);
        assert_eq!(reconcile(&mut sources, 0b011, false, |_| Err(libc::EIO)), Err(libc::EIO));
    }

    // No sysfs discovery, attachment or kernel event generation. The socket
    // peer observes closure without relying on potentially reused fd numbers.
    fn fixture() -> (Events, UnixStream) {
        let (fd, peer) = UnixStream::pair().unwrap();
        peer.set_nonblocking(true).unwrap();
        let mut sources = std::array::from_fn(|_| None);
        sources[1] = Some(Source { meta: None, _fd: fd.into() });
        let stream = Stream {
            sources,
            driver: Driver::Perf(sys::epoll().unwrap()),
            layout: Layout { id: 246, cpu: 16, maximum: 12 },
            page: 4096,
            check_at: u64::MAX,
        };
        (Events { stream: Some(stream), state: State::default() }, peer)
    }

    #[test]
    fn zero_mask_does_not_imply_an_ignorable_batch(){
        let (mut e,_peer)=fixture();e.target(0,900);assert!(!e.below_threshold_batch());
        assert_eq!(e.state.filter(0,900,1,true),0);assert!(e.below_threshold_batch());
        e.state.filter(1,900,1,true);assert!(!e.below_threshold_batch());
        e.state.batch=Batch::default();e.state.filter(0,1200,2,true);
        e.state.batch=Batch::default();assert_eq!(e.state.filter(0,1200,3,true),0);assert!(!e.below_threshold_batch());
        e.state.batch=Batch::default();e.state.filter(0,700,4,true);e.state.filter(0,900,4,true);assert!(!e.below_threshold_batch());
        e.state.batch=Batch::default();e.state.filter(0,700,5,true);e.stop();assert!(!e.below_threshold_batch());
    }
    #[test]
    fn stop_or_drop_closes_sources_and_resets_thresholds() {
        for explicit in [true, false] {
            let (mut e, mut peer) = fixture();
            e.target(-1, 90);
            e.target(16, 90);
            e.target(6, 90);
            assert_eq!(e.state.filter(6, 91, 1, true), 64);
            e.target(6, 90);
            assert_eq!(e.state.filter(6, 91, 2, true), 0);
            e.target(6, 80);
            assert_eq!(e.state.filter(6, 91, 3, true), 64);
            if explicit {
                e.stop();
                assert_eq!((e.fd(), e.backend(), e.seen()), (-1, 0, 3));
                assert_eq!(e.state.filter(6, 91, GAP + 3, true), 0);
                assert_eq!(peer.read(&mut [0u8; 1]).unwrap(), 0);
            }
            drop(e);
            assert_eq!(peer.read(&mut [0u8; 1]).unwrap(), 0);
        }
    }

    #[test]
    fn corrupted_snapshot_keeps_prior_mask_then_closes_stream() {
        let (mut e, mut peer) = fixture();
        e.target(6, 90);
        let mut map = Mapping::fixture(8192);
        map.release(1024, 40).unwrap();
        map.fill(4096, &9u32.to_ne_bytes());
        map.fill(4096 + 6, &32u16.to_ne_bytes());
        map.fill(4096 + 8, &20u32.to_ne_bytes());
        map.fill(4096 + 24, &100u32.to_ne_bytes());
        map.fill(4096 + 28, &6u32.to_ne_bytes());
        e.stream.as_mut().unwrap().sources[1].as_mut().unwrap().meta = Some(map);
        assert_eq!(e.drain(), 64);
        assert_eq!((e.fd(), e.error(), e.seen(), e.lost()), (-1, libc::EPROTO, 1, 1));
        assert_eq!(peer.read(&mut [0u8; 1]).unwrap(), 0);
        assert_eq!(e.drain(), 0);
        e.state.lost = u64::MAX;
        e.fault(0);
        assert_eq!((e.error(), e.lost()), (libc::EIO, u64::MAX));
    }
}
