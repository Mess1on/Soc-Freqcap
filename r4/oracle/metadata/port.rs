// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0
//! Original pathname bytes and the full caller-owned slice are significant.
#![forbid(unsafe_code)]
use std::ffi::{c_int, OsStr};
use std::os::unix::ffi::OsStrExt;
use std::path::Path;

pub fn appinfo_label(apk: Option<&[u8]>, out: &mut [u8]) -> c_int {
    let Some(bytes) = apk else { return 0 };
    sf_resources::appinfo_label_into(Path::new(OsStr::from_bytes(bytes)), out)
}

pub fn appinfo_iconpath(apk: Option<&[u8]>, out: &mut [u8]) -> c_int {
    let Some(bytes) = apk else { return 0 };
    sf_resources::appinfo_iconpath_into(Path::new(OsStr::from_bytes(bytes)), out)
}
