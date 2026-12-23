//! Android binary XML and the dense ResTable subset used by the R3 daemon.
use crate::archive::Archive;
use crate::icon::{basename, bitmap, contains};
use crate::{cstr, le16, le32};
use std::path::Path;

const LABEL: usize = 128;
const PATH: usize = 200;
const DEPTH: usize = 12;
const STRING: u8 = 3;
const REFERENCE: u8 = 1;

#[derive(Clone, Copy)]
struct Chunk<'a> {
    kind: u16,
    header: usize,
    data: &'a [u8],
}

impl<'a> Chunk<'a> {
    fn parse(buf: &'a [u8]) -> Option<Self> {
        let kind = le16(buf, 0)?;
        let header = usize::from(le16(buf, 2)?);
        let data = buf.get(..le32(buf, 4)? as usize)?;
        if header < 8 || header > data.len() {
            return None;
        }
        Some(Self { kind, header, data })
    }

    fn children(self) -> impl Iterator<Item = Self> {
        let mut rest = &self.data[self.header..];
        std::iter::from_fn(move || {
            let child = Self::parse(rest)?;
            rest = &rest[child.data.len()..];
            Some(child)
        })
    }
}

fn length8(bytes: &[u8]) -> Option<(usize, &[u8])> {
    let (&first, rest) = bytes.split_first()?;
    if first < 128 {
        return Some((usize::from(first), rest));
    }
    let (&second, rest) = rest.split_first()?;
    Some((usize::from(u16::from_be_bytes([first & 127, second])), rest))
}

fn utf16(bytes: &[u8], max: usize) -> Option<Vec<u8>> {
    let first = usize::from(le16(bytes, 0)?);
    let (chars, bytes) = if first & 0x8000 != 0 {
        (((first & 0x7fff) << 16) | usize::from(le16(bytes, 2)?), bytes.get(4..)?)
    } else {
        (first, bytes.get(2..)?)
    };
    let data = bytes.get(..chars.min(4096) * 2)?;
    let units = data.chunks_exact(2).map(|p| u16::from_le_bytes([p[0], p[1]]));
    let mut text = Vec::new();
    for decoded in char::decode_utf16(units) {
        let mut buf = [0; 4];
        let encoded = match decoded {
            Ok(c) => c.encode_utf8(&mut buf).as_bytes(),
            Err(err) => {
                // u16_to_u8 preserves a lone surrogate's three bytes. Do not
                // silently change legacy byte output through String::from_utf16_lossy.
                let unit = err.unpaired_surrogate();
                buf[0] = 0xe0 | (unit >> 12) as u8;
                buf[1] = 0x80 | ((unit >> 6) & 63) as u8;
                buf[2] = 0x80 | (unit & 63) as u8;
                &buf[..3]
            }
        };
        if text.len() + encoded.len() > max {
            break;
        }
        text.extend_from_slice(encoded);
    }
    Some(text)
}

// Capacity is the C destination size, including the trailing NUL. All offset
// lookups are relative to the pool, not to the rest of the containing file.
pub fn pool_str(pool: &[u8], index: u32, capacity: usize) -> Option<Vec<u8>> {
    let raw = pool_bytes(pool, index, capacity)?;
    Some(cstr(&raw).to_vec())
}

// A resource reference writes directly into the caller buffer. Keep its
// bytes after an embedded NUL; ordinary name/path lookups are C strings.
fn pool_bytes(pool: &[u8], index: u32, capacity: usize) -> Option<Vec<u8>> {
    decode_pool(pool, index, capacity).filter(|value| !value.is_empty() && value[0] != 0)
}

/// R3 pool_str writes the entire decoded prefix, even after embedded NULs.
/// Its boolean return only describes the first byte, not the write length.
pub fn pool_str_into(pool: &[u8], index: u32, out: &mut [u8]) -> i32 {
    let Some(first) = out.first_mut() else { return 0; };
    *first = 0;
    let Some(bytes) = decode_pool(pool, index, out.len()) else { return 0; };
    out[..bytes.len()].copy_from_slice(&bytes);
    out[bytes.len()] = 0;
    i32::from(out[0] != 0)
}

fn decode_pool(pool: &[u8], index: u32, capacity: usize) -> Option<Vec<u8>> {
    let chunk = Chunk::parse(pool)?;
    let p = chunk.data;
    let max = capacity.checked_sub(1)?;
    if chunk.kind != 1 || chunk.header < 28 || index >= le32(p, 8)? {
        return None;
    }
    let start = le32(p, 20)? as usize;
    let offsets = p.get(chunk.header..start)?;
    let at = (index as usize).checked_mul(4)?;
    let data = p.get(start..)?.get(le32(offsets, at)? as usize..)?;
    let value = if le32(p, 16)? & 0x100 != 0 {
        // Android UTF-8 prefixes encode both UTF-16 units and bytes.
        let (_, rest) = length8(data)?;
        let (bytes, rest) = length8(rest)?;
        rest.get(..bytes.min(max))?.to_vec()
    } else {
        utf16(data, max)?
    };
    Some(value)
}

struct Table<'a> {
    root: Chunk<'a>,
    strings: &'a [u8],
}

impl<'a> Table<'a> {
    fn open(bytes: &'a [u8]) -> Option<Self> {
        let root = Chunk::parse(bytes)?;
        if root.kind != 2 || root.header < 12 {
            return None;
        }
        let global = root.children().find(|c| matches!(c.kind, 1 | 0x200))?;
        (global.kind == 1).then_some(Self { root, strings: global.data })
    }

    fn resolve(&self, id: u32, cap: usize) -> Option<Vec<u8>> {
        let raw = self.resolve_bytes(id, cap)?;
        Some(cstr(&raw).to_vec())
    }

    fn resolve_bytes(&self, id: u32, cap: usize) -> Option<Vec<u8>> {
        let package = id >> 24;
        let ty = (id >> 16) & 255;
        let entry = (id & 65535) as usize;
        if package == 0 || ty == 0 {
            return None;
        }
        for p in self.root.children() {
            if p.kind != 0x200 || le32(p.data, 8) != Some(package) {
                continue;
            }
            for block in p.children() {
                if block.kind != 0x201 || le32(block.data, 8) != Some(ty) {
                    continue;
                }
                if let Some(idx) = string_index(block, entry) {
                    if let Some(text) = pool_bytes(self.strings, idx, cap) {
                        return Some(text);
                    }
                }
            }
        }
        None
    }
}

fn string_index(block: Chunk<'_>, entry: usize) -> Option<u32> {
    let data = block.data;
    let count = le32(data, 12)? as usize;
    let start = le32(data, 16)? as usize;
    if block.header < 20 || entry >= count || start.checked_sub(block.header)? != count.checked_mul(4)? {
        return None;
    }
    let offsets = data.get(block.header..start)?;
    let offset = le32(offsets, entry * 4)? as usize;
    let item = data.get(start..)?.get(offset..)?;
    let header = usize::from(le16(item, 0)?);
    // Weak (0x04) has no value. ORIG (0x02) still uses the first value.
    if header < 8 || le16(item, 2)? & 4 != 0 {
        return None;
    }
    let value = item.get(header..)?;
    if *value.get(3)? != STRING {
        return None;
    }
    le32(value, 4)
}

struct Xml<'a> {
    root: Chunk<'a>,
    pool: &'a [u8],
    map: &'a [u8],
}

struct Element<'a> {
    tag: Vec<u8>,
    records: std::slice::ChunksExact<'a, u8>,
}

impl<'a> Xml<'a> {
    fn open(bytes: &'a [u8]) -> Option<Self> {
        // R3 falls back to the actual XML size for zero or oversized totals.
        // Keep nested chunks (including ARSC entries) strictly bounded.
        let size = le32(bytes, 4)? as usize;
        let root = if size == 0 || size > bytes.len() {
            let header = usize::from(le16(bytes, 2)?);
            if !(8..=bytes.len()).contains(&header) { return None; }
            Chunk { kind: le16(bytes, 0)?, header, data: bytes }
        } else { Chunk::parse(bytes)? };
        if root.kind != 3 {
            return None;
        }
        let mut pool = None;
        let mut map = &[][..];
        for child in root.children() {
            match child.kind {
                1 if pool.is_none() => pool = Some(child.data),
                0x180 => map = &child.data[8..],
                _ => {}
            }
        }
        Some(Self { root, pool: pool?, map })
    }

    fn element(&self, node: Chunk<'a>) -> Option<Element<'a>> {
        let ext = node.data.get(16..)?;
        let start = usize::from(le16(ext, 8)?);
        let stride = match le16(ext, 10)? {
            0 => 20,
            size => usize::from(size),
        };
        let count = usize::from(le16(ext, 12)?);
        if start < 8 || stride < 20 {
            return None;
        }
        let attrs = ext.get(start..)?.get(..count.checked_mul(stride)?)?;
        let tag = pool_str(self.pool, le32(ext, 4)?, 24).unwrap_or_default();
        Some(Element { tag, records: attrs.chunks_exact(stride) })
    }

    fn key(&self, rec: &[u8]) -> Option<Vec<u8>> {
        let index = le32(rec, 4)?;
        if le32(self.map, (index as usize).checked_mul(4)?)? == 0 {
            return None;
        }
        pool_str(self.pool, index, 24)
    }

    fn value(&self, rec: &[u8]) -> Option<Value> {
        let data = le32(rec, 16)?;
        match rec[15] {
            STRING => pool_str(self.pool, data, LABEL).map(Value::Text),
            REFERENCE if data != 0 => Some(Value::Resource(data)),
            _ => None,
        }
    }

    fn foreground(&self) -> Option<u32> {
        let mut first = None;
        for node in self.root.children().filter(|c| c.kind == 0x102) {
            let Some(element) = self.element(node) else { continue };
            for rec in element.records {
                // R3 checks the low half of rawValue at +8, not size at +12.
                if le16(rec, 8) != Some(8) || rec[15] != REFERENCE {
                    continue;
                }
                let id = le32(rec, 16)?;
                if element.tag == b"foreground" {
                    return (id != 0).then_some(id);
                }
                if id != 0 && first.is_none() {
                    first = Some(id);
                }
            }
        }
        first
    }
}

#[derive(Clone)]
enum Value {
    Text(Vec<u8>),
    Resource(u32),
}

impl Value {
    fn resolve(&self, table: Option<&Table<'_>>, cap: usize) -> Option<Vec<u8>> {
        match self {
            Self::Text(text) => Some(text[..text.len().min(cap - 1)].to_vec()),
            Self::Resource(id) => table?.resolve(*id, cap),
        }
    }
}

#[derive(Clone, Default)]
struct Attributes {
    label: Option<Value>,
    icon: Option<Value>,
}

#[derive(Default)]
struct Frame {
    activity: bool,
    filter: bool,
    main: bool,
    launcher: bool,
    attrs: Attributes,
}

struct Info {
    label: Vec<u8>,
    icon: Vec<u8>,
}

// R3's caller owns the entire output buffer. Copy, clean and trim in
// that order: truncation and the bytes after the first NUL are observable.
fn scrub(out: &mut [u8], len: usize) {
    let mut end = 0;
    for i in 0..len {
        let b = match out[i] {
            b'\r' | b'\n' | b'\t' => b' ',
            0..=31 => continue,
            b => b,
        };
        out[end] = b;
        end += 1;
    }
    out[end] = 0;
    while end > 0 && out[end - 1] == b' ' {
        end -= 1;
        out[end] = 0;
    }
    let first = out[..end].iter().take_while(|&&v| v == b' ').count();
    if first > 0 { out.copy_within(first..=end, 0); }
}

fn scan(xml: &Xml<'_>, table: Option<&Table<'_>>, label_cap: usize) -> Info {
    let mut app = Attributes::default();
    let mut chosen = Attributes::default();
    let mut stack: Vec<Frame> = Vec::with_capacity(DEPTH);
    for node in xml.root.children() {
        if node.kind == 0x103 {
            let Some(frame) = stack.pop() else { continue };
            if frame.filter && frame.main && frame.launcher {
                if let Some(act) = stack.iter().rev().find(|p| p.activity) {
                    if chosen.label.is_none() {
                        chosen.label.clone_from(&act.attrs.label);
                    }
                    if chosen.icon.is_none() {
                        chosen.icon.clone_from(&act.attrs.icon);
                    }
                }
            }
            continue;
        }
        if node.kind != 0x102 {
            continue;
        }
        let Some(element) = xml.element(node) else { continue };
        let tag = element.tag.as_slice();
        let mut frame = Frame {
            activity: matches!(tag, b"activity" | b"activity-alias"),
            filter: tag == b"intent-filter",
            ..Frame::default()
        };
        // The fixed stack saturates, replacing its last slot at depth 12.
        let saturated = stack.len() == DEPTH;
        if saturated {
            stack.pop();
        }
        if matches!(tag, b"action" | b"category") && !saturated {
            if let Some(parent) = stack.last_mut().filter(|p| p.filter) {
                for rec in element.records {
                    if xml.key(rec).as_deref() != Some(b"name") {
                        continue;
                    }
                    let name = xml.value(rec).and_then(|v| v.resolve(table, 64));
                    match name.as_deref() {
                        Some(b"android.intent.action.MAIN") => parent.main = true,
                        Some(b"android.intent.category.LAUNCHER") => parent.launcher = true,
                        _ => {}
                    }
                }
            }
        } else if frame.activity || tag == b"application" {
            for rec in element.records {
                match xml.key(rec).as_deref() {
                    Some(b"label") => frame.attrs.label = xml.value(rec),
                    Some(b"icon") => frame.attrs.icon = xml.value(rec),
                    _ => {}
                }
            }
            if tag == b"application" {
                app.clone_from(&frame.attrs);
            }
        }
        stack.push(frame);
    }
    // A missing reference in the selected activity is not a reason to discard
    // a valid application-level value. Scrub only *after* this decision.
    let pick = |act: Option<Value>, fallback: Option<Value>, cap| {
        act.and_then(|v| v.resolve(table, cap))
            .or_else(|| fallback.and_then(|v| v.resolve(table, cap)))
            .unwrap_or_default()
    };
    let resolve_label = |v: Value| match v {
        Value::Resource(id) => table?.resolve_bytes(id, label_cap),
        _ => v.resolve(table, label_cap),
    };
    let label = chosen.label.and_then(resolve_label)
        .or_else(|| app.label.and_then(resolve_label)).unwrap_or_default();
    let mut icon = pick(chosen.icon, app.icon, PATH);
    if icon.iter().any(|&b| matches!(b, b'\r' | b'\n' | b'\t' | b' ')) {
        icon.clear();
    }
    Info { label, icon }
}

fn load(apk: &Archive, follow: bool, label_cap: usize) -> Option<Info> {
    let manifest = apk.resource(b"AndroidManifest.xml")?;
    let xml = Xml::open(&manifest)?;
    let resources = apk.resource(b"resources.arsc");
    let table = resources.as_deref().and_then(Table::open);
    let mut info = scan(&xml, table.as_ref(), label_cap);
    drop(manifest);
    if follow && info.icon.len() > 4 && info.icon.ends_with(b".xml") {
        let inner = apk.resource(&info.icon)
            .and_then(|bytes| Xml::open(&bytes)?.foreground())
            .and_then(|id| table.as_ref()?.resolve(id, PATH));
        if let Some(path) = inner {
            info.icon = path;
        }
    }
    Some(info)
}

fn rank(name: &[u8]) -> u8 {
    if contains(name, b"xxhdpi") && !contains(name, b"xxxhdpi") {
        1
    } else if contains(name, b"xhdpi") {
        2 // xhdpi or xxxhdpi
    } else if contains(name, b"hdpi") {
        3
    } else if contains(name, b"mdpi") {
        4
    } else {
        5
    }
}

fn find_bitmap(apk: &Archive, path: &[u8]) -> Option<Vec<u8>> {
    if bitmap(path) && apk.entries(PATH).any(|e| e.name == path) {
        return Some(path.to_vec());
    }
    let base = basename(path);
    let stem = match base.iter().rposition(|&c| c == b'.') {
        Some(i) => &base[..i],
        None => base,
    };
    if stem.is_empty() {
        return None;
    }
    apk.entries(PATH)
        .filter(|e| bitmap(e.name))
        .filter(|e| {
            let file = basename(e.name);
            file.starts_with(stem) && file.get(stem.len()) == Some(&b'.')
        })
        .min_by_key(|e| rank(e.name))
        .map(|e| e.name.to_vec())
}

/// The original API rejects a buffer under 128 bytes without touching it.
/// A valid declared icon also counts as success when the label itself is empty.
pub fn appinfo_label_into(path: &Path, out: &mut [u8]) -> i32 {
    if out.len() < LABEL { return 0; }
    out[0] = 0;
    let Some(info) = Archive::open(path, false).ok()
        .and_then(|apk| load(&apk, false, out.len())) else { return 0; };
    let n = info.label.len().min(out.len() - 1);
    out[..n].copy_from_slice(&info.label[..n]);
    out[n] = 0;
    scrub(out, cstr(&info.label[..n]).len());
    i32::from(out[0] != 0 || !info.icon.is_empty())
}

/// No unchecked zero-length out pointer. A valid small buffer receives a
/// byte prefix and a terminator, matching snprintf in the bitmap selector.
pub fn appinfo_iconpath_into(path: &Path, out: &mut [u8]) -> i32 {
    if out.is_empty() { return 0; }
    out[0] = 0;
    let Some(bitmap) = Archive::open(path, false).ok()
        .and_then(|apk| find_bitmap(&apk, &load(&apk, true, LABEL)?.icon))
        else { return 0; };
    let n = bitmap.len().min(out.len() - 1);
    out[..n].copy_from_slice(&bitmap[..n]);
    out[n] = 0;
    i32::from(n != 0)
}

/// Returns the CLI label bytes before the newline, or empty on failure.
pub fn appinfo_label(path: &Path) -> Vec<u8> {
    let mut out = [0; LABEL];
    appinfo_label_into(path, &mut out);
    cstr(&out).to_vec()
}

/// Returns the declared bitmap if resolvable, not the heuristic icon fallback.
pub fn appinfo_iconpath(path: &Path) -> Vec<u8> {
    let mut out = [0; PATH];
    appinfo_iconpath_into(path, &mut out);
    cstr(&out).to_vec()
}
