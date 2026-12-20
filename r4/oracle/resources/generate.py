#!/usr/bin/env python3
"""Generate bounded synthetic cases and disposable C/Rust runners.

The runners deliberately contain no resource-selection model.  C calls the
five SF_TEST exports from the frozen sources; Rust calls the five public
functions from the real sf-resources crate.
"""
from __future__ import annotations

import hashlib
import json
import re
import struct
import sys
from pathlib import Path

EXPORTS = [
    "sf_test_score_name",
    "sf_test_score_pixels",
    "sf_test_png_dim",
    "sf_test_webp_dim",
    "sf_test_pool_str",
]
ICON_SHA256 = "c6791948afb978a9160221ec9deb5adc253c6f27a7bd277f6154e8e3011208ea"
APPINFO_SHA256 = "992955036978a5a1f866c9cfc00b295ec4548d01761cf8d0841425b4ccc9b531"


def w16(buf: bytearray, at: int, value: int) -> None:
    buf[at:at + 2] = struct.pack("<H", value)


def w32(buf: bytearray, at: int, value: int) -> None:
    buf[at:at + 4] = struct.pack("<I", value)


def chunk(kind: int, header: int, body: bytes) -> bytearray:
    out = bytearray(header) + body
    w16(out, 0, kind)
    w16(out, 2, header)
    w32(out, 4, len(out))
    return out


def put_len(out: bytearray, value: int) -> None:
    if value >= 128:
        out.append(0x80 | (value >> 8))
    out.append(value & 0xff)


def string_pool(values: list[str], utf8: bool) -> bytes:
    if utf8:
        bodies = []
        for text in values:
            raw = text.encode("utf-8")
            unit_count = len(text.encode("utf-16-le")) // 2
            b = bytearray()
            put_len(b, unit_count)
            put_len(b, len(raw))
            b.extend(raw)
            b.append(0)
            bodies.append(bytes(b))
    else:
        bodies = []
        for text in values:
            raw = text.encode("utf-16-le")
            b = bytearray(struct.pack("<H", len(raw) // 2))
            b.extend(raw)
            b.extend(b"\0\0")
            bodies.append(bytes(b))
    offsets = bytearray(4 * len(bodies))
    payload = bytearray()
    for i, body in enumerate(bodies):
        w32(offsets, i * 4, len(payload))
        payload.extend(body)
    while len(payload) % 4:
        payload.append(0)
    body = bytes(offsets + payload)
    out = chunk(1, 28, body)
    w32(out, 8, len(values))
    w32(out, 16, 0x100 if utf8 else 0)
    w32(out, 20, 28 + 4 * len(values))
    return bytes(out)


def utf16_units_pool(units: list[list[int]]) -> bytes:
    offsets = bytearray(4 * len(units))
    payload = bytearray()
    for i, values in enumerate(units):
        w32(offsets, i * 4, len(payload))
        body = bytearray(struct.pack("<H", len(values)))
        for value in values:
            body.extend(struct.pack("<H", value))
        body.extend(b"\0\0")
        payload.extend(body)
    while len(payload) % 4:
        payload.append(0)
    out = chunk(1, 28, bytes(offsets + payload))
    w32(out, 8, len(units))
    w32(out, 16, 0)
    w32(out, 20, 28 + 4 * len(units))
    return bytes(out)


def png(width: int, height: int, tail: bytes = b"") -> bytes:
    return b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR" + struct.pack(">II", width, height) + tail


def webp_vp8x(width: int, height: int) -> bytes:
    return b"RIFF\0\0\0\0WEBPVP8X" + b"\0" * 8 + bytes([
        (width - 1) & 255, ((width - 1) >> 8) & 255, ((width - 1) >> 16) & 255,
        (height - 1) & 255, ((height - 1) >> 8) & 255, ((height - 1) >> 16) & 255,
    ])


def webp_vp8l(width: int, height: int) -> bytes:
    value = (width - 1) | ((height - 1) << 14)
    head = bytearray(b"RIFF\0\0\0\0WEBPVP8L")
    head.extend(b"\0\0\0\0")
    head.append(0x2f)
    # The packed VP8L dimensions are 28 bits.  Keep all four bytes here
    # (not an overflowing three-byte conversion), then pad the synthetic
    # header to the C reader's unconditional 30-byte minimum.
    head.extend(value.to_bytes(4, "little"))
    head.extend(b"\0" * (30 - len(head)))
    return bytes(head)


def webp_vp8(width: int, height: int) -> bytes:
    head = bytearray(b"RIFF\0\0\0\0WEBPVP8 ")
    head.extend(b"\0\0\0\0\0\0\0\x9d\x01\x2a")
    head.extend(struct.pack("<HH", width, height))
    return bytes(head)


def mutate(data: bytes, at: int, value: int) -> bytes:
    out = bytearray(data)
    out[at] = value
    return bytes(out)


def cases() -> list[tuple[str, list[str]]]:
    rows: list[tuple[str, list[str]]] = []
    serial = 0

    def add(api: str, *fields: str) -> None:
        nonlocal serial
        serial += 1
        rows.append((f"case-{serial:04d}", [api, *fields]))

    def add_dim(api: str, data: bytes) -> None:
        add(api, data.hex())

    def add_name(name: bytes) -> None:
        add("sf_test_score_name", name.hex())

    def add_pixels(name: bytes, head: bytes) -> None:
        add("sf_test_score_pixels", name.hex(), head.hex())

    def add_pool(data: bytes, index: int, capacity: int) -> None:
        add("sf_test_pool_str", data.hex(), str(index), str(capacity))

    # PNG dimensions: short signatures, wrong chunks, zero dimensions, and
    # ordinary/high-but-representable dimensions.  Every pointer is non-null
    # in the C runner even for a zero-length sample.
    for data in [
        b"",
        b"\x89PNG\r\n\x1a",
        b"\x89PNG\r\n\x1a\n",
        b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR" + b"\0" * 7,
        b"not-a-png" + b"\0" * 20,
        b"\x89PNG\r\n\x1a\n\0\0\0\rJUNK" + b"\0" * 8,
        png(0, 1), png(1, 0), png(1, 1), png(48, 48),
        png(124, 125), png(512, 48), png(0x7fffffff, 2, b"tail"),
    ]:
        add_dim("sf_test_png_dim", data)

    # WebP's three headers plus marker/length boundaries.  Dimensions stay
    # below INT_MAX so the C conversion is deterministic on every CI target.
    for data in [
        b"", b"RIFF", b"RIFF\0\0\0\0WEBP" + b"\0" * 17,
        b"RIFF\0\0\0\0WEBPVP8X" + b"\0" * 14,
        webp_vp8x(1, 1), webp_vp8x(512, 513),
        webp_vp8l(1, 1), webp_vp8l(124, 124), webp_vp8l(16384, 16384),
        webp_vp8(48, 48), webp_vp8(128, 129),
        mutate(webp_vp8x(64, 64), 12, ord("X")),
        mutate(webp_vp8l(64, 64), 20, 0),
        mutate(webp_vp8(64, 64), 23, 0),
        webp_vp8x(64, 64)[:29],
    ]:
        add_dim("sf_test_webp_dim", data)

    # Name scoring, including all extensions, density suffix boundaries,
    # basename priorities, fallback classes, and exact word boundaries.
    names = [
        b"", b"LICENSES", b"res/mipmap-xxhdpi/", b"res/icon", b"res/icon.bmp",
        b"res/mipmap-mdpi/ic_launcher.png", b"res/mipmap-hdpi/launcher.webp",
        b"res/mipmap-xhdpi/app_icon.jpeg", b"res/mipmap-xxhdpi/ic_launcher.gif",
        b"res/mipmap-xxxhdpi/logo.jpg", b"res/mipmap-xxhdpi-v4/ic_launcher.png",
        b"res/mipmap-anydpi-v26/ic_launcher.png", b"res/mipmap-xxhdpibad/icon.png",
        b"res/mipmap-xxhdpi/ic_launcher.PNG", b"res/mipmap-xxhdpi/ic_launcher_round.png",
        b"res/mipmap-xxhdpi/a_roundabout.png", b"res/mipmap-xxhdpi/playground.jpg",
        b"res/mipmap-xxhdpi/ic_launcher_foreground.png",
        b"res/mipmap-xxhdpi/ic_launcher_background.png",
        b"res/ic_launcher_background.webp", b"res/ic_launcher_background.xml",
        b"res/drawable/ic_button.png", b"res/drawable/icon.webp",
        b"res/drawable/logo.jpeg", b"res/drawable/start.png", b"drawable/icon.png",
        b"res/drawable-land/ic_logo.gif", b"assets/mipmap-xxhdpi/icon.png",
        b"res/mipmap-mdpi/icon.png", b"res/mipmap-xxhdpi/noticelogo.png",
        b"res/mipmap-xxhdpi/a_icon.png", b"res/mipmap-xxhdpi/a_logo.png",
        b"res/mipmap-xxhdpi/a-icon.png", b"res/mipmap-xxhdpi/a.icon.png",
        b"res/mipmap-xxhdpi/a-icon-v4.png", b"res/mipmap-xxhdpi/a_icon-v4.png",
        b"res/mipmap-xxhdpi/round.png", b"res/mipmap-xxhdpi/background.png",
        b"res/mipmap-xxhdpi/roundabout_icon.png", b"res/mipmap-xxhdpi/iconround.png",
        b"res/mipmap-xxhdpi/icon_roundabout.png", b"res/drawable-xxhdpi/ic_launcher.png",
        b"res/drawable/ic_launcher.png", b"res/drawable/logo.gif", b"res/drawable/foo.jpg",
        b"res/drawable-xxhdpi/foo.png", b"foo/res/drawable/icon.png",
        b"res/mipmap-xxxhdpi-v4/ic_launcher.png", b"res/mipmap-hdpi-v4/ic_logo.png",
        b"res/mipmap-mdpi-v4/ic_launcher_round.png", b"res/mipmap-xhdpi-v4/ic_launcher.png",
        b"res/mipmap-xxhdpi/ic_launcher_background.webp\0ignored.png",
    ]
    for name in names:
        add_name(name)

    # Pixel scoring: all accepted image kinds and deterministic rejection
    # paths.  The C parser only reads the prefix, so tails are intentional.
    for width, height in [(47, 47), (48, 48), (49, 49), (123, 123),
                          (124, 124), (125, 125), (511, 511), (512, 512),
                          (513, 513), (64, 192), (192, 64)]:
        add_pixels(b"res/a.png", png(width, height, b"trailing"))
    add_pixels(b"assets/a.png", png(124, 124))
    add_pixels(b"res/a.PNG", png(124, 124))
    add_pixels(b"res/a.jpg", png(124, 124))
    add_pixels(b"res/a.gif", png(124, 124))
    add_pixels(b"res/a", png(124, 124))
    add_pixels(b"res/a.png", b"")
    add_pixels(b"res/a.png", png(124, 124)[:23])
    add_pixels(b"res/a.webp", webp_vp8x(124, 124))
    add_pixels(b"res/a.webp", webp_vp8l(124, 124))
    add_pixels(b"res/a.webp", webp_vp8(124, 124))
    add_pixels(b"res/a.webp", webp_vp8x(124, 125))
    add_pixels(b"res/a.webp", webp_vp8x(47, 47))
    add_pixels(b"res/a.webp", webp_vp8x(512, 512))
    add_pixels(b"res/a.webp", webp_vp8x(513, 513))
    add_pixels(b"res/a.webp", webp_vp8x(124, 124)[:29])
    add_pixels(b"res/a.webp", mutate(webp_vp8x(124, 124), 12, ord("X")))
    add_pixels(b"res/a.webp", mutate(webp_vp8l(124, 124), 20, 0))
    add_pixels(b"res/a.webp", mutate(webp_vp8(124, 124), 23, 0))
    add_pixels(b"res/sub/icon.webp\0tail", webp_vp8x(124, 124))

    # String pools: valid UTF-8/UTF-16, multibyte length prefixes, capacity
    # truncation, and malformed chunk/offset/length combinations.
    p_ascii = string_pool(["hello", "world"], True)
    p_utf8 = string_pool(["中文🙂", "a" * 128], True)
    p_utf16 = string_pool(["A中文🙂", "plain"], False)
    p_surrogate = utf16_units_pool([[0x0041, 0xD800, 0x0042], [0xD83D, 0xDE00]])
    for pool_data, count in [(p_ascii, 2), (p_utf8, 2), (p_utf16, 2), (p_surrogate, 2)]:
        for index in range(count):
            for capacity in [0, 1, 2, 4, 8, 64, 256]:
                add_pool(pool_data, index, capacity)
    add_pool(p_ascii, 2, 16)
    add_pool(p_ascii, 0xffffffff, 16)
    add_pool(p_ascii, 0, 4096)

    malformed = []
    malformed.append(b"")
    malformed.append(b"\x01")
    malformed.append(bytes(27))
    bad_type = bytearray(p_ascii); w16(bad_type, 0, 2); malformed.append(bytes(bad_type))
    bad_total = bytearray(p_ascii); w32(bad_total, 4, len(p_ascii) + 1); malformed.append(bytes(bad_total))
    tiny_total = bytearray(p_ascii); w32(tiny_total, 4, 8); malformed.append(bytes(tiny_total))
    bad_header = bytearray(p_ascii); w16(bad_header, 2, 29); malformed.append(bytes(bad_header))
    bad_start = bytearray(p_ascii); w32(bad_start, 20, 27); malformed.append(bytes(bad_start))
    beyond_start = bytearray(p_ascii); w32(beyond_start, 20, len(p_ascii)); malformed.append(bytes(beyond_start))
    zero_count = bytearray(p_ascii); w32(zero_count, 8, 0); malformed.append(bytes(zero_count))
    bad_offset = bytearray(p_ascii); w32(bad_offset, 28, 0xffffffff); malformed.append(bytes(bad_offset))
    bad_utf8_length = bytearray(string_pool(["x"], True))
    data_at = 28 + 4
    bad_utf8_length[data_at + 1] = 0x7f
    malformed.append(bytes(bad_utf8_length))
    bad_utf8_prefix = bytearray(string_pool(["x"], True))
    bad_utf8_prefix[data_at] = 0x80
    malformed.append(bytes(bad_utf8_prefix))
    bad_utf16_count = bytearray(string_pool(["x"], False))
    bad_utf16_count[data_at:data_at + 2] = struct.pack("<H", 10)
    malformed.append(bytes(bad_utf16_count))
    for pool_data in malformed:
        add_pool(pool_data, 0, 32)
    add_pool(p_ascii, 0, 0)

    return rows


def c_runner_source() -> str:
    return r'''#define _GNU_SOURCE
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#define BAD_W 0x13579bdf
#define BAD_H 0x02468ace

typedef int (*dim_fn)(const uint8_t *, size_t, int *, int *);
typedef int (*name_fn)(const char *);
typedef int (*pixels_fn)(const char *, const uint8_t *, size_t);
typedef int (*pool_fn)(const uint8_t *, size_t, uint32_t, char *, size_t);

extern int sf_test_png_dim(const uint8_t *, size_t, int *, int *);
extern int sf_test_webp_dim(const uint8_t *, size_t, int *, int *);
extern int sf_test_score_pixels(const char *, const uint8_t *, size_t);
extern int sf_test_score_name(const char *);
extern int sf_test_pool_str(const uint8_t *, size_t, uint32_t, char *, size_t);

static int hv(int c) {
  if (c >= '0' && c <= '9') return c - '0';
  if (c >= 'a' && c <= 'f') return c - 'a' + 10;
  if (c >= 'A' && c <= 'F') return c - 'A' + 10;
  return -1;
}
static size_t unhex(const char *s, uint8_t *out) {
  size_t n = strlen(s), i;
  if (n & 1) return (size_t)-1;
  for (i = 0; i < n; i += 2) {
    int a = hv((unsigned char)s[i]), b = hv((unsigned char)s[i + 1]);
    if (a < 0 || b < 0) return (size_t)-1;
    out[i / 2] = (uint8_t)((a << 4) | b);
  }
  return n / 2;
}
static uint8_t *decode(const char *s, size_t *n) {
  size_t cap = strlen(s) / 2 + 1;
  uint8_t *p = (uint8_t *)malloc(cap);
  if (!p) return NULL;
  *n = unhex(s, p);
  if (*n == (size_t)-1) { free(p); return NULL; }
  p[*n] = 0;
  return p;
}
static void hexout(const uint8_t *p, size_t n) {
  static const char h[] = "0123456789abcdef";
  for (size_t i = 0; i < n; i++) {
    putchar(h[p[i] >> 4]); putchar(h[p[i] & 15]);
  }
}
static size_t cstrn(const uint8_t *p, size_t n) {
  size_t i = 0;
  while (i < n && p[i]) i++;
  return i;
}
static int num(const char *s) { return (int)strtol(s, NULL, 10); }
static void emit(const char *id, const char *api, int ret, const char *payload) {
  printf("%s|%s|%d|%s\n", id, api, ret, payload ? payload : "");
}
static void emit_dim(const char *id, const char *api, int ret, int w, int h) {
  printf("%s|%s|%d|%d,%d\n", id, api, ret, w, h);
}
static int fields(char *line, char **f, int max) {
  int n = 0;
  char *p = line;
  if (max <= 0) return 0;
  f[n++] = p;
  while (*p && n < max) {
    if (*p == '\t') { *p = 0; f[n++] = p + 1; }
    p++;
  }
  return n;
}
int main(void) {
  char line[131072];
  while (fgets(line, sizeof line, stdin)) {
    line[strcspn(line, "\r\n")] = 0;
    char *f[5] = {0};
    int nf = fields(line, f, 5);
    if (nf < 2) return 20;
    const char *id = f[0], *api = f[1];
    size_t n = 0;
    uint8_t *buf = NULL;
    if (!strcmp(api, "sf_test_png_dim") || !strcmp(api, "sf_test_webp_dim")) {
      if (nf != 3) return 21;
      buf = decode(f[2], &n); if (!buf) return 22;
      int w = BAD_W, h = BAD_H, ret;
      if (!strcmp(api, "sf_test_png_dim")) ret = sf_test_png_dim(buf, n, &w, &h);
      else ret = sf_test_webp_dim(buf, n, &w, &h);
      emit_dim(id, api, ret, w, h);
    } else if (!strcmp(api, "sf_test_score_name")) {
      if (nf != 3) return 23;
      buf = decode(f[2], &n); if (!buf) return 24;
      emit(id, api, sf_test_score_name((const char *)buf), "");
    } else if (!strcmp(api, "sf_test_score_pixels")) {
      if (nf != 4) return 25;
      size_t nn = 0, hn = 0;
      uint8_t *name = decode(f[2], &nn), *head = decode(f[3], &hn);
      if (!name || !head) { free(name); free(head); return 26; }
      emit(id, api, sf_test_score_pixels((const char *)name, head, hn), "");
      free(name); free(head); continue;
    } else if (!strcmp(api, "sf_test_pool_str")) {
      if (nf != 5) return 27;
      size_t pn = 0; buf = decode(f[2], &pn); if (!buf) return 28;
      int cap = num(f[4]);
      if (cap < 0 || cap > 4096) { free(buf); return 29; }
      uint8_t out[4096]; memset(out, 0, sizeof out);
      int ret = sf_test_pool_str(buf, pn, (uint32_t)strtoul(f[3], NULL, 10),
                                 (char *)out, (size_t)cap);
      printf("%s|%s|%d|", id, api, ret);
      hexout(out, cstrn(out, (size_t)cap));
      putchar('\n');
    } else return 30;
    free(buf);
  }
  return 0;
}
'''


def rust_runner_source() -> str:
    return r'''use sf_resources::{png_raw_dim, pool_str, score_name, score_pixels, webp_dim};
use std::io::{self, BufRead};

const BAD_W: i32 = 0x13579bdf;
const BAD_H: i32 = 0x02468ace;

fn unhex(text: &str) -> Vec<u8> {
    assert!(text.len() % 2 == 0, "odd hex input");
    (0..text.len()).step_by(2).map(|i| u8::from_str_radix(&text[i..i + 2], 16).unwrap()).collect()
}
fn emit(id: &str, api: &str, ret: i32, payload: &str) {
    println!("{id}|{api}|{ret}|{payload}");
}
fn dim(id: &str, api: &str, bytes: &[u8]) {
    let value = if api == "sf_test_png_dim" { png_raw_dim(bytes) } else { webp_dim(bytes) };
    let (ret, (w, h)) = match value {
        Some((w, h)) if api == "sf_test_png_dim" => (i32::from(w > 0 && h > 0), (w, h)),
        Some((w, h)) => (1, (w, h)),
        None => (0, (BAD_W, BAD_H)),
    };
    emit(id, api, ret, &format!("{w},{h}"));
}
fn main() {
    for line in io::stdin().lock().lines() {
        let line = line.unwrap();
        if line.is_empty() { continue; }
        let f: Vec<&str> = line.split('\t').collect();
        assert!(f.len() >= 2, "malformed case");
        let id = f[0];
        let api = f[1];
        match api {
            "sf_test_png_dim" | "sf_test_webp_dim" => dim(id, api, &unhex(f[2])),
            "sf_test_score_name" => emit(id, api, score_name(&unhex(f[2])), ""),
            "sf_test_score_pixels" => emit(id, api, score_pixels(&unhex(f[2]), &unhex(f[3])), ""),
            "sf_test_pool_str" => {
                let value = pool_str(&unhex(f[2]), f[3].parse().unwrap(), f[4].parse().unwrap());
                let (ret, payload) = match value { Some(bytes) => (1, bytes.iter().map(|b| format!("{b:02x}")).collect::<String>()), None => (0, String::new()) };
                emit(id, api, ret, &payload);
            }
            _ => panic!("unknown API {api}"),
        }
    }
}
'''


def main() -> int:
    if len(sys.argv) != 5 or sys.argv[1] != "--root" or sys.argv[3] != "--build":
        raise SystemExit("usage: generate.py --root ROOT --build BUILD")
    root = Path(sys.argv[2]).resolve()
    build = Path(sys.argv[4]).resolve()
    icon = root / "src/icon.c"
    appinfo = root / "src/appinfo.c"
    if hashlib.sha256(icon.read_bytes()).hexdigest() != ICON_SHA256:
        raise SystemExit("src/icon.c differs from the frozen resources oracle")
    if hashlib.sha256(appinfo.read_bytes()).hexdigest() != APPINFO_SHA256:
        raise SystemExit("src/appinfo.c differs from the frozen resources oracle")
    source = icon.read_text(encoding="utf-8") + "\n" + appinfo.read_text(encoding="utf-8")
    found = set(re.findall(r"^int\s+(sf_test_[A-Za-z0-9_]+)\s*\(", source, re.M))
    if found != set(EXPORTS):
        raise SystemExit(f"unexpected SF_TEST exports: {sorted(found)!r}")
    rows = cases()
    build.mkdir(parents=True, exist_ok=True)
    (build / "c_runner.c").write_text(c_runner_source(), encoding="utf-8")
    (build / "rust_runner.rs").write_text(rust_runner_source(), encoding="utf-8")
    (build / "cases.tsv").write_text("".join(f"{case_id}\t" + "\t".join(fields) + "\n" for case_id, fields in rows), encoding="utf-8")
    manifest = {
        "source": [str(icon), str(appinfo)],
        "sha256": {"icon.c": ICON_SHA256, "appinfo.c": APPINFO_SHA256},
        "exports": EXPORTS,
        "cases": len(rows),
        "case_apis": {name: sum(1 for _, fields in rows if fields[0] == name) for name in EXPORTS},
    }
    (build / "manifest.json").write_text(json.dumps(manifest, indent=2) + "\n", encoding="utf-8")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
