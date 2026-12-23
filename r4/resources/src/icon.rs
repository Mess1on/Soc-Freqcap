use crate::archive::{Archive, Entry};
use crate::{cstr, le16};
use std::cmp::Reverse;
use std::io::{self, Write};
use std::path::Path;

const SLOT: i32 = 124;
const DENSITY: [(&[u8], i32); 5] = [
    (b"mipmap-mdpi", 48),
    (b"mipmap-hdpi", 72),
    (b"mipmap-xhdpi", 96),
    (b"mipmap-xxhdpi", 144),
    (b"mipmap-xxxhdpi", 192),
];

pub(crate) fn contains(bytes: &[u8], part: &[u8]) -> bool {
    bytes.windows(part.len()).any(|s| s == part)
}

pub(crate) fn basename(name: &[u8]) -> &[u8] {
    name.rsplit(|&b| b == b'/').next().unwrap_or_default()
}

// Exactly the C-locale word boundary: an underscore is a separator.
fn word(name: &[u8], key: &[u8]) -> bool {
    name.split(|b| !b.is_ascii_alphanumeric()).any(|s| s == key)
}

fn mime(name: &[u8]) -> Option<&'static str> {
    if name.ends_with(b".png") {
        Some("image/png")
    } else if name.ends_with(b".webp") {
        Some("image/webp")
    } else if name.ends_with(b".jpg") || name.ends_with(b".jpeg") {
        Some("image/jpeg")
    } else if name.ends_with(b".gif") {
        Some("image/gif")
    } else {
        None
    }
}

pub(crate) fn bitmap(name: &[u8]) -> bool {
    matches!(mime(name), Some("image/png" | "image/webp" | "image/jpeg"))
}

pub fn score_name(name: &[u8]) -> i32 {
    let name = cstr(name);
    if mime(name).is_none() || word(name, b"round") {
        return -1;
    }
    for (pattern, px) in DENSITY {
        let len = pattern.len();
        let Some(i) = name.windows(len).position(|s| s == pattern) else {
            continue;
        };
        if !matches!(name.get(i + len), None | Some(b'-' | b'/')) {
            continue;
        }
        let base = basename(name);
        let bonus = if word(base, b"foreground") || word(base, b"background") {
            -20
        } else if word(base, b"launcher") {
            12
        } else if word(base, b"icon") || word(base, b"logo") {
            6
        } else {
            -10
        };
        return 39 - (px - SLOT).abs() * 9 / 144 + i32::from(px >= 144) + bonus;
    }
    if contains(name, b"ic_launcher_background.") {
        12
    } else if (contains(name, b"drawable-") || contains(name, b"drawable/"))
        && (contains(name, b"ic_") || contains(name, b"icon") || contains(name, b"logo"))
    {
        10
    } else {
        -1
    }
}

/// Read the two fields written by R3 after an intact PNG signature and IHDR.
/// Zero or negative dimensions are metadata, not a valid image. Use `png_dim`
/// for selection; the raw fields are observable even when the C API returns 0.
pub fn png_raw_dim(head: &[u8]) -> Option<(i32, i32)> {
    if !head.starts_with(b"\x89PNG\r\n\x1a\n") || head.get(12..16)? != b"IHDR" {
        return None;
    }
    let w = i32::from_be_bytes(head.get(16..20)?.try_into().ok()?);
    let h = i32::from_be_bytes(head.get(20..24)?.try_into().ok()?);
    Some((w, h))
}

pub fn png_dim(head: &[u8]) -> Option<(i32, i32)> {
    png_raw_dim(head).filter(|&(w,h)| w > 0 && h > 0)
}

pub fn webp_dim(head: &[u8]) -> Option<(i32, i32)> {
    webp_raw_dim(head).filter(|&(w,h)| w > 0 && h > 0)
}

/// VP8 writes both fields before rejecting an image with a zero dimension.
pub fn webp_raw_dim(head: &[u8]) -> Option<(i32, i32)> {
    if head.len() < 30 || &head[..4] != b"RIFF" || &head[8..12] != b"WEBP" {
        return None;
    }
    let u24 = |i: usize| i32::from_le_bytes([head[i], head[i + 1], head[i + 2], 0]);
    let (w, h) = match &head[12..16] {
        b"VP8X" => (1 + u24(24), 1 + u24(27)),
        b"VP8L" if head[20] == 0x2f => {
            // The C reader uses only three bytes for the packed dimensions.
            let v = u24(21);
            (1 + (v & 0x3fff), 1 + ((v >> 14) & 0x3fff))
        }
        b"VP8 " if head[23] == 0x9d => (
            i32::from(le16(head, 26)? & 0x3fff),
            i32::from(le16(head, 28)? & 0x3fff),
        ),
        _ => return None,
    };
    Some((w, h))
}

pub fn score_pixels(name: &[u8], head: &[u8]) -> i32 {
    let name = cstr(name);
    if !name.starts_with(b"res/") {
        return -1;
    }
    let dim = match mime(name) {
        Some("image/png") => png_dim(head),
        Some("image/webp") => webp_dim(head),
        _ => None,
    };
    match dim {
        Some((w, h)) if w == h && (48..=512).contains(&w) => (9 - (w - SLOT).abs() * 9 / SLOT).max(1),
        _ => -1,
    }
}

fn candidates<'a>(apk: &'a Archive, declared: Option<&[u8]>) -> Vec<(i32, Entry<'a>)> {
    const MAX: usize = 64;
    let mut picks = Vec::with_capacity(MAX);
    for pixels in [false, true] {
        for e in apk.entries(192) {
            let score = if declared == Some(e.name) {
                100
            } else if !pixels {
                score_name(e.name)
            } else if e.name.starts_with(b"res/") && (e.name.ends_with(b".png") || e.name.ends_with(b".webp")) {
                apk.peek_score(e, |head| score_pixels(e.name, head)).unwrap_or(-1)
            } else {
                -1
            };
            if score < 0 {
                continue;
            }
            if picks.len() < MAX {
                picks.push((score, e));
            } else if let Some(worst) = picks.iter_mut().min_by_key(|p| p.0) {
                // Replace only the first strictly lower minimum, never on a tie.
                if worst.0 < score {
                    *worst = (score, e);
                }
            }
        }
        if !picks.is_empty() {
            break;
        }
    }
    // Stable sort preserves the slot order even after candidate replacement.
    picks.sort_by_key(|&(rank, e)| (rank < 100 && e.compressed > 24 * 1024, Reverse(rank), e.compressed));
    picks
}

fn data_uri(out: &mut dyn Write, name: &[u8], body: &[u8]) -> io::Result<()> {
    const B64: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    write!(out, "data:{};base64,", mime(name).unwrap_or("image/png"))?;
    let mut encoded = [0; 4096];
    for page in body.chunks(3072) {
        let mut used = 0;
        for group in page.chunks(3) {
            let a = group[0] as usize;
            let b = group.get(1).copied().unwrap_or(0) as usize;
            let c = group.get(2).copied().unwrap_or(0) as usize;
            encoded[used] = B64[a >> 2];
            encoded[used + 1] = B64[(a & 3) << 4 | b >> 4];
            encoded[used + 2] = if group.len() < 2 { b'=' } else { B64[(b & 15) << 2 | c >> 6] };
            encoded[used + 3] = if group.len() < 3 { b'=' } else { B64[c & 63] };
            used += 4;
        }
        out.write_all(&encoded[..used])?;
    }
    out.write_all(b"\n")
}

/// Writes the data URI including newline. Failure codes exclude the CLI's `E/` prefix.
pub fn icon_from_apk(path: &Path, declared: Option<&[u8]>, out: &mut dyn Write) -> Result<(), &'static str> {
    let apk = Archive::open(path, true)?;
    let picks = candidates(&apk, declared);
    if picks.is_empty() {
        return Err("NOENTRY");
    }
    for (_, e) in picks {
        if let Some(body) = apk.image(e) {
            let _ = data_uri(out, e.name, &body);
            return Ok(());
        }
    }
    Err("EMIT")
}
