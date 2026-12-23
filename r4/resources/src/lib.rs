//! Byte-oriented socfreqd APK commands. APK member names need not be UTF-8.
#![forbid(unsafe_code)]

mod android;
mod archive;
mod icon;

use std::ffi::{OsStr, OsString};
use std::io::{self, BufRead, Read, Write};
use std::os::unix::ffi::OsStrExt;
use std::path::Path;

pub use android::{appinfo_iconpath, appinfo_iconpath_into, appinfo_label, appinfo_label_into, pool_str, pool_str_into};
pub use icon::{icon_from_apk, png_dim, png_raw_dim, score_name, score_pixels, webp_dim, webp_raw_dim};

fn cstr(bytes: &[u8]) -> &[u8] {
    bytes.split(|&b| b == 0).next().unwrap_or_default()
}

fn le16(buf: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_le_bytes(buf.get(at..)?.get(..2)?.try_into().ok()?))
}

fn le32(buf: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_le_bytes(buf.get(at..)?.get(..4)?.try_into().ok()?))
}

fn score_line(line: &[u8], out: &mut dyn Write) -> io::Result<()> {
    let (size, name) = match line.iter().position(|&c| c == b'\t') {
        Some(n) if n > 0 && line[..n].iter().all(u8::is_ascii_digit) => {
            (&line[..n], &line[n + 1..])
        }
        _ => (b"0".as_slice(), line),
    };
    let score = score_name(name);
    if score >= 0 {
        write!(out, "{score}\t")?;
        out.write_all(size)?;
        out.write_all(b"\t")?;
        out.write_all(name)?;
        out.write_all(b"\n")?;
    }
    Ok(())
}

fn label_line(line: &[u8], out: &mut dyn Write) -> io::Result<()> {
    let Some(n) = line.iter().position(|&c| c == b'\t') else {
        return Ok(());
    };
    let apk = &line[n + 1..];
    if n > 0 && !apk.is_empty() {
        let name = appinfo_label(Path::new(OsStr::from_bytes(apk)));
        out.write_all(line)?;
        out.write_all(b"\t")?;
        out.write_all(&name)?;
        out.write_all(b"\n")?;
        out.flush()?;
    }
    Ok(())
}

// fgets(buf, N, stdin) takes at most N - 1 bytes, including the newline.
// Only score drains an overlong line. labels interprets each chunk separately.
fn batch(input: &mut dyn BufRead, out: &mut dyn Write, score: bool) -> io::Result<()> {
    let max = if score { 255 } else { 1023 };
    let mut buf = Vec::with_capacity(max);
    let mut draining = false;
    loop {
        buf.clear();
        let n = Read::take(&mut *input, max as u64).read_until(b'\n', &mut buf)?;
        if n == 0 {
            return Ok(());
        }
        let mut line = cstr(&buf);
        if draining || (score && line.len() == max && !line.ends_with(b"\n")) {
            draining = !buf.ends_with(b"\n");
            continue;
        }
        while matches!(line.last(), Some(b'\r' | b'\n')) {
            line = &line[..line.len() - 1];
        }
        if score {
            score_line(line, out)?;
        } else {
            label_line(line, out)?;
        }
    }
}

/// The first argument is the subcommand, not argv[0]. None leaves it to the caller.
pub fn dispatch(args: &[OsString]) -> Option<i32> {
    dispatch_io(args, &mut io::stdin().lock(), &mut io::stdout().lock(), &mut io::stderr().lock())
}

/// Same CLI contract with injected streams for tests and migration adapters.
/// Like the original CLI, a recognized command returns 0 even on read failure.
pub fn dispatch_io(
    args: &[OsString],
    input: &mut dyn BufRead,
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> Option<i32> {
    let path = args.get(1).map(Path::new);
    match args.first()?.as_bytes() {
        b"score" => { let _ = batch(input, out, true); }
        b"labels" => { let _ = batch(input, out, false); }
        b"icon" => {
            if let Some(path) = path {
                let declared = args.get(2).map(|s| s.as_bytes());
                if let Err(code) = icon_from_apk(path, declared, out) {
                    let _ = writeln!(err, "E/{code}");
                }
            }
        }
        b"label" | b"iconpath" => {
            if let Some(path) = path {
                let value = if args[0] == "label" {
                    appinfo_label(path)
                } else {
                    appinfo_iconpath(path)
                };
                let _ = out.write_all(&value);
            }
            let _ = out.write_all(b"\n");
        }
        _ => return None,
    }
    let _ = out.flush();
    Some(0)
}
