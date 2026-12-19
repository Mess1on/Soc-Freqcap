// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0
// Port of src/cap_journal.h's ownership, observation and recovery decisions.
//! Pure ledger decisions stay here; C retains the deliberately narrow file and
//! device I/O.  The ABI keeps the original LP64 C widths and record order.

use std::ffi::{c_char, c_int, c_long, CStr};

const PATH_LEN: usize = 320;
const CAP_SETTLE_MS: c_long = 3000;

#[repr(C)]
#[derive(Clone, Copy)]
pub struct CapRecord {
    path: [c_char; PATH_LEN],
    before: c_long,
    previous: c_long,
    wanted: c_long,
    cpu: c_int,
    preparing: c_int,
    settle_until: c_long,
    dev: u64,
    ino: u64,
}

impl Default for CapRecord {
    fn default() -> Self {
        Self {
            path: [0; PATH_LEN],
            before: 0,
            previous: 0,
            wanted: 0,
            cpu: 0,
            preparing: 0,
            settle_until: 0,
            dev: 0,
            ino: 0,
        }
    }
}

fn record_path(row: &CapRecord) -> &[u8] {
    let n=row.path.iter().position(|&c|c==0).unwrap_or(PATH_LEN);
    // SAFETY: char is one byte on both platforms. The slice ends at the first NUL.
    unsafe { std::slice::from_raw_parts(row.path.as_ptr().cast(), n) }
}

fn c_path(path: *const c_char) -> Option<Vec<u8>> {
    if path.is_null() {
        return None;
    }
    // SAFETY: C callers pass a NUL-terminated path, as the original strcmp/strlen
    // implementation required.  The bytes are copied before this call returns.
    Some(unsafe { CStr::from_ptr(path) }.to_bytes().to_vec())
}

fn is_space(byte: u8) -> bool {
    matches!(byte, b' ' | b'\t' | b'\n' | b'\r' | 0x0b | 0x0c)
}

struct Cursor<'a> {
    input: &'a [u8],
    pos: usize,
}

impl<'a> Cursor<'a> {
    fn new(input: &'a [u8]) -> Self {
        Self { input, pos: 0 }
    }

    fn skip_space(&mut self) {
        while self.pos < self.input.len() && is_space(self.input[self.pos]) {
            self.pos += 1;
        }
    }

    fn token(&mut self) -> Option<&'a [u8]> {
        self.skip_space();
        let start = self.pos;
        while self.pos < self.input.len() && !is_space(self.input[self.pos]) {
            self.pos += 1;
        }
        (self.pos > start).then_some(&self.input[start..self.pos])
    }

    fn signed(&mut self) -> Option<i128> {
        self.skip_space();
        let mut negative = false;
        if self.input.get(self.pos) == Some(&b'-') || self.input.get(self.pos) == Some(&b'+') {
            negative = self.input[self.pos] == b'-';
            self.pos += 1;
        }
        let start = self.pos;
        let mut value = 0_i128;
        while self.pos < self.input.len() && self.input[self.pos].is_ascii_digit() {
            value = value
                .checked_mul(10)?
                .checked_add(i128::from(self.input[self.pos] - b'0'))?;
            self.pos += 1;
        }
        if self.pos == start {
            return None;
        }
        Some(if negative { -value } else { value })
    }

    fn unsigned(&mut self) -> Option<u128> {
        self.skip_space();
        if self.input.get(self.pos) == Some(&b'+') {
            self.pos += 1;
        }
        let start = self.pos;
        let mut value = 0_u128;
        while self.pos < self.input.len() && self.input[self.pos].is_ascii_digit() {
            value = value
                .checked_mul(10)?
                .checked_add(u128::from(self.input[self.pos] - b'0'))?;
            self.pos += 1;
        }
        (self.pos != start).then_some(value)
    }
}

fn signed_long(value: i128) -> Option<c_long> {
    if value < i128::from(c_long::MIN) || value > i128::from(c_long::MAX) {
        None
    } else {
        Some(value as c_long)
    }
}

fn copy_path(dst: &mut [c_char; PATH_LEN], path: &[u8]) -> bool {
    if path.len() >= PATH_LEN {
        return false;
    }
    for (slot, byte) in dst.iter_mut().zip(path.iter().copied().chain(std::iter::once(0))) {
        *slot = byte as c_char;
    }
    true
}

/// Parse the exact journal line grammar used by cap_record_parse.
#[no_mangle]
pub extern "C" fn rs_ledger_record_parse(line: *const c_char, out: *mut CapRecord) -> c_int {
    if line.is_null() || out.is_null() {
        return 0;
    }
    // SAFETY: the C journal reader supplies a NUL-terminated fgets buffer.
    let bytes = unsafe { CStr::from_ptr(line) }.to_bytes();
    let mut cursor = Cursor::new(bytes);
    let Some(path) = cursor.token() else { return 0 };
    if path.len() >= PATH_LEN {
        return 0;
    }
    let Some(before) = cursor.signed().and_then(signed_long) else { return 0 };
    let Some(previous) = cursor.signed().and_then(signed_long) else { return 0 };
    let Some(wanted) = cursor.signed().and_then(signed_long) else { return 0 };
    let Some(cpu_raw) = cursor.signed() else { return 0 };
    let Some(cpu) = (cpu_raw >= i128::from(c_int::MIN) && cpu_raw <= i128::from(c_int::MAX))
        .then_some(cpu_raw as c_int)
    else {
        return 0;
    };

    let mut row = CapRecord {
        before,
        previous,
        wanted,
        cpu,
        ..CapRecord::default()
    };
    if !copy_path(&mut row.path, path) { return 0; }
    if cursor.pos < bytes.len() && bytes[cursor.pos] == b' ' {
        let Some(settle_until) = cursor.signed().and_then(signed_long) else { return 0 };
        row.settle_until = settle_until;
        if cursor.pos < bytes.len() && bytes[cursor.pos] == b' ' {
            let Some(dev) = cursor.unsigned() else { return 0 };
            let Some(ino) = cursor.unsigned() else { return 0 };
            let (Ok(dev), Ok(ino)) = (u64::try_from(dev), u64::try_from(ino)) else {
                return 0;
            };
            if ino == 0 && dev != 0 {
                return 0;
            }
            row.dev = dev;
            row.ino = ino;
            if bytes.get(cursor.pos..cursor.pos + 3) == Some(b" P\n") {
                if row.cpu != 1 || row.ino == 0 || row.settle_until == 0 {
                    return 0;
                }
                row.preparing = 1;
                cursor.pos += 2;
            }
        }
    }
    if cursor.pos + 1 != bytes.len() || bytes.get(cursor.pos) != Some(&b'\n') {
        return 0;
    }
    if row.before < 0
        || row.previous < 0
        || row.wanted < 0
        || row.settle_until < 0
        || !matches!(row.cpu, 0 | 1)
        || (row.cpu != 0 && (row.before == 0 || row.previous == 0 || row.wanted == 0))
    {
        return 0;
    }
    // SAFETY: out was checked non-null and is a writable C record supplied by
    // the caller; writing one repr(C) value preserves the original field order.
    unsafe { out.write(row) };
    1
}

#[no_mangle]
pub extern "C" fn rs_ledger_record_find(
    rows: *const CapRecord,
    count: c_int,
    path: *const c_char,
) -> *const CapRecord {
    if rows.is_null() || count <= 0 || count>69 || path.is_null() {
        return std::ptr::null();
    }
    // SAFETY: the C owner supplies a bounded NUL-terminated path, read only for this call.
    let want=unsafe {CStr::from_ptr(path)}.to_bytes();
    for index in 0..count as usize {
        // SAFETY: the C owner passes its bounded CAP_TRACK_MAX array and count.
        let row = unsafe { rows.add(index) };
        // SAFETY: index is strictly below the caller-provided initialized count.
        if unsafe { record_path(&*row) == want } {
            return row;
        }
    }
    std::ptr::null()
}

#[no_mangle]
pub extern "C" fn rs_ledger_in_window(deadline: c_long, now: c_long) -> c_int {
    i32::from(deadline > now && deadline.wrapping_sub(now) <= CAP_SETTLE_MS)
}

/// Return 1 for allow, 0 for a quiet denial, and -1 when the C logger should
/// emit the rate-limited floor warning.  last_log is the original static state.
#[no_mangle]
pub extern "C" fn rs_ledger_floor_allows(
    minimum: c_long,
    wanted: c_long,
    now: c_long,
    last_log: *mut c_long,
) -> c_int {
    if minimum > 0 && minimum < wanted {
        return 1;
    }
    if last_log.is_null() {
        return 0;
    }
    // SAFETY: C passes the address of the function's persistent last-log value.
    let last = unsafe { *last_log };
    if now.wrapping_sub(last) >= 300 {
        // SAFETY: same valid writable scalar as above.
        unsafe { *last_log = now };
        -1
    } else {
        0
    }
}

#[no_mangle]
pub extern "C" fn rs_ledger_identity(
    row: *const CapRecord,
    device: u64,
    inode: u64,
    stat_ok: c_int,
) -> c_int {
    if row.is_null() {
        return -1;
    }
    // SAFETY: non-null row points to the C journal entry being checked.
    let row = unsafe { &*row };
    if row.ino == 0 {
        return 1;
    }
    if stat_ok == 0 {
        return -1;
    }
    i32::from(row.ino == inode && row.dev == device)
}

#[no_mangle]
pub extern "C" fn rs_ledger_write_preflight(
    row: *const CapRecord,
    current: c_long,
    _wanted: c_long,
    fd_ok: c_int,
    fd_device: u64,
    fd_inode: u64,
    path_identity: c_int,
    observed: c_long,
    floor_ok: c_int,
) -> c_int {
    if row.is_null() || fd_ok == 0 || path_identity != 1 || observed != current {
        return 0;
    }
    // SAFETY: non-null row was checked above.
    let row = unsafe { &*row };
    if row.ino != 0 && (row.dev != fd_device || row.ino != fd_inode) {
        return 0;
    }
    i32::from(row.cpu == 0 || floor_ok != 0)
}

#[no_mangle]
pub extern "C" fn rs_ledger_cpu_masked(row: *const CapRecord, current: c_long) -> c_int {
    if row.is_null() {
        return 0;
    }
    // SAFETY: non-null row points to an initialized journal record.
    let row = unsafe { &*row };
    i32::from(
        row.cpu != 0 && current > 0 && current < row.wanted && row.wanted < row.before,
    )
}

#[no_mangle]
pub extern "C" fn rs_ledger_request_unresolved(
    row: *const CapRecord,
    current: c_long,
    now: c_long,
) -> c_int {
    if row.is_null() {
        return 0;
    }
    // SAFETY: non-null row points to an initialized journal record.
    let row = unsafe { &*row };
    i32::from(
        row.settle_until != 0
            && current == row.previous
            && current != row.wanted
            && (row.cpu != 0 || rs_ledger_in_window(row.settle_until, now) != 0),
    )
}

/// Observation result: 0 keep/ready, 1 settling, 2 remove, 3 replace by next.
#[no_mangle]
#[allow(clippy::too_many_arguments)]
pub extern "C" fn rs_ledger_observe(
    row: *const CapRecord,
    got: c_long,
    identity: c_int,
    now: c_long,
    next: *mut CapRecord,
) -> c_int {
    if row.is_null() {
        return 0;
    }
    if got < 0 || identity < 0 {
        return 1;
    }
    if identity == 0 {
        return 2;
    }
    // SAFETY: row was checked non-null and is an initialized record.
    let row = unsafe { &*row };
    if got == row.wanted && row.settle_until == 0 {
        return 0;
    }
    if rs_ledger_cpu_masked(row, got) != 0 || rs_ledger_request_unresolved(row, got, now) != 0 {
        return 1;
    }
    if got != row.before
        && (got == row.wanted || (row.settle_until != 0 && got == row.previous))
    {
        if next.is_null() {
            return -1;
        }
        // SAFETY: next is a writable C record supplied for the replacement.
        unsafe {
            *next = *row;
            (*next).previous = got;
            (*next).wanted = got;
            (*next).settle_until = 0;
        }
        return 3;
    }
    2
}

#[no_mangle]
pub extern "C" fn rs_ledger_apply_prepare(
    path: *const c_char,
    before: c_long,
    current: c_long,
    wanted: c_long,
    cpu: c_int,
    settle_until: c_long,
    device: u64,
    inode: u64,
    out: *mut CapRecord,
) -> c_int {
    let Some(bytes) = c_path(path) else { return 0 };
    if bytes.len() >= PATH_LEN || bytes.iter().any(|byte| matches!(*byte, b' ' | b'\r' | b'\n' | b'\t')) {
        return 0;
    }
    if out.is_null() {
        return 0;
    }
    let mut row = CapRecord {
        before,
        previous: current,
        wanted,
        cpu,
        preparing: cpu,
        settle_until,
        dev: device,
        ino: inode,
        ..CapRecord::default()
    };
    if !copy_path(&mut row.path, &bytes) {
        return 0;
    }
    // SAFETY: out is a writable C record supplied by the caller.
    unsafe { out.write(row) };
    1
}

#[no_mangle]
pub extern "C" fn rs_ledger_apply_outcome(observed: c_int, got: c_long, wanted: c_long) -> c_int {
    if observed == 0 && got != wanted {
        -1
    } else {
        observed
    }
}

fn leaf_is(row: &CapRecord, expected: &[u8]) -> bool {
    let path = record_path(row);
    path.contains(&b'/') && path.rsplit(|byte| *byte == b'/').next() == Some(expected)
}

#[no_mangle]
pub extern "C" fn rs_ledger_is_floor(row: *const CapRecord) -> c_int {
    if row.is_null() {
        return 0;
    }
    // SAFETY: non-null row points to an initialized journal record.
    i32::from(leaf_is(unsafe { &*row }, b"scaling_min_freq"))
}

#[no_mangle]
pub extern "C" fn rs_ledger_is_walt(row: *const CapRecord) -> c_int {
    if row.is_null() {
        return 0;
    }
    // SAFETY: non-null row points to an initialized journal record.
    let row = unsafe { &*row };
    i32::from(
        leaf_is(row, b"rtg_boost_freq") || leaf_is(row, b"hispeed_cond_freq"),
    )
}

#[no_mangle]
pub extern "C" fn rs_ledger_restore_stage(row: *const CapRecord) -> c_int {
    if rs_ledger_is_walt(row) != 0 {
        0
    } else if rs_ledger_is_floor(row) != 0 {
        2
    } else {
        1
    }
}

/// Return -1 keep/retry, 0 safely yield/remove, and 1 perform the restore write.
#[no_mangle]
pub extern "C" fn rs_ledger_restore_decision(
    row: *const CapRecord,
    current: c_long,
    identity: c_int,
    now: c_long,
    maximum: c_long,
) -> c_int {
    if row.is_null() {
        return -1;
    }
    // SAFETY: non-null row points to an initialized journal record.
    let row = unsafe { &*row };
    if row.preparing != 0 || current < 0 || identity < 0 {
        return -1;
    }
    if identity == 0 {
        return 0;
    }
    if rs_ledger_cpu_masked(row, current) != 0
        || rs_ledger_request_unresolved(row, current, now) != 0
    {
        return -1;
    }
    if current == row.before
        || (current != row.wanted && (row.cpu != 0 || current != row.previous))
    {
        return 0;
    }
    if rs_ledger_is_floor(row) != 0 && (maximum <= 0 || row.before > maximum) {
        return -1;
    }
    1
}

#[no_mangle]
pub extern "C" fn rs_ledger_restore_readback(
    row: *const CapRecord,
    current: c_long,
    got: c_long,
) -> c_int {
    if row.is_null() {
        return -1;
    }
    // SAFETY: non-null row points to an initialized journal record.
    let row = unsafe { &*row };
    if rs_ledger_cpu_masked(row, got) != 0 {
        return -1;
    }
    if row.cpu != 0 && got > 0 && got != current && got != row.before {
        return 0;
    }
    i32::from(got == row.before) - 1
}

/// Return 0 for the uncommitted first write (discard), 1 for a prior request
/// that can be retried, and -1 for malformed state.
#[no_mangle]
pub extern "C" fn rs_ledger_restore_prepare(row: *mut CapRecord) -> c_int {
    if row.is_null() {
        return -1;
    }
    // SAFETY: row is a writable record in the C restore staging array.
    let row = unsafe { &mut *row };
    if row.preparing == 0 {
        return 1;
    }
    if row.previous == row.before {
        return 0;
    }
    row.wanted = row.previous;
    row.settle_until = 0;
    row.preparing = 0;
    1
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::ffi::CString;

    fn row(path: &[u8], before: c_long, previous: c_long, wanted: c_long, cpu: c_int) -> CapRecord {
        let mut out = CapRecord {
            before,
            previous,
            wanted,
            cpu,
            ..CapRecord::default()
        };
        assert!(copy_path(&mut out.path, path));
        out
    }

    #[test]
    fn parse_keeps_legacy_and_preparing_forms() {
        let mut out = CapRecord::default();
        let legacy = CString::new("/fake 2400000 1800000 1800000 1\n").unwrap();
        assert_eq!(rs_ledger_record_parse(legacy.as_ptr(), &mut out), 1);
        assert_eq!(out.ino, 0);
        let preparing = CString::new("/fake 2400000 2400000 1800000 1 123 44 55 P\n").unwrap();
        assert_eq!(rs_ledger_record_parse(preparing.as_ptr(), &mut out), 1);
        assert_eq!(out.preparing, 1);
        assert_eq!(rs_ledger_record_parse(CString::new("/fake 2400000 1800000 1800000 1 0 44\n").unwrap().as_ptr(), &mut out), 0);
    }

    #[test]
    fn observation_preserves_settling_and_updates_confirmed_readback() {
        let mut r = row(b"/sys/x/scaling_max_freq", 2400, 2400, 1800, 1);
        r.settle_until = 5000;
        let mut next = CapRecord::default();
        assert_eq!(rs_ledger_observe(&r, 2400, 1, 2000, &mut next), 1);
        assert_eq!(rs_ledger_observe(&r, 1800, 1, 2000, &mut next), 3);
        assert_eq!(next.previous, 1800);
        assert_eq!(next.wanted, 1800);
        assert_eq!(next.settle_until, 0);
        assert_eq!(rs_ledger_observe(&r, 3000, 1, 2000, &mut next), 2);
    }

    #[test]
    fn recovery_does_not_cross_floor_or_external_mask() {
        let r = row(b"/sys/policy/scaling_min_freq", 1000, 500, 700, 0);
        assert_eq!(rs_ledger_restore_stage(&r), 2);
        assert_eq!(rs_ledger_restore_decision(&r, 700, 1, 9, 900), -1);
        assert_eq!(rs_ledger_restore_decision(&r, 700, 1, 9, 1200), 1);
        let cpu = row(b"/sys/policy/scaling_max_freq", 2400, 1800, 1800, 1);
        assert_eq!(rs_ledger_restore_decision(&cpu, 1500, 1, 9, 0), -1);
    }
}
