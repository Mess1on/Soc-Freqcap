// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0
//! R3's fixed tracepoint filter. No pinning, program discovery, arbitrary
//! loads, or event selection. Keys 0..15 hold goals, key 16 holds totals.
use crate::schema::Layout;
use crate::sys::Mapping;
use crate::{errno, Result, GAP, N};
use std::mem::size_of;
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};

// UAPI __NR_bpf. Older bionic libc bindings omit this syscall constant.
#[cfg(target_arch = "x86_64")]
const SYS_BPF: libc::c_long = 321;
#[cfg(target_arch = "aarch64")]
const SYS_BPF: libc::c_long = 280;

const MAP_CREATE: u32 = 0;
const MAP_LOOKUP_ELEM: u32 = 1;
const MAP_UPDATE_ELEM: u32 = 2;
const PROG_LOAD: u32 = 5;
const ARRAY: u32 = 2;
const RINGBUF: u32 = 27;
const TRACEPOINT: u32 = 5;
const LICENSE: &[u8] = b"PolyForm-Noncommercial-1.0.0\0";

#[repr(C)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct Insn {
    op: u8,
    regs: u8,
    off: i16,
    imm: i32,
}
const _: () = assert!(size_of::<Insn>() == 8);

fn ins(op: u8, dst: u8, src: u8, off: i16, imm: i32) -> Insn {
    Insn { op, regs: dst | (src << 4), off, imm }
}

fn mov(dst: u8, src: u8) -> Insn {
    ins(0xbf, dst, src, 0, 0)
}

fn constant(dst: u8, value: i32) -> Insn {
    ins(0xb7, dst, 0, 0, value)
}

fn call(helper: i32) -> Insn {
    ins(0x85, 0, 0, 0, helper)
}

// -1 is a temporary branch label, fixed up to the common return below.
fn map_and_stack(code: &mut Vec<Insn>, fd: i32, offset: i32) {
    code.extend([
        ins(0x18, 1, 1, 0, fd), // LD_DW_IMM r1, BPF_PSEUDO_MAP_FD
        ins(0, 0, 0, 0, 0),
        mov(2, 10),
        ins(0x07, 2, 0, 0, offset),
    ]);
}

fn lookup(code: &mut Vec<Insn>, fd: i32, offset: i32) {
    map_and_stack(code, fd, offset);
    code.extend([call(1), ins(0x15, 0, 0, -1, 0)]); // map_lookup_elem, NULL?
}

fn program(layout: Layout, table: i32, ring: i32) -> Vec<Insn> {
    let mut code = Vec::with_capacity(48);
    code.extend([
        ins(0x61, 6, 1, layout.cpu as i16, 0),
        ins(0x35, 6, 0, -1, N as i32), // cpu >= N
        ins(0x61, 7, 1, layout.maximum as i16, 0),
        ins(0x63, 10, 6, -8, 0), // stack[-8..]: {u32 cpu, u32 maximum}
        ins(0x63, 10, 7, -4, 0),
        ins(0x62, 10, 0, -12, N as i32),
    ]);
    lookup(&mut code, table, -8);
    code.extend([
        mov(8, 0),
        ins(0x61, 3, 8, 0, 0),
        ins(0x15, 3, 0, -1, 0), // no goal
        ins(0xbd, 7, 3, -1, 0), // maximum <= goal
    ]);
    lookup(&mut code, table, -12);
    code.extend([
        mov(9, 0),
        constant(3, 1),
        ins(0xdb, 9, 3, 0, 0), // atomic seen++ before coalescing
        call(5),               // ktime_get_ns
        ins(0x79, 3, 8, 8, 0),
        ins(0x15, 3, 0, 3, 0), // no previous timestamp
        mov(4, 0),
        ins(0x1f, 4, 3, 0, 0),
        ins(0xa5, 4, 0, -1, GAP as i32), // elapsed < GAP
        ins(0x7b, 8, 0, 8, 0),
    ]);
    map_and_stack(&mut code, ring, -8);
    code.extend([
        constant(3, 8),
        constant(4, 0),
        call(130), // ringbuf_output
        ins(0x15, 0, 0, -1, 0),
        constant(3, 1),
        ins(0xdb, 9, 3, 8, 0), // atomic lost++ on output failure
        constant(0, 1),        // never veto another subscriber
        ins(0x95, 0, 0, 0, 0),
    ]);
    let ret = code.len() - 2;
    for (index, instruction) in code.iter_mut().enumerate() {
        if instruction.off == -1 {
            instruction.off = (ret - index - 1) as i16;
        }
    }
    code
}

// The kernel zero-extends short union bpf_attr prefixes. All four commands
// here need at most 32 bytes (including map flags), with no implicit padding.
type Attr = [u64; 4];

fn pair(low: u32, high: u32) -> u64 {
    u64::from(low) | (u64::from(high) << 32)
}

// SAFETY contract for callers: the pointer words in attr must be valid for
// the command until this synchronous call returns. No kernel-held pointers.
unsafe fn bpf(command: u32, attr: &Attr) -> Result<i32> {
    // SAFETY: the command-specific buffers are checked by the caller.
    let rc = unsafe { libc::syscall(SYS_BPF, command, attr.as_ptr(), size_of::<Attr>()) } as i32;
    if rc < 0 {
        Err(errno(std::io::Error::last_os_error()))
    } else {
        Ok(rc)
    }
}

fn create(kind: u32, key: u32, value: u32, entries: u32) -> Result<OwnedFd> {
    let attr = [pair(kind, key), pair(value, entries), 0, 0];
    // SAFETY: no pointers. MAP_CREATE returns a newly owned fd.
    let fd = unsafe { bpf(MAP_CREATE, &attr) }?;
    Ok(unsafe { OwnedFd::from_raw_fd(fd) })
}

fn load(code: &[Insn]) -> Result<OwnedFd> {
    let attr = [
        pair(TRACEPOINT, code.len() as u32),
        code.as_ptr() as u64,
        LICENSE.as_ptr() as u64,
        0,
    ];
    // SAFETY: the instruction slice and NUL-terminated license live across
    // PROG_LOAD. Logging is disabled. Success transfers one program fd.
    let fd = unsafe { bpf(PROG_LOAD, &attr) }?;
    Ok(unsafe { OwnedFd::from_raw_fd(fd) })
}

pub(crate) struct Bpf {
    pub consumer: Mapping,
    pub producer: Mapping,
    pub prog: OwnedFd,
    pub ring: OwnedFd,
    table: OwnedFd,
}

impl Bpf {
    pub(crate) fn new(page: usize, layout: Layout) -> Result<Self> {
        let table = create(ARRAY, 4, 16, N as u32 + 1)?;
        let ring = create(RINGBUF, 0, 0, page as u32)?;
        let consumer = Mapping::new(&ring, page, 0, true)?;
        let producer = Mapping::new(&ring, 3 * page, page, false)?;
        let prog = load(&program(layout, table.as_raw_fd(), ring.as_raw_fd()))?;
        Ok(Self { consumer, producer, prog, ring, table })
    }

    pub(crate) fn target(&self, cpu: u32, goal: u32) -> Result<()> {
        let value = [u64::from(goal), 0]; // { u32 goal, pad, u64 last_ns }
        let attr = [
            self.table.as_raw_fd() as u64,
            &cpu as *const u32 as u64,
            value.as_ptr() as u64,
            0,
        ];
        // SAFETY: table was created above with a 4-byte key, 16-byte value.
        // A target change resets the timestamp in *our* private filter only.
        unsafe { bpf(MAP_UPDATE_ELEM, &attr) }?;
        Ok(())
    }

    pub(crate) fn counts(&self) -> Result<[u64; 2]> {
        let key = N as u32;
        let mut totals = [0u64; 2];
        let attr = [
            self.table.as_raw_fd() as u64,
            &key as *const u32 as u64,
            totals.as_mut_ptr() as u64,
            0,
        ];
        // SAFETY: as above, with an exclusively owned 16-byte output buffer.
        unsafe { bpf(MAP_LOOKUP_ELEM, &attr) }?;
        Ok(totals)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fixed_program_uses_only_approved_context_and_helpers() {
        let layout = Layout { id: 246, cpu: 8, maximum: 16 };
        let code = program(layout, 21, 31);
        assert_eq!(size_of::<Attr>(), 32);
        assert_eq!(pair(2, 4), 0x0000_0004_0000_0002);
        assert_eq!(code.len(), 44);
        assert_eq!(code[0], ins(0x61, 6, 1, 8, 0));
        assert_eq!(code[2], ins(0x61, 7, 1, 16, 0));
        assert_eq!(code[0].regs, 0x16);
        let mut helpers = Vec::new();
        let mut fds = Vec::new();
        for (i, op) in code.iter().enumerate() {
            match op.op {
                0x85 => helpers.push(op.imm),
                0x18 => fds.push(op.imm),
                0x61 | 0x79 if op.regs >> 4 == 1 => assert!(i == 0 || i == 2),
                0x35 | 0xbd | 0xa5 | 0x15 => {
                    let target = i + 1 + op.off as usize;
                    assert_eq!(target, if i == 27 { 31 } else { code.len() - 2 });
                }
                _ => {}
            }
        }
        assert_eq!(fds, [21, 21, 31]);
        assert_eq!(helpers, [1, 1, 5, 130]);
        assert_eq!(code[30].imm, 150_000_000);
        assert_eq!(code[42], constant(0, 1));
        assert_eq!(code[43], ins(0x95, 0, 0, 0, 0));
    }
}
