// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0
//! C-compatible, side-effect-free configuration parsing.
//!
//! The daemon keeps file snapshots, policy mutation, and the FAS state machine in
//! C.  These entry points only inspect the caller-owned NUL-terminated strings;
//! in particular, they do not turn a malformed observe value into permission to
//! write device state.

use std::ffi::{c_char, c_int, CStr};
use std::ptr;

/// Read a C string without allocating.  A null pointer is handled by callers
/// which have a defined null case; otherwise the C ABI requires a valid string.
unsafe fn c_bytes<'a>(p: *const c_char) -> Option<&'a [u8]> {
    if p.is_null() {
        None
    } else {
        // SAFETY: every non-null parser argument comes from the C daemon and is
        // required to point at a live NUL-terminated string, just like strlen.
        Some(unsafe { CStr::from_ptr(p).to_bytes() })
    }
}

/// Copy a value using the same bounded destination contract as cfg_lookup.
unsafe fn write_c(out: *mut c_char, value: &[u8]) {
    if out.is_null() {
        return;
    }
    // SAFETY: cfg_lookup only calls this for values shorter than 512 bytes; its
    // original caller supplies the 512-byte local buffer used by the C code.
    unsafe {
        ptr::copy_nonoverlapping(value.as_ptr(), out.cast::<u8>(), value.len());
        *out.cast::<u8>().add(value.len()) = 0;
    }
}

#[inline]
fn c_space(b: u8) -> bool {
    // C locale is the daemon's ABI contract: isspace(unsigned char) accepts
    // HT, LF, VT, FF, CR, and ordinary space, but no other byte.
    matches!(b, b'\t'..=b'\r' | b' ')
}

#[inline]
fn cfg_authoritative(key: &[u8]) -> bool {
    key.starts_with(b"KIN_PROFILE_")
        || matches!(
            key,
            b"FAS_ENABLED"
                | b"THREAD_ALLOC"
                | b"THREAD_ALLOC_GAME"
                | b"FAS_OBSERVE"
                | b"STRATEGY"
        )
}

/// Look up one physical configuration line.
///
/// This preserves the C routine's intentionally asymmetric duplicate rules:
/// ordinary keys return the first usable value, while authoritative keys reject
/// a second assignment when an output buffer is requested.  Presence probes
/// (`out == NULL`) still return on the first matching key, exactly as C does.
#[no_mangle]
pub unsafe extern "C" fn rs_cfg_lookup(
    text: *const c_char,
    key: *const c_char,
    out: *mut c_char,
) -> c_int {
    let Some(input) = (unsafe { c_bytes(text) }) else {
        return -1;
    };
    let Some(wanted) = (unsafe { c_bytes(key) }) else {
        // A null key is undefined for the original strlen(key) call.  Returning
        // an error is safer for the bridge and is never used by the daemon.
        return -1;
    };
    let authoritative = cfg_authoritative(wanted);
    let mut found = false;
    let mut start = 0usize;

    while start < input.len() {
        let end = input[start..]
            .iter()
            .position(|&b| b == b'\n')
            .map_or(input.len(), |offset| start + offset);
        let next = if end < input.len() { end + 1 } else { end };
        let mut k = start;
        while k < end && c_space(input[k]) {
            k += 1;
        }
        if end - k <= wanted.len()
            || input[k..k + wanted.len()] != *wanted
        {
            start = next;
            continue;
        }
        let after_key = k + wanted.len();
        if input[after_key] != b'=' {
            if wanted == b"FAS_OBSERVE" && c_space(input[after_key]) {
                return if out.is_null() { 0 } else { -1 };
            }
            start = next;
            continue;
        }
        if out.is_null() {
            return 0;
        }
        if authoritative && found {
            return -1;
        }
        let value_start = after_key + 1;
        if value_start == end && !authoritative {
            start = next;
            continue;
        }
        if end - value_start >= 512 {
            return -1;
        }
        // SAFETY: the caller follows cfg_lookup's 512-byte output contract and
        // the length check above leaves room for the terminating NUL.
        unsafe { write_c(out, &input[value_start..end]) };
        if !authoritative {
            return 0;
        }
        found = true;
        start = next;
    }
    if found { 0 } else { -1 }
}

/// Parse the deliberately conservative decimal used by learning controls.
#[no_mangle]
pub unsafe extern "C" fn rs_cfg_smart_decimal(
    s: *const c_char,
    lo: c_int,
    fallback: c_int,
) -> c_int {
    let Some(bytes) = (unsafe { c_bytes(s) }) else {
        return fallback;
    };
    let mut first = 0usize;
    while first < bytes.len() && c_space(bytes[first]) {
        first += 1;
    }
    let starts_digit = first < bytes.len() && bytes[first].is_ascii_digit();
    let starts_minus_one = lo < 0
        && first + 1 < bytes.len()
        && bytes[first] == b'-'
        && bytes[first + 1] == b'1';
    if !starts_digit && !starts_minus_one {
        return fallback;
    }

    let negative = bytes[first] == b'-';
    let mut at = first + usize::from(negative);
    let limit = if negative {
        i64::MAX as u128 + 1
    } else {
        i64::MAX as u128
    };
    let mut value = 0u128;
    while at < bytes.len() && bytes[at].is_ascii_digit() {
        let digit = u128::from(bytes[at] - b'0');
        if value > (limit - digit) / 10 {
            value = limit;
        } else if value != limit {
            value = value * 10 + digit;
        }
        at += 1;
    }
    let parsed = if negative {
        if value == limit {
            i64::MIN
        } else {
            -(value as i64)
        }
    } else if value == limit {
        i64::MAX
    } else {
        value as i64
    };
    while at < bytes.len() && c_space(bytes[at]) {
        at += 1;
    }
    if (at < bytes.len() && bytes[at] != b'#')
        || parsed < i64::from(lo)
        || parsed > 1000
    {
        fallback
    } else {
        parsed as c_int
    }
}

/// Parse a short, canonical decimal option (no signs except a nonzero minus).
#[no_mangle]
pub unsafe extern "C" fn rs_cfg_tune_option(
    p: *const c_char,
    lo: c_int,
    hi: c_int,
    fallback: c_int,
) -> c_int {
    let Some(bytes) = (unsafe { c_bytes(p) }) else {
        return fallback;
    };
    if bytes.is_empty() || bytes.len() > 3 {
        return fallback;
    }
    let negative = bytes[0] == b'-';
    let digits = if negative { &bytes[1..] } else { bytes };
    if digits.is_empty() || (digits[0] == b'0' && (negative || digits.len() > 1)) {
        return fallback;
    }
    let mut value = 0i32;
    for &digit in digits {
        if !digit.is_ascii_digit() {
            return fallback;
        }
        value = value * 10 + i32::from(digit - b'0');
    }
    let value = if negative { -value } else { value };
    if value < lo || value > hi { fallback } else { value }
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct FasTuning {
    pub margin_x10: c_int,
    pub trim_pm: c_int,
    pub correct: c_int,
    pub low_fps: c_int,
    pub observe: c_int,
}

const FAS_DEFAULTS: FasTuning = FasTuning {
    margin_x10: 10,
    trim_pm: 0,
    correct: 1,
    low_fps: 0,
    observe: 0,
};

#[inline]
fn c_output_bytes(out: &[u8; 512]) -> &[u8] {
    let end = out.iter().position(|&b| b == 0).unwrap_or(out.len());
    &out[..end]
}

/// Parse the complete FAS gate and tuning set from one already bounded snapshot.
///
/// `FAS_ENABLED=1`, `STRATEGY=cap`, and a valid non-duplicated observe value are
/// all required before the caller may enable FAS.  This function only writes the
/// five-value tuning record; it performs no device I/O and grants no write path.
#[no_mangle]
pub unsafe extern "C" fn rs_cfg_fas_read_config(
    text: *const c_char,
    tune: *mut FasTuning,
) -> c_int {
    if tune.is_null() {
        return 0;
    }
    // SAFETY: the C caller passes the address of its local fas_tuning record.
    unsafe { *tune = FAS_DEFAULTS };
    if text.is_null() {
        return 0;
    }
    const ENABLED: &[u8] = b"FAS_ENABLED\0";
    const STRATEGY: &[u8] = b"STRATEGY\0";
    const OBSERVE: &[u8] = b"FAS_OBSERVE\0";
    const SPECS: [(&[u8], c_int, c_int, usize); 5] = [
        (b"FAS_MARGIN_60_X10\0", 0, 30, 0),
        (b"FAS_TARGET_PM\0", -50, 10, 1),
        (b"FAS_CORRECT\0", 0, 1, 2),
        (b"FAS_LOW_FPS\0", 0, 240, 3),
        (b"FAS_OBSERVE\0", 0, 1, 4),
    ];
    let mut value = [0_u8; 512];
    let output = value.as_mut_ptr().cast::<c_char>();
    let mut ok = unsafe { rs_cfg_lookup(text, ENABLED.as_ptr().cast(), output) } == 0
        && c_output_bytes(&value) == b"1";
    ok = ok
        && unsafe { rs_cfg_lookup(text, STRATEGY.as_ptr().cast(), output) } == 0
        && c_output_bytes(&value) == b"cap";

    for (name, lo, hi, field) in SPECS {
        if unsafe { rs_cfg_lookup(text, name.as_ptr().cast(), output) } == 0 {
            let parsed = unsafe { rs_cfg_tune_option(output, lo, hi, field_default(field)) };
            // SAFETY: tune was checked non-null above and the field index is
            // fixed by SPECS, so each assignment is within the C ABI record.
            unsafe {
                match field {
                    0 => (*tune).margin_x10 = parsed,
                    1 => (*tune).trim_pm = parsed,
                    2 => (*tune).correct = parsed,
                    3 => (*tune).low_fps = parsed,
                    4 => (*tune).observe = parsed,
                    _ => unreachable!(),
                }
            }
        }
    }
    // The legacy low-FPS option intentionally disables itself below five.
    unsafe {
        if (*tune).low_fps < 5 {
            (*tune).low_fps = 0;
        }
    }
    if unsafe { rs_cfg_lookup(text, OBSERVE.as_ptr().cast(), ptr::null_mut()) } == 0 {
        let valid = unsafe { rs_cfg_lookup(text, OBSERVE.as_ptr().cast(), output) } == 0
            && matches!(c_output_bytes(&value), b"0" | b"1");
        if !valid {
            ok = false;
        }
    }
    c_int::from(ok)
}

const fn field_default(field: usize) -> c_int {
    match field {
        0 => 10,
        1 => 0,
        2 => 1,
        3 => 0,
        4 => 0,
        _ => 0,
    }
}

const PROFILE_IDS: [&[u8]; 8] = [
    b"balance",
    b"performance",
    b"powersave",
    b"fast",
    b"video",
    b"social",
    b"reading",
    b"music",
];

/// Parse the value part of `base:value` used by fixed AI caps.
///
/// The C wrapper still obtains the value through cfg_get (and therefore keeps
/// its snapshot/free behavior); this function only replaces sscanf parsing.
#[no_mangle]
pub unsafe extern "C" fn rs_cfg_ai_fixed_parse(
    s: *const c_char,
    saved: c_int,
    low: c_int,
) -> c_int {
    let Some(bytes) = (unsafe { c_bytes(s) }) else {
        return 0;
    };
    let mut at = 0usize;
    while at < bytes.len() && c_space(bytes[at]) {
        at += 1;
    }
    let (base, after_base) = match parse_scan_int(bytes, at) {
        Some(v) => v,
        None => return 0,
    };
    at = after_base;
    if at >= bytes.len() || bytes[at] != b':' {
        return 0;
    }
    at += 1;
    while at < bytes.len() && c_space(bytes[at]) {
        at += 1;
    }
    let (value, after_value) = match parse_scan_int(bytes, at) {
        Some(v) => v,
        None => return 0,
    };
    if after_value != bytes.len()
        || base != i64::from(saved)
        || !(1..=100).contains(&base)
        || value < i64::from(low)
        || value > 100
    {
        0
    } else {
        value as c_int
    }
}

fn parse_scan_int(bytes: &[u8], mut at: usize) -> Option<(i64, usize)> {
    let start = at;
    let negative = if bytes.get(at) == Some(&b'-') {
        at += 1;
        true
    } else {
        if bytes.get(at) == Some(&b'+') {
            at += 1;
        }
        false
    };
    let digits = at;
    let mut value = 0i64;
    while at < bytes.len() && bytes[at].is_ascii_digit() {
        value = value.saturating_mul(10).saturating_add(i64::from(bytes[at] - b'0'));
        at += 1;
    }
    if at == digits {
        let _ = start;
        None
    } else if negative {
        Some((value.saturating_neg(), at))
    } else {
        Some((value, at))
    }
}

/// Return whether the profile identifier is one of the shipped profiles.
#[no_mangle]
pub unsafe extern "C" fn rs_cfg_profile_known(s: *const c_char) -> c_int {
    let Some(value) = (unsafe { c_bytes(s) }) else {
        return 0;
    };
    c_int::from(PROFILE_IDS.contains(&value))
}

/// Parse a profile CPU frequency or GPU OPP value with its axis-specific range.
#[no_mangle]
pub unsafe extern "C" fn rs_cfg_profile_decimal(s: *const c_char, gpu: c_int) -> c_int {
    let Some(value) = (unsafe { c_bytes(s) }) else {
        return -1;
    };
    if value.is_empty()
        || value[0] == b'0'
        || value.len() > 7
        || !value.iter().all(u8::is_ascii_digit)
    {
        return -1;
    }
    let mut parsed = 0i32;
    for &digit in value {
        parsed = parsed * 10 + i32::from(digit - b'0');
    }
    if gpu != 0 {
        if parsed <= 4000 { parsed } else { -1 }
    } else if (100_000..=8_000_000).contains(&parsed) {
        parsed
    } else {
        -1
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::ffi::CString;

    fn c(text: &str) -> CString {
        CString::new(text).expect("test strings have no NUL")
    }

    #[test]
    fn lookup_duplicate_and_observe_guards() {
        let text = c(" X=\nX=7\nFAS_ENABLED=1\nFAS_ENABLED=0\n");
        let key = c("X");
        let mut out = [0x5a_i8; 512];
        // SAFETY: all pointers refer to live NUL-terminated test data and a
        // 512-byte output buffer.
        unsafe { assert_eq!(rs_cfg_lookup(text.as_ptr(), key.as_ptr(), out.as_mut_ptr()), 0) };
        assert_eq!(out[0], b'7' as i8);
        let observe = c("FAS_OBSERVE =1\n");
        let observe_key = c("FAS_OBSERVE");
        // SAFETY: pointers are valid test strings; null output is a presence probe.
        unsafe {
            assert_eq!(rs_cfg_lookup(observe.as_ptr(), observe_key.as_ptr(), ptr::null_mut()), 0);
            assert_eq!(rs_cfg_lookup(observe.as_ptr(), observe_key.as_ptr(), out.as_mut_ptr()), -1);
        }
    }

    #[test]
    fn numeric_boundaries_are_conservative() {
        let minus = c(" -10#comment");
        // SAFETY: valid test string.
        unsafe {
            assert_eq!(rs_cfg_smart_decimal(minus.as_ptr(), -20, 99), -10);
            assert_eq!(rs_cfg_smart_decimal(minus.as_ptr(), -1, 99), 99);
        }
        let leading = c("01");
        let zero = c("-0");
        // SAFETY: valid test strings.
        unsafe {
            assert_eq!(rs_cfg_tune_option(leading.as_ptr(), 0, 20, 8), 8);
            assert_eq!(rs_cfg_tune_option(zero.as_ptr(), -2, 20, 8), 8);
        }
        let cpu = c("100000");
        let gpu = c("4000");
        // SAFETY: valid test strings.
        unsafe {
            assert_eq!(rs_cfg_profile_decimal(cpu.as_ptr(), 0), 100000);
            assert_eq!(rs_cfg_profile_decimal(gpu.as_ptr(), 1), 4000);
        }
    }

    #[test]
    fn profile_whitelist_is_exact() {
        let good = c("performance");
        let bad = c(" performance");
        // SAFETY: valid test strings.
        unsafe {
            assert_eq!(rs_cfg_profile_known(good.as_ptr()), 1);
            assert_eq!(rs_cfg_profile_known(bad.as_ptr()), 0);
        }
    }
}
