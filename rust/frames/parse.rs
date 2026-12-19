// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0
// Port of src/fas_plan.h (C) 2026 梦笙Mess1on & Ktwo.
use super::{Batch, MaybeUninit, BATCH, MS};
use std::ffi::{c_char, CStr};

// The C wrappers only pass separate, NUL-terminated strings. Preserve the
// original delimiters overwritten by strtok_r, including on early failure.
unsafe fn buffer<'a>(p: *mut c_char) -> &'a mut [u8] {
    // SAFETY: caller supplies a uniquely writable C string for this call.
    let n = unsafe { CStr::from_ptr(p) }.to_bytes().len();
    // SAFETY: the terminator is outside this range; the CStr borrow ended.
    unsafe { std::slice::from_raw_parts_mut(p.cast(), n) }
}

fn token<'a>(s: &mut &'a mut [u8], separators: &[u8]) -> Option<&'a [u8]> {
    let data = std::mem::take(s);
    let start = data.iter().position(|c| !separators.contains(c))?;
    let rest = &mut data[start..];
    let Some(end) = rest.iter().position(|c| separators.contains(c)) else {
        return Some(rest);
    };
    let (word, suffix) = rest.split_at_mut(end);
    suffix[0] = 0;
    *s = &mut suffix[1..];
    Some(word)
}

fn decimal(s: &[u8]) -> Option<(i64, usize)> {
    let mut value = 0_i64;
    let mut n = 0;
    for &c in s {
        if !c.is_ascii_digit() {
            break;
        }
        value = value.checked_mul(10)?.checked_add(i64::from(c - b'0'))?;
        n += 1;
    }
    (n != 0).then_some((value, n))
}

#[no_mangle]
unsafe extern "C" fn rs_fas_uint(cursor: &mut *const c_char, out: &mut MaybeUninit<i64>) -> i32 {
    // SAFETY: *cursor points into the caller's NUL-terminated input string.
    let data = unsafe { CStr::from_ptr(*cursor) }.to_bytes();
    if let Some((v, n)) = decimal(data) {
        out.write(v);
        *cursor = (*cursor).wrapping_add(n);
        1
    } else {
        0
    }
}

#[no_mangle]
unsafe extern "C" fn rs_fas_value(mut s: *const c_char, out: &mut MaybeUninit<i64>) -> i32 {
    // SAFETY: same input contract as uint. A trailing byte rejects the
    // value but the prefix, if valid, must still be visible to the caller.
    unsafe { i32::from(rs_fas_uint(&mut s, out) != 0 && *s == 0) }
}

fn package(s: &[u8]) -> bool {
    s.len() <= 160
        && s.contains(&b'.')
        && s.split(|&c| c == b'.').all(|part| {
            part.first().is_some_and(u8::is_ascii_alphabetic)
                && part.iter().all(|c| c.is_ascii_alphanumeric() || *c == b'_')
        })
}

#[no_mangle]
unsafe extern "C" fn rs_fas_pkg(s: *const c_char) -> i32 {
    // SAFETY: non-null package arguments are valid C strings.
    i32::from(!s.is_null() && package(unsafe { CStr::from_ptr(s) }.to_bytes()))
}

fn excluded(mut text: &mut [u8], pkg: &[u8]) -> i32 {
    let mut names: [&[u8]; 512] = [&[]; 512];
    let mut count = 0;
    let mut found = false;
    while !text.is_empty() {
        let Some(end) = text.iter().position(|&c| c == b'\n') else { return -1 };
        if count == names.len() {
            return -1;
        }
        let (name, rest) = text.split_at_mut(end);
        rest[0] = 0;
        let name: &[u8] = name;
        if !package(name) || names[..count].contains(&name) {
            return -1;
        }
        found |= name == pkg;
        names[count] = name;
        count += 1;
        text = &mut rest[1..];
    }
    i32::from(found)
}

#[no_mangle]
unsafe extern "C" fn rs_fas_excluded(text: *mut c_char, pkg: *const c_char) -> i32 {
    // SAFETY: distinct writable exclusions and read-only package C strings.
    unsafe { excluded(buffer(text), CStr::from_ptr(pkg).to_bytes()) }
}

#[repr(C)]
#[derive(Default)]
struct Ring {
    period: i64,
    anchor: i64,
}

const GAP: i32 = -2;
const EMPTY: i32 = -1;
const SEED: i32 = 0;
const NEW: i32 = 1;

fn trim(mut s: &[u8]) -> &[u8] {
    while matches!(s.first(), Some(b' ' | b'\t' | b'\r')) {
        s = &s[1..];
    }
    s
}

fn fields(mut s: &[u8], header: bool) -> Option<i64> {
    let mut selected = 0;
    let columns = if header { 1 } else { 3 };
    for i in 0..columns {
        let (v, used) = decimal(s)?;
        if header || i == 1 {
            selected = v;
        }
        s = &s[used..];
        if !s.is_empty() && !matches!(s[0], b' ' | b'\t' | b'\r') {
            return None;
        }
        s = trim(s);
    }
    s.is_empty().then_some(selected)
}

fn decode(ring: &mut Ring, mut text: &mut [u8], now: i64, batch: &mut Batch) -> i32 {
    let mut times = [0; BATCH];
    let (mut period, mut n, mut rows, mut hole) = (0, 0, 0, false);
    batch.n.write(0);
    while let Some(line) = token(&mut text, b"\n") {
        let s = trim(line);
        if s.is_empty() {
            continue;
        }
        let Some(present) = fields(s, period == 0) else { return GAP };
        if period == 0 {
            if !(MS..=100 * MS).contains(&present) {
                return GAP;
            }
            period = present;
            continue;
        }
        rows += 1;
        if rows > BATCH {
            return GAP;
        }
        if present == 0 || present == i64::MAX {
            hole = n != 0;
            continue;
        }
        if present > now || (n != 0 && present < times[n - 1]) {
            return GAP;
        }
        if hole {
            n = 0;
            hole = false;
        }
        if n == 0 || present != times[n - 1] {
            times[n] = present;
            n += 1;
        }
    }
    if n == 0 || now - times[n - 1] > 250 * MS {
        return EMPTY;
    }
    let last = times[n - 1];
    if ring.anchor == 0 {
        *ring = Ring { period, anchor: last };
        return SEED;
    }
    if period != ring.period {
        return GAP;
    }
    let Some(start) = times[..n].iter().position(|&t| t == ring.anchor) else { return GAP };
    if start + 1 == n {
        return EMPTY;
    }
    for (i, pair) in times[start..n].windows(2).enumerate() {
        let delta = pair[1] - pair[0];
        if !(MS..=250 * MS).contains(&delta) || delta * 2 < period {
            return GAP;
        }
        batch.dt[i].write(delta);
        batch.n.write((i + 1) as i32);
    }
    ring.anchor = last;
    NEW
}

#[no_mangle]
unsafe extern "C" fn rs_fas_decode(ring: &mut Ring, text: *mut c_char, now: i64, batch: &mut Batch) -> i32 {
    // SAFETY: the latency dump is a separate writable C string.
    decode(ring, unsafe { buffer(text) }, now, batch)
}

fn table(mut text: &mut [u8], limit: i32, mut emit: impl FnMut(usize, i64)) -> i32 {
    let mut n = 0;
    while let Some(word) = token(&mut text, b" \t\n\r") {
        if n >= limit {
            return -1;
        }
        let Some((v, used)) = decimal(word) else { return -1 };
        if used != word.len() || !(1000..=10_000_000).contains(&v) {
            return -1;
        }
        emit(n as usize, v);
        n += 1;
    }
    n
}

#[no_mangle]
unsafe extern "C" fn rs_fas_table(text: *mut c_char, out: *mut i64, limit: i32) -> i32 {
    // SAFETY: the input is writable and table emits only at indices below
    // limit; C provides that much separate LP64 long storage for the output.
    unsafe { table(buffer(text), limit, |i, v| out.add(i).write(v)) }
}

fn neighbor(freqs: &mut [u8], boost: &mut [u8], floor: i64, base: i64) -> i64 {
    let mut normal = [0; 256];
    let mut extra = [0; 256];
    let n = table(freqs, 256, |i, v| normal[i] = v);
    let m = table(boost, 256, |i, v| extra[i] = v);
    if n < 2 || m < 0 || floor <= 0 || base <= floor || base > 10_000_000 {
        return 0;
    }
    let mut known = false;
    let mut next = 0;
    for &f in &normal[..n as usize] {
        if extra[..m as usize].contains(&f) {
            continue;
        }
        known |= f == base;
        if f > floor && f < base {
            next = next.max(f);
        }
    }
    if !known || next * 100 < base * 85 || base - next > 400_000 {
        0
    } else {
        next
    }
}

#[no_mangle]
unsafe extern "C" fn rs_fas_neighbor(freqs: *mut c_char, boost: *mut c_char, floor: i64, base: i64) -> i64 {
    // SAFETY: normal and boost frequency lists are distinct writable C strings.
    unsafe { neighbor(buffer(freqs), buffer(boost), floor, base) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strict_inputs() {
        assert_eq!(decimal(b"9223372036854775807!"), Some((i64::MAX, 19)));
        assert_eq!(decimal(b"9223372036854775808"), None);
        let mut names = *b"a.b\na.b\n";
        let mut normal = *b"2000000 1700000 1900000";
        let mut boost = *b"1900000";
        assert_eq!(excluded(&mut names, b"a.b"), -1);
        assert_eq!(neighbor(&mut normal, &mut boost, 1000, 2000000), 1700000);
    }

    #[test]
    fn hole_breaks_continuity() {
        let mut r = Ring::default();
        let mut b = Batch { n: MaybeUninit::uninit(), dt: [MaybeUninit::uninit(); BATCH] };
        let now = 40 * MS;
        let mut first = *b"10000000\n1 10000000 2";
        let mut broken = *b"10000000\n1 10000000 2\n0 0 0\n1 30000000 2";
        let mut next = *b"10000000\n1 10000000 2\n1 30000000 2";
        assert_eq!(decode(&mut r, &mut first, now, &mut b), SEED);
        assert_eq!(decode(&mut r, &mut broken, now, &mut b), GAP);
        assert_eq!(r.anchor, 10 * MS);
        assert_eq!(decode(&mut r, &mut next, now, &mut b), NEW);
        assert_eq!(r.anchor, 30 * MS);
    }
}
