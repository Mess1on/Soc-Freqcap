// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0
//! Linux UAPI shared by LP64 x86_64 and arm64, including Android/bionic.
use crate::{errno, Result, N};
use libc::{EIO, EPROTO};
use std::arch::asm;
use std::mem::{size_of, zeroed};
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::ptr::{self, NonNull};
use std::sync::atomic::{AtomicU64, Ordering};

fn last_error() -> i32 {
    errno(std::io::Error::last_os_error())
}

fn check(ret: i32) -> Result<()> {
    if ret < 0 {
        Err(last_error())
    } else {
        Ok(())
    }
}

pub(crate) fn page_size() -> Result<usize> {
    // SAFETY: sysconf has no pointer parameters.
    let page = unsafe { libc::sysconf(libc::_SC_PAGESIZE) };
    valid_page(page)
}

fn valid_page(page: i64) -> Result<usize> {
    if (4096..=65536).contains(&page) && (page as usize).is_power_of_two() {
        Ok(page as usize)
    } else {
        Err(libc::ENOTSUP)
    }
}

pub(crate) fn clock() -> Result<u64> {
    // SAFETY: timespec is a plain C output struct, fully initialized on success.
    let mut ts: libc::timespec = unsafe { zeroed() };
    check(unsafe { libc::clock_gettime(libc::CLOCK_MONOTONIC, &mut ts) })?;
    Ok((ts.tv_sec as u64)
        .wrapping_mul(1_000_000_000)
        .wrapping_add(ts.tv_nsec as u64))
}

pub(crate) fn usage() -> (i64, i64) {
    // SAFETY: getrusage writes only this valid local struct. R3 defaults to zero.
    let mut r: libc::rusage = unsafe { zeroed() };
    unsafe { libc::getrusage(libc::RUSAGE_SELF, &mut r) };
    let us = (r.ru_utime.tv_sec + r.ru_stime.tv_sec) * 1_000_000
        + r.ru_utime.tv_usec
        + r.ru_stime.tv_usec;
    (us, r.ru_nvcsw)
}

pub(crate) fn readable(path: &std::ffi::CStr) -> bool {
    // SAFETY: path is NUL terminated for the duration of access().
    unsafe { libc::access(path.as_ptr(), libc::R_OK) == 0 }
}

pub(crate) fn wait(fd: i32, ms: i32) -> Result<bool> {
    let mut p = libc::pollfd { fd, events: libc::POLLIN, revents: 0 };
    // SAFETY: poll receives exactly one initialized pollfd; -1 is ignored.
    let count = unsafe { libc::poll(&mut p, 1, ms) };
    check(count)?;
    if count > 0 && p.revents & (libc::POLLNVAL | libc::POLLHUP | libc::POLLERR) != 0 {
        return Err(EIO);
    }
    Ok(count > 0)
}

pub(crate) fn epoll() -> Result<OwnedFd> {
    // SAFETY: passing only CLOEXEC; success transfers a fresh descriptor.
    let fd = unsafe { libc::epoll_create1(libc::EPOLL_CLOEXEC) };
    check(fd)?;
    Ok(unsafe { OwnedFd::from_raw_fd(fd) })
}

pub(crate) fn add(ep: &OwnedFd, fd: &OwnedFd, cpu: usize) -> Result<()> {
    let mut event = libc::epoll_event { events: libc::EPOLLIN as u32, u64: cpu as u64 };
    // SAFETY: the kernel copies one initialized native epoll_event.
    check(unsafe {
        libc::epoll_ctl(ep.as_raw_fd(), libc::EPOLL_CTL_ADD, fd.as_raw_fd(), &mut event)
    })
}

pub(crate) fn ready(ep: &OwnedFd) -> Result<()> {
    // SAFETY: zero is valid for both ABI layouts. Only the returned prefix is read.
    let mut events: [libc::epoll_event; N] = unsafe { zeroed() };
    let n = unsafe { libc::epoll_wait(ep.as_raw_fd(), events.as_mut_ptr(), N as i32, 0) };
    if n < 0 {
        return match last_error() {
            libc::EINTR => Ok(()),
            e => Err(e),
        };
    }
    for e in &events[..n as usize] {
        if e.events & (libc::EPOLLERR | libc::EPOLLHUP) as u32 != 0 {
            return Err(EIO);
        }
    }
    Ok(())
}

// PERF_ATTR_SIZE_VER0, no sample_id_all or context/register sampling.
#[repr(C)]
struct PerfAttr {
    kind: u32,
    size: u32,
    config: u64,
    period: u64,
    sample_type: u64,
    read_format: u64,
    flags: u64,
    wakeup: u32,
    bp_type: u32,
    config1: u64,
}
const _: () = assert!(size_of::<PerfAttr>() == 64);

impl PerfAttr {
    fn new(id: u32, raw: bool) -> Self {
        Self {
            kind: 2, // PERF_TYPE_TRACEPOINT
            size: 64,
            config: id.into(),
            period: raw.into(),
            sample_type: if raw { 1 << 10 } else { 0 }, // PERF_SAMPLE_RAW
            read_format: 0,
            flags: 1, // disabled until mmap/epoll or SET_BPF is complete
            wakeup: raw.into(),
            bp_type: 0,
            config1: 0,
        }
    }
}

// UAPI __NR_perf_event_open for the LP64 targets allowed in lib.rs.
#[cfg(target_arch = "x86_64")]
const SYS_PERF_EVENT_OPEN: libc::c_long = 298;
#[cfg(target_arch = "aarch64")]
const SYS_PERF_EVENT_OPEN: libc::c_long = 241;

pub(crate) fn perf(id: u32, cpu: usize, raw: bool) -> Result<OwnedFd> {
    let attr = PerfAttr::new(id, raw);
    // SAFETY: the 64-byte initialized attr lives across the syscall. No pid,
    // group or untrusted flags; the id and CPU are validated before this call.
    let fd = unsafe {
        libc::syscall(
            SYS_PERF_EVENT_OPEN,
            &attr as *const PerfAttr,
            -1_i64,
            cpu,
            -1_i64,
            8_u64, // PERF_FLAG_FD_CLOEXEC
        )
    } as i32;
    check(fd)?;
    // SAFETY: the successful syscall gives us exclusive ownership.
    Ok(unsafe { OwnedFd::from_raw_fd(fd) })
}

pub(crate) fn enable(fd: &OwnedFd, prog: Option<&OwnedFd>) -> Result<()> {
    if let Some(prog) = prog {
        // SAFETY: PERF_EVENT_IOC_SET_BPF is _IOW('$',8,u32) but takes a scalar
        // fd, not a pointer. Let libc infer the target-specific request type.
        check(unsafe { libc::ioctl(fd.as_raw_fd(), 0x4004_2408, prog.as_raw_fd()) })?;
    }
    // SAFETY: PERF_EVENT_IOC_ENABLE takes only scalar flags, here zero.
    check(unsafe { libc::ioctl(fd.as_raw_fd(), 0x2400, 0_i32) })
}

/// One owned mapping. Never expose a slice/reference over live ring bytes:
/// concurrent producer positions and busy words need atomic loads, and data
/// is readable only between publication and the consumer's release store.
pub(crate) struct Mapping {
    base: NonNull<u8>,
    len: usize,
    writable: bool,
}

// SAFETY: moving ownership transfers the sole consumer. There is no Sync
// implementation; no pointers or references escape the methods below.
unsafe impl Send for Mapping {}

impl Mapping {
    pub(crate) fn new(fd: &OwnedFd, len: usize, offset: usize, writable: bool) -> Result<Self> {
        Self::map(fd.as_raw_fd(), len, offset, writable, libc::MAP_SHARED)
    }

    fn map(fd: i32, len: usize, offset: usize, writable: bool, flags: i32) -> Result<Self> {
        let prot = libc::PROT_READ | if writable { libc::PROT_WRITE } else { 0 };
        // SAFETY: no fixed address and no executable mapping. The kernel
        // validates the file, offset and length. Track every successful map.
        let ptr = unsafe { libc::mmap(ptr::null_mut(), len, prot, flags, fd, offset as libc::off_t) };
        if ptr == libc::MAP_FAILED {
            return Err(last_error());
        }
        let Some(base) = NonNull::new(ptr.cast()) else {
            // SAFETY: address zero would be unusable as a Rust reference.
            unsafe { libc::munmap(ptr, len) };
            return Err(EIO);
        };
        Ok(Self { base, len, writable })
    }

    fn at(&self, offset: usize, width: usize) -> Result<*mut u8> {
        if offset > self.len || width > self.len - offset {
            return Err(EPROTO);
        }
        // SAFETY: bounds above, mapping is live and page aligned.
        Ok(unsafe { self.base.as_ptr().add(offset) })
    }

    pub(crate) fn cursor(&self, offset: usize) -> Result<u64> {
        if offset & 7 != 0 {
            return Err(EPROTO);
        }
        let ptr = self.at(offset, 8)?;
        // AtomicU64::from_ptr requires *writable* memory. The BPF producer
        // must remain PROT_READ. Use one aligned acquire load (also for the
        // tail); no nomem/readonly option, so this is a compiler barrier.
        let value: u64;
        // SAFETY: aligned 8-byte word in a live kernel page. x86 TSO provides
        // acquire on MOV; AArch64 uses LDAR. Neither writes to the mapping.
        unsafe {
            #[cfg(target_arch = "x86_64")]
            asm!("mov {}, qword ptr [{}]", out(reg) value, in(reg) ptr, options(nostack, preserves_flags));
            #[cfg(target_arch = "aarch64")]
            asm!("ldar {}, [{}]", out(reg) value, in(reg) ptr, options(nostack, preserves_flags));
        }
        Ok(value)
    }

    pub(crate) fn release(&mut self, offset: usize, value: u64) -> Result<()> {
        if !self.writable || offset & 7 != 0 {
            return Err(EPROTO);
        }
        let ptr = self.at(offset, 8)?;
        // SAFETY: as above, and writable by the unique consumer.
        unsafe { AtomicU64::from_ptr(ptr.cast()) }.store(value, Ordering::Release);
        Ok(())
    }

    pub(crate) fn header(&self, offset: usize) -> Result<u32> {
        if offset & 3 != 0 {
            return Err(EPROTO);
        }
        let ptr = self.at(offset, 4)?;
        let value: u32;
        // SAFETY: as in cursor(), but for the aligned 32-bit busy/length word.
        unsafe {
            #[cfg(target_arch = "x86_64")]
            asm!("mov {0:e}, dword ptr [{1}]", out(reg) value, in(reg) ptr, options(nostack, preserves_flags));
            #[cfg(target_arch = "aarch64")]
            asm!("ldar {0:w}, [{1}]", out(reg) value, in(reg) ptr, options(nostack, preserves_flags));
        }
        Ok(value)
    }

    pub(crate) fn copy(&self, offset: usize, out: &mut [u8]) -> Result<()> {
        let ptr = self.at(offset, out.len())?;
        // SAFETY: only called for committed fields, never over a live cursor.
        // Bounds checked; the caller's local buffer cannot alias our mapping.
        unsafe { ptr::copy_nonoverlapping(ptr, out.as_mut_ptr(), out.len()) };
        Ok(())
    }
}

impl Drop for Mapping {
    fn drop(&mut self) {
        // SAFETY: unique owner, exact address and length returned by mmap.
        unsafe { libc::munmap(self.base.as_ptr().cast(), self.len) };
    }
}

#[cfg(test)]
impl Mapping {
    pub(crate) fn fixture(len: usize) -> Self {
        Self::map(-1, len, 0, true, libc::MAP_PRIVATE | libc::MAP_ANONYMOUS).unwrap()
    }

    pub(crate) fn fill(&mut self, offset: usize, data: &[u8]) {
        assert!(self.writable);
        let to = self.at(offset, data.len()).unwrap();
        // SAFETY: exclusive access to an anonymous test page; bounds checked.
        unsafe { ptr::copy_nonoverlapping(data.as_ptr(), to, data.len()) };
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::mem::offset_of;

    #[test]
    fn page_constraints_and_perf_abi() {
        for page in [4096, 8192, 16384, 65536] {
            assert_eq!(valid_page(page), Ok(page as usize));
        }
        for page in [-1, 0, 2048, 4097, 131072] {
            assert_eq!(valid_page(page), Err(libc::ENOTSUP));
        }
        assert_eq!(offset_of!(PerfAttr, config), 8);
        assert_eq!(offset_of!(PerfAttr, sample_type), 24);
        assert_eq!(offset_of!(PerfAttr, flags), 40);
        assert_eq!(offset_of!(PerfAttr, wakeup), 48);
        let raw = PerfAttr::new(246, true);
        assert_eq!((raw.kind, raw.config, raw.flags), (2, 246, 1));
        assert_eq!((raw.period, raw.sample_type, raw.wakeup), (1, 1024, 1));
        let link = PerfAttr::new(246, false);
        assert_eq!((link.period, link.sample_type, link.wakeup), (0, 0, 0));
    }

    #[test]
    fn mapping_checks_range_alignment_and_protection() {
        let mut m = Mapping::fixture(4096);
        assert_eq!(m.release(8, 42), Ok(()));
        assert_eq!(m.cursor(8), Ok(42));
        assert_eq!(m.header(8), Ok(42));
        assert_eq!(m.cursor(4), Err(EPROTO));
        assert_eq!(m.header(3), Err(EPROTO));
        assert_eq!(m.release(4096, 1), Err(EPROTO));
        assert_eq!(m.copy(4095, &mut [0; 2]), Err(EPROTO));
        assert_eq!(m.copy(usize::MAX, &mut [0; 1]), Err(EPROTO));
        let mut ro = Mapping::map(-1, 4096, 0, false, libc::MAP_PRIVATE | libc::MAP_ANONYMOUS).unwrap();
        assert_eq!(ro.cursor(0), Ok(0));
        assert_eq!(ro.release(0, 1), Err(EPROTO));
    }
}
