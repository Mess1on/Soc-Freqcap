//! No device inputs. Optionally replay each CLI case with the same temporary
//! files through SF_RESOURCES_ORACLE and/or SF_RESOURCES_CANDIDATE binaries.
use miniz_oxide::deflate::compress_to_vec;
use sf_resources::{dispatch_io, png_dim, pool_str, score_name, score_pixels, webp_dim};
use std::ffi::OsString;
use std::fs::{self, File};
use std::io::Write;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};

fn check(args: &[&str], mut input: &[u8], stdout: &[u8], stderr: &[u8]) {
    for key in ["SF_RESOURCES_ORACLE", "SF_RESOURCES_CANDIDATE"] {
        if let Some(binary) = std::env::var_os(key) {
            let mut child = Command::new(binary).args(args)
                .stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped())
                .spawn().unwrap();
            child.stdin.take().unwrap().write_all(input).unwrap();
            let result = child.wait_with_output().unwrap();
            assert_eq!(result.status.code(), Some(0), "{key} {args:?}");
            assert_eq!(result.stdout, stdout, "{key} {args:?}");
            assert_eq!(result.stderr, stderr, "{key} {args:?}");
        }
    }
    let argv: Vec<_> = args.iter().map(OsString::from).collect();
    let (mut out, mut err) = (Vec::new(), Vec::new());
    assert_eq!(dispatch_io(&argv, &mut input, &mut out, &mut err), Some(0));
    assert_eq!(out, stdout, "{args:?}");
    assert_eq!(err, stderr, "{args:?}");
}

struct Apk(PathBuf);

impl Apk {
    fn write(bytes: &[u8]) -> Self {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let counter = NEXT.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!("sf apk {}-{counter}.apk", std::process::id()));
        let mut file = File::options().create_new(true).write(true).open(&path).unwrap();
        file.write_all(bytes).unwrap();
        Self(path)
    }

    fn path(&self) -> &str {
        self.0.to_str().unwrap()
    }

    fn icon(&self, stdout: &[u8], stderr: &[u8]) {
        check(&["icon", self.path()], b"", stdout, stderr);
    }

    fn info(&self, label: &str, icon: &str) {
        check(&["label", self.path()], b"", format!("{label}\n").as_bytes(), b"");
        check(&["iconpath", self.path()], b"", format!("{icon}\n").as_bytes(), b"");
    }
}

impl Drop for Apk {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
    }
}

fn w16(buf: &mut [u8], at: usize, value: u16) {
    buf[at..at + 2].copy_from_slice(&value.to_le_bytes());
}

fn w32(buf: &mut [u8], at: usize, value: u32) {
    buf[at..at + 4].copy_from_slice(&value.to_le_bytes());
}

fn crc32(buf: &[u8]) -> u32 {
    let mut crc = u32::MAX;
    for &byte in buf {
        crc ^= u32::from(byte);
        for _ in 0..8 {
            crc = (crc >> 1) ^ if crc & 1 != 0 { 0xedb88320 } else { 0 };
        }
    }
    !crc
}

#[derive(Clone, Default)]
struct Zip {
    file: Vec<u8>,
    cd: Vec<u8>,
    count: u16,
}

impl Zip {
    fn add(&mut self, name: &str, body: &[u8], deflate: bool) {
        let raw = if deflate { compress_to_vec(body, 6) } else { body.to_vec() };
        let mut local = [0; 30];
        w32(&mut local, 0, 0x04034b50);
        w16(&mut local, 4, 20);
        w16(&mut local, 8, if deflate { 8 } else { 0 });
        w32(&mut local, 14, crc32(body));
        w32(&mut local, 18, raw.len() as u32);
        w32(&mut local, 22, body.len() as u32);
        w16(&mut local, 26, name.len() as u16);
        w16(&mut local, 28, 6); // local-only alignment field
        let mut cd = [0; 46];
        w32(&mut cd, 0, 0x02014b50);
        w16(&mut cd, 4, 20);
        cd[6..30].copy_from_slice(&local[4..28]);
        w32(&mut cd, 42, self.file.len() as u32);
        self.cd.extend(cd);
        self.cd.extend(name.as_bytes());
        self.file.extend(local);
        self.file.extend(name.as_bytes());
        self.file.extend([0xfe, 0xca, 2, 0, 1, 2]);
        self.file.extend(raw);
        self.count += 1;
    }

    fn finish(mut self, zip64: bool) -> Vec<u8> {
        let start = self.file.len() as u32;
        let size = self.cd.len() as u32;
        self.file.extend(self.cd);
        let mut end = [0; 22];
        w32(&mut end, 0, 0x06054b50);
        w16(&mut end, 8, self.count);
        w16(&mut end, 10, self.count);
        if zip64 {
            let mut rec = [0; 76];
            w32(&mut rec, 0, 0x06064b50);
            w32(&mut rec, 4, 44);
            w16(&mut rec, 12, 45);
            w16(&mut rec, 14, 45);
            w16(&mut rec, 24, self.count);
            w16(&mut rec, 32, self.count);
            w32(&mut rec, 40, size);
            w32(&mut rec, 48, start);
            w32(&mut rec, 56, 0x07064b50);
            w32(&mut rec, 64, self.file.len() as u32);
            w32(&mut rec, 72, 1);
            self.file.extend(rec);
            end[8..20].fill(0xff);
        } else {
            w32(&mut end, 12, size);
            w32(&mut end, 16, start);
        }
        self.file.extend(end);
        self.file
    }
}

#[test]
fn command_contract() {
    assert_eq!(sf_resources::dispatch(&[]), None);
    assert_eq!(sf_resources::dispatch(&["unknown".into()]), None);
    check(&["label"], b"", b"\n", b"");
    check(&["iconpath"], b"", b"\n", b"");
    check(&["icon"], b"", b"", b"");
    check(&["icon", ""], b"", b"", b"E/OPEN\n");
    check(&["labels"], b"\tbad\nno-tab\npkg\t\na\t/\r\n", b"a\t/\t\n", b"");
    let mut long = vec![b'a'; 1023];
    long.extend(b"b\t/\n");
    check(&["labels"], &long, b"b\t/\t\n", b"");
}

#[test]
fn score_contract() {
    let mut input = vec![b'x'; 510];
    input.extend(b"res/drawable/icon.png\nLICENSES\nres/mipmap-mdpi/\n");
    input.extend(b"002\tres/mipmap-xxhdpi-v4/ic_launcher.png\r\n");
    input.extend(b"res/mipmap-xxhdpi/ic_launcher_round.png\n");
    input.extend(b"x\tres/drawable/icon.jpeg\n\xffres/drawable/logo.gif\n");
    input.extend(b"res/ic_launcher_background.webp\0tail\nres/mipmap-xhdpi/playground.jpg");
    check(&["score"], &input,
        b"51\t002\tres/mipmap-xxhdpi-v4/ic_launcher.png\n10\t0\tx\tres/drawable/icon.jpeg\n10\t0\t\xffres/drawable/logo.gif\n12\t0\tres/ic_launcher_background.webp\n28\t0\tres/mipmap-xhdpi/playground.jpg\n", b"");
    for (name, expected) in [
        ("mipmap-mdpi/launcher.png", 47),
        ("mipmap-hdpi/launcher.png", 48),
        ("mipmap-xhdpi/launcher.png", 50),
        ("mipmap-xxxhdpi/launcher.png", 48),
        ("mipmap-xxhdpi/noticelogo.png", 29),
        ("mipmap-xxhdpi/app_icon.png", 45),
        ("mipmap-xxhdpi/ic_launcher_foreground.png", 19),
        ("mipmap-xxhdpi/ic_launcher_background.png", 19),
        ("mipmap-xxhdpi/a_roundabout.png", 29),
        ("mipmap-xxhdpi/launcher.PNG", -1),
        ("mipmap-xxhdpibad/icon.png", -1),
        ("META-INF/services/vq1", -1),
    ] {
        assert_eq!(score_name(name.as_bytes()), expected, "{name}");
    }
}

fn png(w: u32, h: u32) -> Vec<u8> {
    let mut bytes = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR".to_vec();
    bytes.extend(w.to_be_bytes());
    bytes.extend(h.to_be_bytes());
    bytes
}

#[test]
fn pixel_scores_and_webp_formats() {
    let score = |n| score_pixels(b"res/a.png", &png(n, n));
    assert_eq!(png_dim(&png(64, 192)), Some((64, 192)));
    assert_eq!(png_dim(&png(64, 64)[..23]), None);
    assert_eq!(sf_resources::png_raw_dim(&png(64, 64)[..23]), None);
    for (w,h) in [(0,1),(1,0),(0,0)] {
        let bytes = png(w,h);
        assert_eq!(sf_resources::png_raw_dim(&bytes), Some((w as i32, h as i32)));
        assert!(png_dim(&bytes).is_none());
        assert_eq!(score_pixels(b"res/icon.png", &bytes), -1);
    }
    assert_eq!(score(192), score(64));
    assert!(score(192) < score(144));
    assert_eq!((score(47), score(48), score(512), score(513)), (-1, 4, 1, -1));
    assert_eq!(score_pixels(b"assets/a.png", &png(124, 124)), -1);
    assert_eq!(score_pixels(b"res/a.png", &png(124, 125)), -1);
    let mut head = [0; 30];
    head[..4].copy_from_slice(b"RIFF");
    head[8..16].copy_from_slice(b"WEBPVP8X");
    head[24..].copy_from_slice(&[255, 1, 0, 255, 1, 0]);
    assert_eq!(webp_dim(&head), Some((512, 512)));
    head[15] = b'L';
    head[20..25].copy_from_slice(&[0x2f, 0x63, 0xc0, 0x18, 0]);
    assert_eq!(webp_dim(&head), Some((100, 100)));
    head[15] = b' ';
    head[23..].copy_from_slice(&[0x9d, 1, 0x2a, 128, 0, 128, 0]);
    assert_eq!(webp_dim(&head), Some((128, 128)));
    assert_eq!(webp_dim(&head[..29]), None);
    let mut zero = head;
    zero[26] = 0;
    assert_eq!(sf_resources::webp_raw_dim(&zero), Some((0, 128)));
    assert_eq!(webp_dim(&zero), None);
    assert_eq!(score_pixels(b"res/x.webp", &head), 9);
}

#[test]
fn zip64_and_deflated_aligned_pixels() {
    for compressed in [false, true] {
        let mut zip = Zip::default();
        zip.add("assets/x.png", &png(124, 124), false);
        zip.add("res/b.png", &png(48, 48), false);
        zip.add("res/a.png", &png(124, 124), compressed);
        let apk = Apk::write(&zip.finish(true));
        apk.icon(b"data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAHwAAAB8\n", b"");
    }
}

#[test]
fn ranking_size_tie_budget_and_override() {
    let mut zip = Zip::default();
    let hero = "res/mipmap-xxhdpi/launcher.png";
    zip.add(hero, &vec![0; 24 * 1024 + 1], false);
    zip.add("res/drawable/icon.png", b"larger", false);
    zip.add("res/drawable/icon.gif", b"xy", false);
    zip.add("res/drawable/icon.jpeg", b"zz", false);
    zip.add("res/A.xml", b"f", false);
    let apk = Apk::write(&zip.finish(false));
    apk.icon(b"data:image/gif;base64,eHk=\n", b"");
    let uri = format!("data:image/png;base64,{}AA==\n", "A".repeat(32768));
    check(&["icon", apk.path(), hero], b"", uri.as_bytes(), b"");
    check(&["icon", apk.path(), "res/A.xml"], b"", b"data:image/png;base64,Zg==\n", b"");
}

#[test]
fn late_launcher_displaces_lowest_only() {
    let mut zip = Zip::default();
    for i in 0..64 {
        zip.add(&format!("res/drawable/icon{i}.jpg"), b"ok", false);
    }
    zip.add("res/drawable/icon.jpg", b"x", false);
    let mut full = zip.clone();
    Apk::write(&zip.finish(false)).icon(b"data:image/jpeg;base64,b2s=\n", b"");
    full.add("res/mipmap-mdpi/launcher.webp", b"abc", true);
    Apk::write(&full.finish(false)).icon(b"data:image/webp;base64,YWJj\n", b"");
}

#[test]
fn failed_candidates_retry_without_pixel_pass() {
    let mut zip = Zip::default();
    zip.add("res/mipmap-xxhdpi/launcher.png", b"damaged", true);
    w32(&mut zip.cd, 20, 1); // truncated deflate
    zip.add("res/drawable/icon.jpeg", b"ABC", false);
    Apk::write(&zip.finish(false)).icon(b"data:image/jpeg;base64,QUJD\n", b"");
    let mut zip = Zip::default();
    zip.add("res/drawable/icon.png", b"", false);
    zip.add("res/a.png", &png(124, 124), false);
    Apk::write(&zip.finish(false)).icon(b"", b"E/EMIT\n");
}

#[test]
fn bad_zip_and_limits() {
    for data in [b"".as_slice(), b"junk"] {
        Apk::write(data).icon(b"", b"E/OPEN\n");
    }
    let big = Apk::write(b"");
    File::options().write(true).open(&big.0).unwrap().set_len((1_u64 << 32) + 1).unwrap();
    big.icon(b"", b"E/TOOBIG\n");
    Apk::write(&Zip::default().finish(false)).icon(b"", b"E/NOENTRY\n");
    let mut invalid = Zip::default().finish(true);
    invalid[64..72].fill(0xff);
    let bad = Apk::write(&invalid);
    bad.icon(b"", b"E/OPEN\n");
    bad.info("", "");
    let mut zip = Zip::default();
    zip.add("res/drawable/icon.png", b"f", false);
    w32(&mut zip.cd, 20, (4 << 20) + 1);
    Apk::write(&zip.finish(false)).icon(b"", b"E/EMIT\n");
    let mut zip = Zip::default();
    zip.add("res/drawable/icon.png", &vec![0; (8 << 20) + 1], true);
    Apk::write(&zip.finish(false)).icon(b"", b"E/EMIT\n");
}

#[test]
fn central_directory_exceeds_tail_window() {
    let mut zip = Zip::default();
    zip.add("res/drawable/icon.png", b"A", false);
    for _ in 0..65 {
        let offset = zip.cd.len();
        zip.add("empty", b"", false);
        w16(&mut zip.cd, offset + 32, u16::MAX);
        zip.cd.resize(zip.cd.len() + usize::from(u16::MAX), b'a');
    }
    assert!(zip.cd.len() > 4 << 20);
    let apk = Apk::write(&zip.finish(true));
    apk.icon(b"data:image/png;base64,QQ==\n", b"");
    apk.info("", "");
}

fn chunk(ty: u16, header: u16, data: &[u8]) -> Vec<u8> {
    let mut b = vec![0; usize::from(header)];
    b.extend(data);
    let size = b.len() as u32;
    w16(&mut b, 0, ty);
    w16(&mut b, 2, header);
    w32(&mut b, 4, size);
    b
}

fn put_length(b: &mut Vec<u8>, n: usize) {
    if n >= 128 {
        b.push(0x80 | (n >> 8) as u8);
    }
    b.push(n as u8);
}

fn pool(strings: &[&str], utf8: bool) -> Vec<u8> {
    let mut data = vec![0; 4 * strings.len()];
    for (i, text) in strings.iter().enumerate() {
        let offset = (data.len() - 4 * strings.len()) as u32;
        w32(&mut data, i * 4, offset);
        let units = text.encode_utf16().count();
        if utf8 {
            put_length(&mut data, units);
            put_length(&mut data, text.len());
            data.extend(text.as_bytes());
            data.push(0);
        } else {
            data.extend((units as u16).to_le_bytes());
            data.extend(text.encode_utf16().flat_map(u16::to_le_bytes));
            data.extend([0, 0]);
        }
    }
    data.resize(data.len().next_multiple_of(4), 0);
    let mut bytes = chunk(1, 28, &data);
    w32(&mut bytes, 8, strings.len() as u32);
    w32(&mut bytes, 16, if utf8 { 0x100 } else { 0 });
    w32(&mut bytes, 20, 28 + 4 * strings.len() as u32);
    bytes
}

// Pool indexes 0,1,2 are the only mapped framework attributes.
const NAMES: [&str; 17] = [
    "label", "icon", "name", "application", "activity-alias", "intent-filter",
    "action", "category", "android.intent.action.MAIN", "android.intent.category.LAUNCHER",
    " \t应用\n⚙\u{1}\r ", "res/app.xml", "foreground", "background", "label", "activity", "wrong",
];
const RID: u32 = 0x7f010000;

fn element(tag: u32, attrs: &[(u32, u8, u32)], nodes: &[u8]) -> Vec<u8> {
    let mut ext = vec![0; 20];
    w32(&mut ext, 4, tag);
    w16(&mut ext, 8, 20);
    w16(&mut ext, 10, 20);
    w16(&mut ext, 12, attrs.len() as u16);
    for &(name, ty, id) in attrs {
        let mut rec = [0; 20];
        w32(&mut rec, 4, name);
        w32(&mut rec, 8, 8);
        w16(&mut rec, 12, 8);
        rec[15] = ty;
        w32(&mut rec, 16, id);
        ext.extend(rec);
    }
    let mut result = chunk(0x102, 16, &ext);
    result.extend(nodes);
    let mut end = chunk(0x103, 16, &[0; 8]);
    w32(&mut end, 20, tag);
    result.extend(end);
    result
}

fn xml(nodes: &[u8], utf8: bool) -> Vec<u8> {
    let mut data = pool(&NAMES, utf8);
    data.extend(chunk(0x180, 8, &[1,0,1,1, 2,0,1,1, 3,0,1,1]));
    data.extend(nodes);
    chunk(3, 8, &data)
}

fn block(flags: u16, text: &[u32]) -> Vec<u8> {
    let mut values = vec![0; text.len() * 4];
    for (i, &index) in text.iter().enumerate() {
        w32(&mut values, i * 4, (16 * i) as u32);
        let mut entry = [0; 16];
        w16(&mut entry, 0, 8);
        w16(&mut entry, 2, flags);
        w16(&mut entry, 8, 8);
        entry[11] = 3;
        w32(&mut entry, 12, index);
        values.extend(entry);
    }
    let mut result = chunk(0x201, 84, &values);
    w32(&mut result, 8, 1);
    w32(&mut result, 12, text.len() as u32);
    w32(&mut result, 16, 84 + text.len() as u32 * 4);
    w32(&mut result, 20, 64);
    result
}

fn arsc(blocks: &[u8]) -> Vec<u8> {
    let mut global = pool(&["启动器🌍", "res/app.xml", "res/fg.webp", "wrong"], false);
    let mut pkg = chunk(0x200, 288, blocks);
    w32(&mut pkg, 8, 0x7f);
    global.extend(pkg);
    let mut result = chunk(2, 12, &global);
    w32(&mut result, 8, 1);
    result
}

fn filter(split: bool) -> Vec<u8> {
    let mut action = element(6, &[(2, 3, 8)], &[]);
    let category = element(7, &[(2, 3, 9)], &[]);
    if split {
        let mut filters = element(5, &[], &action);
        filters.extend(element(5, &[], &category));
        filters
    } else {
        action.extend(category);
        element(5, &[], &action)
    }
}

#[test]
fn pool_boundaries_surrogates_and_truncated_prefix() {
    let p = pool(&["a\0b", "\0b"], false);
    let mut out = [127; 6];
    assert_eq!(sf_resources::pool_str_into(&p, 0, &mut out), 1);
    assert_eq!(out, [97, 0, 98, 0, 127, 127]);
    assert_eq!(pool_str(&p, 0, 6), Some(vec![97]));
    assert_eq!(sf_resources::pool_str_into(&p, 1, &mut out), 0);
    assert_eq!(out, [0, 98, 0, 0, 127, 127]);
    for utf8 in [false, true] {
        let p = pool(&["中文🌍", &"a".repeat(130)], utf8);
        assert_eq!(pool_str(&p, 0, 128).unwrap(), "中文🌍".as_bytes());
        assert_eq!(pool_str(&p, 1, 128).unwrap(), vec![b'a'; 127]);
        assert_eq!(pool_str(&p, 2, 128), None);
        assert_eq!(pool_str(&p, u32::MAX, 128), None);
        for n in 0..p.len() {
            assert_eq!(pool_str(&p[..n], 0, 128), None);
        }
    }
    let mut p = pool(&["🌍"], false);
    assert_eq!(pool_str(&p, 0, 4), None);
    w16(&mut p, 32, 1);
    assert_eq!(pool_str(&p, 0, 4).unwrap(), [0xed, 0xa0, 0xbc]);
    let mut bad = chunk(1, 28, &[0, 0, 0, 0, 0x80, 0, 0x80]);
    w32(&mut bad, 8, 1);
    w32(&mut bad, 16, 0x100);
    w32(&mut bad, 20, 32);
    assert_eq!(pool_str(&bad, 0, 128), None);
}

#[test]
fn application_literal_tsv_and_density() {
    for utf8 in [false, true] {
        let app = element(3, &[(0, 3, 10), (1, 3, 11), (14, 3, 16)], &[]);
        let mut zip = Zip::default();
        zip.add("AndroidManifest.xml", &xml(&app, utf8), utf8);
        zip.add("res/xxxhdpi/app.jpeg", b"a", false);
        zip.add("res/xxhdpi/app_round.png", b"b", false);
        zip.add("res/xxhdpi/app.gif", b"c", false);
        zip.add("res/xxhdpi/app.jpg", b"d", false);
        zip.add("res/xxhdpi/app.png", b"e", false);
        let apk = Apk::write(&zip.finish(utf8));
        apk.info("应用 ⚙", "res/xxhdpi/app.jpg");
        let input = format!("pkg\t{}\r\nmalformed\nb\t/\n", apk.path());
        let expected = format!("pkg\t{}\t应用 ⚙\nb\t/\t\n", apk.path());
        check(&["labels"], input.as_bytes(), expected.as_bytes(), b"");
    }
}

#[test]
fn same_filter_alias_overrides_and_resolves_foreground() {
    let mut launchers = element(15, &[(0, 3, 16)], &filter(true));
    launchers.extend(element(4, &[(0, 1, RID), (1, 1, RID + 1)], &filter(false)));
    launchers.extend(element(15, &[(0, 3, 16)], &filter(false)));
    let app = element(3, &[(0, 3, 10)], &launchers);
    let mut layers = element(13, &[(1, 1, RID + 3)], &[]);
    layers.extend(element(12, &[(1, 1, RID + 2)], &[]));
    let mut blocks = block(4, &[3, 3, 3]); // weak
    let mut sparse = block(0, &[3, 3, 3]);
    sparse[9] = 1;
    blocks.extend(sparse);
    blocks.extend(block(2, &[0, 1, 2, 3])); // ORIG
    let mut zip = Zip::default();
    zip.add("AndroidManifest.xml", &xml(&app, true), true);
    zip.add("resources.arsc", &arsc(&blocks), true);
    zip.add("res/app.xml", &xml(&layers, false), true);
    zip.add("res/app.png", b"other", false);
    zip.add("res/fg.webp", b"hi", false);
    let apk = Apk::write(&zip.finish(true));
    apk.info("启动器🌍", "res/fg.webp");
    check(&["icon", apk.path(), "res/fg.webp"], b"", b"data:image/webp;base64,aGk=\n", b"");
}

#[test]
fn corrupt_or_missing_references_revert_to_app() {
    let launcher = element(4, &[(0, 1, RID)], &filter(false));
    let app = element(3, &[(0, 3, 10)], &launcher);
    let manifest = xml(&app, true);
    let mut blocks = block(0, &[3]);
    w32(&mut blocks, 84, u32::MAX);
    let mut zip = Zip::default();
    zip.add("AndroidManifest.xml", &manifest, false);
    zip.add("resources.arsc", &arsc(&blocks), false);
    Apk::write(&zip.finish(false)).info("应用 ⚙", "");
    for size in [1, (16 << 20) + 1, u32::MAX] {
        let mut zip = Zip::default();
        zip.add("AndroidManifest.xml", &manifest, true);
        w32(&mut zip.cd, 24, size);
        Apk::write(&zip.finish(false)).info("", "");
    }
    let mut zip = Zip::default();
    zip.add("AndroidManifest.xml", &manifest, false);
    w16(&mut zip.cd, 10, 99);
    Apk::write(&zip.finish(false)).info("", "");
}

#[test]
fn metadata_output_capacity_and_success_contract() {
    use sf_resources::{appinfo_iconpath_into, appinfo_label_into};
    let mut z = Zip::default();
    let app = element(3, &[(1, 3, 11)], &[]);
    z.add("AndroidManifest.xml", &xml(&app, true), true);
    z.add("res/mdpi/app.png", &[1], false);
    let apk = Apk::write(&z.finish(false));
    let mut out = [0xa5; 200];
    assert_eq!(appinfo_label_into(&apk.0, &mut out[..127]), 0);
    assert_eq!(out, [0xa5; 200]);
    assert_eq!(appinfo_label_into(&apk.0, &mut out), 1);
    assert_eq!(&out[..2], &[0, 0xa5]);
    assert_eq!(appinfo_iconpath_into(&apk.0, &mut out[..1]), 0);
    assert_eq!(appinfo_iconpath_into(&apk.0, &mut out[..4]), 1);
    assert_eq!(&out[..5], b"res\0\xa5");
}

#[test]
fn metadata_xml_extent_and_reference_buffer() {
    let mut manifest = xml(&element(3, &[(0, 1, RID), (1, 3, 11)], &[]), true);
    let mut pkg = chunk(0x200, 288, &block(0, &[0]));
    w32(&mut pkg, 8, 0x7f);
    let mut strings = pool(&["A\0B"], false);
    strings.extend(pkg);
    let mut table = chunk(2, 12, &strings);
    w32(&mut table, 8, 1);
    w32(&mut manifest, 4, 0);
    let mut z = Zip::default();
    z.add("AndroidManifest.xml", &manifest, false);
    z.add("resources.arsc", &table, false);
    z.add("res/app.png", b"data", false);
    let apk = Apk::write(&z.finish(false));
    apk.info("A", "res/app.png");
    let mut out = [0xa5; 128];
    assert_eq!(sf_resources::appinfo_label_into(&apk.0, &mut out), 1);
    assert_eq!(&out[..5], b"A\0B\0\xa5");
}

#[test]
fn resource_entry_cannot_read_another_type() {
    let mut first = block(0, &[0]);
    first.truncate(96);
    w32(&mut first, 4, 96);
    w16(&mut first, 88, 104);
    let mut second = block(0, &[3]);
    w32(&mut second, 8, 2);
    first.extend(second);
    let mut z = Zip::default();
    z.add("AndroidManifest.xml", &xml(&element(3, &[(0, 1, RID)], &[]), true), false);
    z.add("resources.arsc", &arsc(&first), false);
    let apk = Apk::write(&z.finish(false));
    assert!(sf_resources::appinfo_label(&apk.0).is_empty());
}
