// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0
//! Same 63-byte window as the original thermal zone filter. A hardware
//! trip point is a threshold, not a temperature. Never index UTF-8 by char.
#![forbid(unsafe_code)]

pub fn thermal_type_ok(name: Option<&[u8]>) -> std::ffi::c_int {
    let Some(raw) = name else { return 0 };
    // A rolling four-byte window avoids rescanning the common non-matching
    // prefix. Bits outside ASCII letters cannot turn into c/g/p/s/t/u/o/i/r.
    let mut word = 0u32;
    let mut matched = false;
    for &b in &raw[..raw.len().min(63)] {
        if b == 0 { break; }
        word = (word << 8) | u32::from(b | 0x20);
        if word == u32::from_be_bytes(*b"trip") { return 0; }
        let last = word & 0x00ff_ffff;
        matched |= last == u32::from_be_bytes(*b"\0cpu")
            || last == u32::from_be_bytes(*b"\0gpu")
            || last == u32::from_be_bytes(*b"\0soc");
    }
    i32::from(matched)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn matches_ascii_oracle_for_each_byte_and_offset() {
        for pat in [b"cpu".as_slice(), b"GPU", b"sOc", b"TrIP", b"TRIPcpu"] {
            for off in [0, 1, 12, 57, 59, 60, 61, 62, 63] {
                let mut s = vec![b'x'; off];
                s.extend(pat);
                s.extend(b"_soc");
                for i in off..s.len() {
                    let saved = s[i];
                    for v in 0..=255 {
                        s[i] = v;
                        let input = s[..s.len().min(63)].split(|&b| b == 0).next().unwrap().to_ascii_lowercase();
                        let yes = !input.windows(4).any(|w| w == b"trip")
                            && input.windows(3).any(|w| matches!(w, b"cpu" | b"gpu" | b"soc"));
                        assert_eq!(thermal_type_ok(Some(&s)), i32::from(yes));
                    }
                    s[i] = saved;
                }
            }
        }
    }
    #[test]
    fn cut_is_in_bytes_and_trip_has_priority() {
        for (s, result) in [("soc", 1), ("skin", 0), ("Cpu-TriP-0", 0), ("GPU-zone", 1), ("vbat", 0)] {
            assert_eq!(thermal_type_ok(Some(s.as_bytes())), result);
        }
        for i in 57..=64 {
            let label = format!("{}CpU", "x".repeat(i));
            assert_eq!(thermal_type_ok(Some(label.as_bytes())), i32::from(i <= 60));
            let label = format!("GPU{}trip", "x".repeat(i - 3));
            assert_eq!(thermal_type_ok(Some(label.as_bytes())), i32::from(i > 59));
        }
        assert_eq!(thermal_type_ok(Some(b"soc\0trip")), 1);
        assert_eq!(thermal_type_ok(None), 0);
    }
}
