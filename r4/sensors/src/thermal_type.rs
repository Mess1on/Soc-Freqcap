// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0
//! Same 63-byte window as the original thermal zone filter. A hardware
//! trip point is a threshold, not a temperature. Never index UTF-8 by char.
#![forbid(unsafe_code)]

pub fn thermal_type_ok(name: Option<&[u8]>) -> std::ffi::c_int {
    let Some(raw) = name else { return 0 };
    let bytes = &raw[..raw.len().min(63)];
    let bytes = bytes.split(|b| *b == 0).next().unwrap_or_default();
    if bytes.windows(4).any(|s| s.eq_ignore_ascii_case(b"trip")) {
        return 0;
    }
    i32::from(bytes.windows(3).any(|s| {
        s.eq_ignore_ascii_case(b"cpu") || s.eq_ignore_ascii_case(b"gpu") || s.eq_ignore_ascii_case(b"soc")
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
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
