// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0
//! Pure equivalent of the three app_scene_set filters. Keep LF normalization,
//! comments, first request order, duplicate argument counts and scene_fits limits.
use super::{Error, Image, Snapshot};
use crate::config::{valid_package, GROUPS, LIMIT};
use std::{collections::HashSet, ffi::OsString};

pub(super) struct Request<'a> {
    scene: &'a str,
    packages: Vec<&'a str>,
    chosen: HashSet<&'a str>,
}

fn category(key: &str) -> bool {
    GROUPS.iter().any(|s| key.eq_ignore_ascii_case(s))
}

pub(crate) fn editable_group(name: &str) -> bool {
    matches!(name, "video" | "social" | "reading" | "news" | "audio")
}

pub(crate) fn preset_axis(key: &str) -> bool {
    key.split_once('_').is_some_and(|(group, axis)| {
        editable_group(group) && matches!(axis, "cpu" | "cpu_mid2" | "cpu_mid" | "cpu_big" | "cpu_little" | "gpu")
    })
}

fn trim(s: &str) -> &str {
    s.trim_matches([' ', '\t'])
}

fn counts(raw: &[u8]) -> bool {
    let v = raw.trim_ascii();
    !v.starts_with(b"#") && v.contains(&b'.')
}

fn unique_fits<'a>(rows: impl Iterator<Item = &'a [u8]>) -> bool {
    let mut seen = HashSet::new();
    rows.filter(|s| counts(s) && seen.insert(s.trim_ascii())).nth(512).is_none()
}

pub(crate) fn games_fit(games: &str) -> bool {
    unique_fits(games.split_terminator('\n').flat_map(|l| l.as_bytes().chunks(255)))
}

pub(crate) fn modes_fit(modes: &str) -> bool {
    unique_fits(modes.lines().filter_map(|l| l.split_once('=').map(|(k, _)| k.as_bytes())))
}

pub(crate) fn categories_fit(categories: &str) -> bool {
    categories.lines().filter_map(|l| l.split_once('='))
        .filter(|(k, v)| category(trim(k)) && counts(v.as_bytes()))
        .nth(512).is_none()
}

fn fits(scene: &str, games: &str, categories: &str) -> bool {
    match scene {
        "none" => true,
        "game" => games_fit(games),
        _ => categories_fit(categories),
    }
}

pub(crate) fn package_ok(pkg: &str) -> bool {
    valid_package(pkg) && !pkg.starts_with('.') && !pkg.ends_with('.') && !pkg.contains("..")
}

impl<'a> Request<'a> {
    pub(super) fn parse(args: &'a [OsString]) -> Result<Self, Error> {
        let scene = args
            .first()
            .and_then(|a| a.to_str())
            .ok_or(Error::Category)?;
        if !editable_group(scene) && !matches!(scene, "none" | "game") {
            return Err(Error::Category);
        }
        if !(2..=301).contains(&args.len()) {
            return Err(Error::Arguments);
        }
        let mut chosen = HashSet::new();
        let mut packages = Vec::new();
        for name in &args[1..] {
            let pkg = name.to_str().ok_or(Error::Package)?;
            if !package_ok(pkg) {
                return Err(Error::Package);
            }
            if chosen.insert(pkg) {
                packages.push(pkg);
            }
        }
        Ok(Self {
            scene,
            chosen,
            packages,
        })
    }

    pub(super) fn build(&self, old: &Snapshot, default: &str) -> Result<[Image; 3], Error> {
        let mut result: [String; 3] = Default::default();
        for (i, out) in result.iter_mut().enumerate() {
            let source = old[i]
                .as_ref()
                .map_or(if i == 1 { default } else { "" }, |v| &v.text);
            for raw in source.split_terminator('\n') {
                let line = raw.strip_suffix('\r').unwrap_or(raw);
                let remove = match (i, line.split_once('=')) {
                    (0, Some((k, _))) => self.chosen.contains(trim(k)),
                    (1, Some((k, v))) => category(trim(k)) && self.chosen.contains(trim(v)),
                    (2, _) => self.chosen.contains(trim(line)),
                    _ => false,
                };
                if !remove {
                    out.push_str(line);
                    out.push('\n');
                }
            }
        }
        let [_, categories, games] = &mut result;
        for pkg in &self.packages {
            match self.scene {
                "none" => (),
                "game" => {
                    games.push_str(pkg);
                    games.push('\n');
                }
                scene => {
                    categories.push_str(scene);
                    categories.push('=');
                    categories.push_str(pkg);
                    categories.push('\n');
                }
            }
        }
        if !fits(self.scene, games, categories) || result.iter().any(|text| text.len() > LIMIT) {
            return Err(Error::Limit);
        }
        Ok(result.map(|text| Image { text, mode: 0o644 }))
    }
}
