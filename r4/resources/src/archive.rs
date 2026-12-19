//! Bounded, read-only ZIP directory. Never materialize every entry or extract paths.
use crate::{cstr, le16, le32};
use miniz_oxide::inflate::core::{decompress, inflate_flags, DecompressorOxide};
use miniz_oxide::inflate::decompress_to_vec_with_limit;
use std::fs::File;
use std::io::{Seek, SeekFrom};
use std::os::unix::fs::FileExt;
use std::path::Path;

const MIB: usize = 1 << 20;
const WINDOW: usize = 4 * MIB;
const MAX_CD: usize = 128 * MIB;
const MAX_RESOURCE: usize = 16 * MIB;

pub(crate) struct Archive {
    file: File,
    bytes: Vec<u8>,
    start: usize,
}

#[derive(Clone, Copy)]
pub(crate) struct Entry<'a> {
    pub name: &'a [u8],
    pub compressed: usize,
    original: usize,
    local: u64,
    method: u16,
}

fn read(file: &File, at: u64, size: usize) -> Option<Vec<u8>> {
    let mut bytes = Vec::new();
    bytes.try_reserve_exact(size).ok()?;
    bytes.resize(size, 0);
    file.read_exact_at(&mut bytes, at).ok()?;
    Some(bytes)
}

fn le64(b: &[u8], pos: usize) -> Option<u64> {
    Some(u64::from_le_bytes(b.get(pos..)?.get(..8)?.try_into().ok()?))
}

// Look for the first EOCD in the last 64 KiB like the two original readers.
// ZIP64 locator offsets are absolute even when the tail window starts above 0.
fn directory(tail: &[u8], base: u64, icons: bool) -> Option<(u64, usize)> {
    let first = tail.len().saturating_sub(65536);
    let end = (first..=tail.len().checked_sub(22)?)
        .find(|&i| le32(tail, i) == Some(0x06054b50))?;
    let mut size = u64::from(le32(tail, end + 12)?);
    let mut offset = u64::from(le32(tail, end + 16)?);
    let sentinel = u64::from(u32::MAX);
    if size == sentinel || offset == sentinel {
        let loc = tail.get(end.checked_sub(20)?..end)?;
        if le32(loc, 0)? != 0x07064b50 {
            return None;
        }
        let relative = le64(loc, 8)?.checked_sub(base)?;
        let record = tail.get(usize::try_from(relative).ok()?..)?;
        if le32(record, 0)? != 0x06064b50 {
            return None;
        }
        size = le64(record, 40)?;
        offset = le64(record, 48)?;
        // icon.c also recognizes the extended pair after the fixed record.
        if icons && record.len() >= 72 {
            if size == sentinel {
                size = le64(record, 56)?;
            }
            if offset == sentinel {
                offset = le64(record, 64)?;
            }
        }
    }
    if size > MAX_CD as u64 || offset > sentinel {
        return None;
    }
    Some((offset, size as usize))
}

impl Archive {
    pub fn open(path: &Path, icons: bool) -> Result<Self, &'static str> {
        let mut file = File::open(path).map_err(|_| "OPEN")?;
        let len = file.seek(SeekFrom::End(0)).map_err(|_| "OPEN")?;
        if len > 1 << 32 {
            return Err("TOOBIG");
        }
        let base = len.saturating_sub(WINDOW as u64);
        let mut bytes = read(&file, base, (len - base) as usize).ok_or("OPEN")?;
        let (off, size) = directory(&bytes, base, icons).ok_or("OPEN")?;
        if off + size as u64 > len {
            return Err("OPEN");
        }
        let start = if off >= base {
            let pos = (off - base) as usize;
            bytes.truncate(pos + size);
            pos
        } else {
            if size == 0 {
                return Err("OPEN");
            }
            drop(bytes);
            bytes = read(&file, off, size).ok_or("OPEN")?;
            0
        };
        Ok(Self { file, bytes, start })
    }

    pub fn entries(&self, name_cap: usize) -> impl Iterator<Item = Entry<'_>> {
        let mut cd = &self.bytes[self.start..];
        std::iter::from_fn(move || loop {
            let header = cd.get(..46)?;
            if le32(header, 0)? != 0x02014b50 {
                return None;
            }
            let n = usize::from(le16(header, 28)?);
            let extra = usize::from(le16(header, 30)?);
            let comment = usize::from(le16(header, 32)?);
            let name = cd.get(46..46 + n)?;
            cd = cd.get(46 + n + extra + comment..).unwrap_or_default();
            if n < name_cap {
                return Some(Entry {
                    name: cstr(name),
                    compressed: le32(header, 20)? as usize,
                    original: le32(header, 24)? as usize,
                    local: u64::from(le32(header, 42)?),
                    method: le16(header, 10)?,
                });
            }
        })
    }

    // zipalign can pad the local extra field without changing the central one.
    fn data_at(&self, entry: Entry<'_>) -> Option<u64> {
        let mut header = [0; 30];
        self.file.read_exact_at(&mut header, entry.local).ok()?;
        if le32(&header, 0)? != 0x04034b50 {
            return None;
        }
        Some(entry.local + 30 + u64::from(le16(&header, 26)?) + u64::from(le16(&header, 28)?))
    }

    pub fn resource(&self, name: &[u8]) -> Option<Vec<u8>> {
        let e = self.entries(200).find(|e| e.name == name)?;
        let limit = match e.method {
            0 => MAX_RESOURCE,
            8 if e.original == 0 => e.compressed.saturating_mul(4).saturating_add(65536).min(MAX_RESOURCE),
            8 if e.original <= MAX_RESOURCE => e.original,
            _ => return None,
        };
        self.payload(e, MAX_RESOURCE, limit)
    }

    pub fn image(&self, e: Entry<'_>) -> Option<Vec<u8>> {
        self.payload(e, 4 * MIB, 8 * MIB)
    }

    fn payload(&self, e: Entry<'_>, input_limit: usize, output_limit: usize) -> Option<Vec<u8>> {
        if e.compressed == 0 || e.compressed > input_limit {
            return None;
        }
        let bytes = read(&self.file, self.data_at(e)?, e.compressed)?;
        if e.method != 8 {
            // The image path historically passes non-DEFLATE bytes through.
            // Metadata rejects unsupported methods before reaching this point.
            return Some(bytes);
        }
        let body = decompress_to_vec_with_limit(&bytes, output_limit).ok()?;
        (!body.is_empty()).then_some(body)
    }

    // Only peek during pixel fallback. A prefix need not reach stream end;
    // the eventual output must independently pass the full decode above.
    pub fn peek_score(&self, e: Entry<'_>, score: impl Fn(&[u8]) -> i32) -> Option<i32> {
        let pos = self.data_at(e)?;
        let mut raw = [0; 2048];
        let n = e.compressed.min(32);
        self.file.read_exact_at(&mut raw[..n], pos).ok()?;
        if e.method == 8 {
            let m = e.compressed.min(raw.len());
            if self.file.read_exact_at(&mut raw[n..m], pos + n as u64).is_ok() {
                let mut decoded = [0; 2048];
                let mut state = DecompressorOxide::new();
                let mut flags = inflate_flags::TINFL_FLAG_USING_NON_WRAPPING_OUTPUT_BUF;
                if m < e.compressed {
                    flags |= inflate_flags::TINFL_FLAG_HAS_MORE_INPUT;
                }
                let (_, _, count) = decompress(&mut state, &raw[..m], &mut decoded, 0, flags);
                let rank = score(&decoded[..count]);
                if rank >= 0 {
                    return Some(rank);
                }
            }
        }
        Some(score(&raw[..n]))
    }
}
