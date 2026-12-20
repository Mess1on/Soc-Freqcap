// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0
use clap::ArgMatches;
use std::ffi::OsString;
use std::io::{self, Write};
use std::os::unix::ffi::OsStrExt;
use std::process::ExitCode;

pub fn run(command: &str, matches: &ArgMatches) -> ExitCode {
    let mut out = [0u8; 200];
    if let Some(path) = matches.get_many::<OsString>("args").and_then(|mut args| args.next()) {
        let apk = Some(path.as_os_str().as_bytes());
        match command {
            "label" => app_metadata_rs::port::appinfo_label(apk, &mut out[..128]),
            "iconpath" => app_metadata_rs::port::appinfo_iconpath(apk, &mut out),
            _ => return ExitCode::from(64),
        };
    }
    let mut stdout = io::stdout().lock();
    let end = out.iter().position(|&n| n == 0).unwrap_or(out.len());
    let _ = stdout.write_all(&out[..end]);
    let _ = stdout.write_all(b"\n");
    ExitCode::SUCCESS
}
