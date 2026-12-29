// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0
//! Pure configuration filter. No paths, device writes or daemon ownership:
//! CLI and file transactions use the same pure planner under the API lock.
mod schema;
mod update;
mod view;
#[cfg(test)]
mod tests;

use crate::config::LIMIT;
use std::ffi::OsString;
use std::io::{self, Read, Write};

#[derive(Debug, PartialEq)]
pub(crate) struct Error(pub(crate) i32, pub(crate) String);

fn error(reason: &str) -> Error {
    Error(1, reason.into())
}

pub(crate) fn execute(args: &[&str], mut input: impl Read) -> Result<String, Error> {
    let Some((&cmd, rest)) = args.split_first() else { return Err(error("BAD_ARGS")); };
    if cmd == "conf_keys" && rest.is_empty() {
        return Ok(schema::keys(false).join("\n") + "\n");
    }
    if cmd == "sleep-edit" {
        let [key, value] = rest else {return Err(error("BAD_ARGS"))};
        let mut raw = String::new();
        input.take(65537).read_to_string(&mut raw).map_err(|_| error("NO_CONF"))?;
        if raw.len()>65536 || raw.contains('\0') {return Err(error("NO_CONF"));}
        return crate::sleep_caps::edit(&raw, key, value).ok_or_else(||error("BAD_KV"));
    }
    let read = matches!(cmd, "conf_get" | "conf_sync" | "conf_export");
    if (read && !rest.is_empty()) || (!read && !matches!(cmd, "conf_set" | "conf_set_many" | "conf_import_many")) {
        return Err(error("BAD_ARGS"));
    }
    let io_error = || if read { Error(4, "NO_CONF".into()) } else { Error(5, "WRITE".into()) };
    let mut buf = Vec::new();
    input.by_ref().take(LIMIT as u64 + 1).read_to_end(&mut buf).map_err(|_| io_error())?;
    if buf.len() > LIMIT { return Err(io_error()); }
    if read {
        // A bad byte must not terminate a line and turn a corrupt gate into 0 or 1.
        for byte in &mut buf { if *byte == 0 { *byte = b'?'; } }
        return Ok(view::render(&String::from_utf8_lossy(&buf), cmd == "conf_export"));
    }
    if buf.contains(&0) { return Err(io_error()); }
    let text = std::str::from_utf8(&buf).map_err(|_| io_error())?;
    let (count, body) = update::plan(text, cmd, rest)?;
    if body.len() > LIMIT { return Err(io_error()); }
    Ok(format!("OK {count}\n{body}"))
}

pub(super) fn run(args: &[OsString]) -> i32 {
    let Some(args) = args.iter().map(|s| s.to_str()).collect::<Option<Vec<_>>>() else {
        eprintln!("E/BAD_ARGS");
        return 1;
    };
    match execute(&args, io::stdin().lock()) {
        Ok(text) => {
            let mut out = io::stdout().lock();
            if out.write_all(text.as_bytes()).and_then(|_| out.flush()).is_err() {
                eprintln!("E/WRITE");
                return 5;
            }
            0
        }
        Err(Error(code, reason)) => { eprintln!("E/{reason}"); code }
    }
}
