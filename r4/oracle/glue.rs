// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0
//! Actual Rust command dispatch. Generated original-mode switch and fallback
//! reporting remain in the unmodified front door, outside this unit.
use std::{ffi::OsString,process::ExitCode};
use clap::ArgMatches;
use socfreqd_runtime::{Paths,cores,dispatch};

pub fn run(command: &str, matches:&ArgMatches)->ExitCode {
    let mut args=vec![OsString::from(command)];
    args.extend(matches.get_many::<OsString>("args").into_iter().flatten().cloned());
    let paths=Paths::android();
    if command=="cores" {
        print!("{}",cores::report_with(&paths,true,core_load_rs::port::core_load_pct));
        return ExitCode::SUCCESS;
    }
    match dispatch(&paths,&args){
        Some(code)=>ExitCode::from(code as u8),
        None=>{eprintln!("No Rust handler for {command}");ExitCode::from(64)}
    }
}
