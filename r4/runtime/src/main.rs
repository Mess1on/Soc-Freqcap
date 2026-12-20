// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0
use socfreqd_runtime::{dispatch,Paths};
use std::process::ExitCode;

fn main() -> ExitCode {
    let args:Vec<_>=std::env::args_os().skip(1).collect();
    match dispatch(&Paths::android(), &args) {
        Some(code) => ExitCode::from(code as u8),
        // Never accidentally take ownership from an old script or a typo.
        None => {eprintln!("socfreqd: unsupported command; no device action performed"); ExitCode::from(64)}
    }
}
