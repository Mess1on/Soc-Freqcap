// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0
//! A standalone list edit never reclassifies the package in another file.
use super::{error, write_error, Error, Kind, Paths, Target, LIMIT};
use crate::{config::Mode, scene_tx};
use std::{fmt::Write, io};

const FALLBACK: &str = "video_cpu=44\nvideo_gpu=0\nsocial_cpu=55\nsocial_gpu=0\n\
    reading_cpu=50\nreading_gpu=0\nnews_cpu=100\nnews_gpu=0\naudio_cpu=100\naudio_gpu=0\n";

fn package(pkg: &str) -> Result<(), Error> {
    scene_tx::package_ok(pkg).then_some(()).ok_or_else(|| error(1, "BAD_PKG"))
}
fn group(name: &str) -> Result<(), Error> {
    scene_tx::editable_group(name).then_some(()).ok_or_else(|| error(1, "BAD_CAT"))
}
fn percent(n: &str) -> Result<(), Error> {
    if !n.is_empty() && n.bytes().all(|c| c.is_ascii_digit()) && matches!(n.parse::<u8>(), Ok(0..=100)) {
        Ok(())
    } else {
        Err(error(1, "RANGE"))
    }
}

fn append(raw: &str, row: &str) -> String {
    let mut out = raw.to_owned();
    if !out.is_empty() && !out.ends_with('\n') {
        out.push('\n');
    }
    out.push_str(row);
    out.push('\n');
    out
}

// Appends preserve the existing bytes. Rewrites normalize CRLF and the last
// line as the legacy filters did. DUP and MISS leave even the inode intact.
fn game(raw: &str, pkg: &str, add: bool) -> Result<(String, String), Error> {
    let data = raw.replace('\r', "");
    let out = if add {
        if data.lines().any(|line| line == pkg) {
            return Ok((raw.to_owned(), format!("DUP {pkg}\n")));
        }
        let out = append(raw, pkg);
        if !scene_tx::games_fit(&out) { return Err(error(8, "LIMIT")); }
        out
    } else {
        let mut out = String::new();
        for line in data.lines().filter(|line| *line != pkg) {
            let _ = writeln!(out, "{line}");
        }
        out
    };
    Ok((out, format!("OK {pkg}\n")))
}

fn mode(raw: &str, pkg: &str, value: Option<&str>) -> Result<(String, String), Error> {
    let data = raw.replace('\r', "");
    let row = value.map(|v| format!("{pkg}={}", v.to_ascii_lowercase()));
    let mut found = false;
    let mut out = String::new();
    for line in data.lines() {
        if line.split_once('=').is_some_and(|(k, _)| k == pkg) {
            found = true;
            if let Some(new) = &row {
                if new == line { return Ok((raw.to_owned(), format!("DUP {new}\n"))); }
                let _ = writeln!(out, "{new}");
            }
        } else {
            let _ = writeln!(out, "{line}");
        }
    }
    if !found {
        let Some(new) = &row else { return Ok((raw.to_owned(), format!("MISS {pkg}\n"))); };
        out = append(raw, new);
        if !scene_tx::modes_fit(&out) { return Err(error(8, "LIMIT")); }
    }
    Ok((out, format!("OK {}\n", row.as_deref().unwrap_or(pkg))))
}

fn axes(raw: &str, name: &str, updates: &[(&str, &str)]) -> String {
    let mut out = String::new();
    for line in raw.lines() {
        if let Some((key, _)) = line.split_once('=') {
            if let Some((g, axis)) = key.trim_matches([' ', '\t']).split_once('_') {
                if g == name && updates.iter().any(|(k, _)| *k == axis) { continue; }
            }
        }
        let _ = writeln!(out, "{line}");
    }
    for (key, value) in updates {
        let _ = writeln!(out, "{name}_{key}={value}");
    }
    out
}

fn move_category(raw: &str, pkg: &str, name: &str) -> Result<(String, String), Error> {
    let mut out = String::new();
    for line in raw.lines() {
        if line.split_once('=').is_some_and(|(g, v)| scene_tx::editable_group(g) && v == pkg) { continue; }
        let _ = writeln!(out, "{line}");
    }
    if name != "none" {
        let _ = writeln!(out, "{name}={pkg}");
        if !scene_tx::categories_fit(&out) { return Err(error(8, "LIMIT")); }
    }
    Ok((out, format!("OK {pkg}={name}\n")))
}

pub(super) fn edit(p: &Paths, args: &[&str], catalog: bool, guard: impl Fn() -> io::Result<()>) -> Result<String, Error> {
    // Only typed operations are allowed. In particular, list files are not
    // available via generic put/remove and cannot take an arbitrary path.
    let kind = match args {
        ["games_add" | "games_del", pkg] => { package(pkg)?; Kind::Games }
        ["modes_set", pkg, v] => {
            package(pkg)?;
            if !v.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'/' | b':')) || Mode::parse(v).is_none() {
                return Err(error(1, "BAD_MODE"));
            }
            Kind::Modes
        }
        ["modes_del", pkg] => { package(pkg)?; Kind::Modes }
        ["cat_init"] => Kind::Categories,
        ["cat_set", g, k, v] => {
            group(g)?;
            if !scene_tx::preset_axis(&format!("{g}_{k}")) { return Err(error(1, "BAD_CAT_KEY")); }
            percent(v)?;
            Kind::Categories
        }
        ["cat_set_many", g, a, b, c] => {
            group(g)?;
            for n in [a, b, c] {
                if n.len() > 8 { return Err(error(1, "RANGE")); }
                percent(n)?;
            }
            Kind::Categories
        }
        ["cat_move", pkg, g] => {
            package(pkg)?;
            if *g != "none" { group(g)?; }
            Kind::Categories
        }
        _ => return Err(error(1, "BAD_ARGS")),
    };
    let pending = p.data.join(".scene.pending");
    let clear = || matches!(pending.symlink_metadata(), Err(e) if e.kind() == io::ErrorKind::NotFound);
    if !clear() { return Err(error(5, "RECOVERY")); }
    let target = Target::new(p, kind).map_err(write_error)?;
    let old = target.load().map_err(write_error)?;
    let absent = old.token == "absent";
    let seed;
    let raw = if absent && kind == Kind::Categories {
        seed = scene_tx::category_seed(p, catalog, true).map_err(write_error)?;
        seed.as_deref().unwrap_or(FALLBACK)
    } else {
        if old.bytes.contains(&0) { return Err(error(5, "WRITE")); }
        std::str::from_utf8(&old.bytes).map_err(|_| error(5, "WRITE"))?
    };
    let (body, reply) = match args {
        ["games_del", _] if absent => return Err(error(4, "NO_LIST")),
        ["modes_del", _] if absent => return Err(error(4, "NO_MODES")),
        [op @ ("games_add" | "games_del"), pkg] => game(raw, pkg, *op == "games_add")?,
        ["modes_set", pkg, v] => mode(raw, pkg, Some(v))?,
        ["modes_del", pkg] => mode(raw, pkg, None)?,
        ["cat_init"] => (raw.to_owned(), String::new()),
        ["cat_set", g, k, v] => (axes(raw, g, &[(k, v)]), format!("OK {g}_{k}={v}\n")),
        ["cat_set_many", g, a, b, c] => (axes(raw, g, &[("cpu_little", a), ("cpu_big", b), ("gpu", c)]), "OK\n".into()),
        ["cat_move", pkg, g] => move_category(raw, pkg, g)?,
        _ => return Err(error(1, "BAD_ARGS")),
    };
    if body.len() > LIMIT { return Err(error(8, "LIMIT")); }
    if absent || body.as_bytes() != old.bytes {
        target.publish(&old, Some(body.as_bytes()), || {
            guard()?;
            if !clear() { return Err(super::invalid()); }
            Ok(())
        })?;
    }
    Ok(reply)
}
