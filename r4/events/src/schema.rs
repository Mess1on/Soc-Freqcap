// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0
//! Only the R3 power:cpu_frequency_limits schema can authorize context loads.
use crate::{errno, Result, N};
use libc::{ENODEV, ENOENT, ENOTDIR, EOVERFLOW, EPROTO};
use std::fs::{File, OpenOptions};
use std::io::{ErrorKind, Read};
use std::os::unix::fs::OpenOptionsExt;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct Layout {
    pub id: u32,
    pub maximum: u32,
    pub cpu: u32,
}

fn open(path: &str) -> Result<File> {
    OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK | libc::O_CLOEXEC)
        .open(path)
        .map_err(errno)
}

fn read(mut file: impl Read, buf: &mut [u8]) -> Result<&[u8]> {
    let mut n = 0;
    while n < buf.len() {
        match file.read(&mut buf[n..]) {
            Ok(0) => break,
            Ok(len) => n += len,
            Err(e) if e.kind() == ErrorKind::Interrupted => continue,
            Err(e) => return Err(errno(e)),
        }
    }
    if n == buf.len() {
        Err(EOVERFLOW)
    } else if n == 0 || buf[..n].contains(&0) {
        Err(EPROTO)
    } else {
        Ok(&buf[..n])
    }
}

struct Text<'a>(&'a [u8]);

impl Text<'_> {
    fn skip(&mut self) {
        while matches!(self.0.first(), Some(b' ' | b'\t' | b'\r' | b'\n')) {
            self.0 = &self.0[1..];
        }
    }

    fn end(&mut self) -> bool {
        self.skip();
        self.0.is_empty()
    }

    fn word(&mut self, word: &[u8]) -> bool {
        self.skip();
        if let Some(rest) = self.0.strip_prefix(word) {
            self.0 = rest;
            true
        } else {
            false
        }
    }

    fn num(&mut self) -> Option<u32> {
        self.skip();
        let mut val = 0;
        let start = self.0.len();
        while let Some(&byte) = self.0.first() {
            if !byte.is_ascii_digit() {
                break;
            }
            val = val * 10 + u32::from(byte - b'0');
            if val > 65535 {
                return None;
            }
            self.0 = &self.0[1..];
        }
        (start != self.0.len()).then_some(val)
    }

    fn property(&mut self, name: &[u8]) -> Option<u32> {
        self.word(name).then_some(())?;
        let value = self.num()?;
        self.word(b";").then_some(value)
    }
}

fn parse(id: &[u8], format: &[u8]) -> Option<Layout> {
    let mut number = Text(id);
    let id = number.num()?;
    let mut text = Text(format);
    if id == 0
        || !number.end()
        || !text.word(b"name:")
        || !text.word(b"cpu_frequency_limits")
        || !text.word(b"ID:")
        || text.num()? != id
        || !text.word(b"format:")
    {
        return None;
    }
    let (mut fields, mut offsets) = (0u32, 0u32);
    let mut layout = Layout { id, maximum: 0, cpu: 0 };
    while text.word(b"field:") {
        text.skip();
        let end = text.0.iter().position(|&c| c == b';')?;
        if end > 80 {
            return None;
        }
        let decl = &text.0[..end];
        let split = decl.iter().rposition(|&c| c == b' ' || c == b'\t')?;
        let mut ty = Text(&decl[..split]);
        let name = &decl[split + 1..];
        text.0 = &text.0[end + 1..];
        let off = text.property(b"offset:")?;
        let size = text.property(b"size:")?;
        let sign = text.property(b"signed:")?;
        if name.starts_with(b"common_") {
            if size == 0 || off + size > 8 || sign > 1 {
                return None;
            }
            continue; // No common header word is read from a sample.
        }
        if !(ty.word(b"u32") || ty.word(b"unsigned int") || ty.word(b"__u32"))
            || !ty.end()
            || sign != 0
            || size != 4
            || !matches!(off, 8 | 12 | 16)
            || offsets & (1 << off) != 0
        {
            return None;
        }
        offsets |= 1 << off;
        match name {
            b"max_freq" => {
                layout.maximum = off;
                fields |= 1;
            }
            b"cpu_id" => {
                layout.cpu = off;
                fields |= 2;
            }
            b"min_freq" => fields |= 4,
            _ => return None,
        }
    }
    (fields == 7 && (text.end() || text.word(b"print fmt:"))).then_some(layout)
}

const ROOTS: [&str; 2] = [
    "/sys/kernel/tracing/events/power/cpu_frequency_limits",
    "/sys/kernel/debug/tracing/events/power/cpu_frequency_limits",
];

fn discover_with<R: Read>(mut fetch: impl FnMut(&str) -> Result<R>) -> Result<Layout> {
    let mut id_buf = [0; 32];
    let mut text_buf = [0; 4096];
    for root in ROOTS {
        let id = match fetch(&format!("{root}/id")) {
            Ok(f) => read(f, &mut id_buf),
            Err(e) => Err(e),
        };
        let id = match id {
            Err(ENOENT | ENOTDIR) if root == ROOTS[0] => continue,
            result => result?,
        };
        let text = read(fetch(&format!("{root}/format"))?, &mut text_buf)?;
        return parse(id, text).ok_or(EPROTO);
    }
    Err(ENOENT)
}

pub(crate) fn discover() -> Result<Layout> {
    discover_with(open)
}

fn cpus(text: &[u8]) -> Option<u32> {
    let mut p = Text(text);
    let mut mask = 0;
    loop {
        let lo = p.num()?;
        let hi = if p.word(b"-") { p.num()? } else { lo };
        if lo > hi {
            return None;
        }
        for i in lo..=hi.min(N as u32 - 1) {
            mask |= 1 << i;
        }
        if !p.word(b",") {
            return (p.end() && mask != 0).then_some(mask);
        }
    }
}

pub(crate) fn online() -> Result<u32> {
    let mut buf = [0; 256];
    let data = read(open("/sys/devices/system/cpu/online")?, &mut buf)?;
    cpus(data).ok_or(ENODEV)
}

#[cfg(test)]
mod tests {
    use super::*;

    const FORMAT: &str = "name: cpu_frequency_limits\nID: 246\nformat:\n\
        field:int common_pid; offset:4; size:4; signed:1;\n\
        field:u32 min_freq; offset:8; size:4; signed:0;\n\
        field:u32 max_freq; offset:12; size:4; signed:0;\n\
        field:u32 cpu_id; offset:16; size:4; signed:0;\nprint fmt: \"...\"";

    #[test]
    fn r3_schema_and_field_permutation() {
        let layout = Layout { id: 246, maximum: 12, cpu: 16 };
        assert_eq!(parse(b"246\n", FORMAT.as_bytes()), Some(layout));
        let reordered = FORMAT
            .replace("u32 cpu_id", "unsigned int max_freq")
            .replace("u32 max_freq", "__u32\tcpu_id");
        assert_eq!(
            parse(b" 0246", reordered.as_bytes()),
            Some(Layout { maximum: 16, cpu: 12, ..layout })
        );
    }

    #[test]
    fn rejects_unknown_truncated_or_overlapping_contexts() {
        for id in ["0", "", "247", "246x", "-246", "65536"] {
            assert_eq!(parse(id.as_bytes(), FORMAT.as_bytes()), None);
        }
        for (old, new) in [
            ("frequency_limits", "frequency"),
            ("offset:12", "offset:16"),
            ("offset:12", "offset:10"),
            ("offset:12", "offset:4"),
            ("offset:16", "offset:20"),
            ("offset:4", "offset:5"),
            ("u32 max_freq", "int max_freq"),
            ("u32 max_freq", "u32x max_freq"),
            ("max_freq", "cpu_id"),
            ("min_freq", "foo"),
            ("signed:0", "signed:1"),
            ("size:4", "size:8"),
            ("print fmt:", "extra:"),
        ] {
            assert_eq!(parse(b"246", FORMAT.replace(old, new).as_bytes()), None, "{new}");
        }
        assert_eq!(parse(b"246", &FORMAT.as_bytes()[..90]), None);
    }

    #[test]
    fn bounded_reads_and_discovery_fallback() {
        let mut buf = [0; 3];
        assert_eq!(read(&b""[..], &mut buf), Err(EPROTO));
        assert_eq!(read(&b"1\0"[..], &mut buf), Err(EPROTO));
        assert_eq!(read(&b"123"[..], &mut buf), Err(EOVERFLOW));
        assert_eq!(read(&b"12"[..], &mut buf), Ok(&b"12"[..]));
        for err in [ENOENT, ENOTDIR, libc::EACCES] {
            let mut calls = 0;
            let result = discover_with(|path| {
                calls += 1;
                if path.starts_with(ROOTS[0]) {
                    Err(err)
                } else if path.ends_with("/id") {
                    Ok(&b"246"[..])
                } else {
                    Ok(FORMAT.as_bytes())
                }
            });
            if err == libc::EACCES {
                assert_eq!((result, calls), (Err(err), 1));
            } else {
                assert_eq!((result.map(|v| v.id), calls), (Ok(246), 3));
            }
        }
        let missing_format = discover_with(|path| {
            assert!(path.starts_with(ROOTS[0]));
            if path.ends_with("/id") { Ok(&b"246"[..]) } else { Err(ENOENT) }
        });
        assert_eq!(missing_format, Err(ENOENT));
    }

    #[test]
    fn cpu_sets_are_bounded_and_fully_consumed() {
        assert_eq!(cpus(b"0-5,6,7\n"), Some(255));
        assert_eq!(cpus(b"0-65535"), Some(0xffff));
        assert_eq!(cpus(b"15,15, 0 - 1,32"), Some(0x8003));
        for input in ["", "7-3", "1,", "2,65536", "1-", "2a", "16-17", "1 3"] {
            assert_eq!(cpus(input.as_bytes()), None);
        }
    }
}
