// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0
//! Installed defaults take precedence. Compact modules have a data-only
//! catalog, never a reason to run a shell script or seed unrelated files.
use super::{check, disk, Dir, Error, Image, Paths, Snapshot, FILES};
use crate::{
    config::{Fields, LIMIT},
    scene_tx, sleep_caps,
};
use std::{
    collections::BTreeSet,
    io::{self, Read},
};

#[derive(PartialEq)]
pub(super) struct Seeds {
    base: [Option<Image>; 3],
    balanced: Option<Image>,
    catalog: Option<Image>,
    script: Option<Image>,
    white: Option<Image>,
}
fn get(dir: &Option<Dir>, name: &str) -> io::Result<Option<Image>> {
    match dir {
        Some(d) => disk::read(&d.path.join(name)),
        None => Ok(None),
    }
}
fn section(raw: &str, key: &str) -> Result<String, Error> {
    let mut inside = false;
    let mut out = String::new();
    let mut found = false;
    for line in raw.lines() {
        if let Some(name) = line.strip_prefix("#@sf ") {
            inside = name == key;
            if inside && found {
                return Err(Error::Defaults);
            }
            found |= inside;
        } else if inside {
            out.push_str(line);
            out.push('\n');
        }
    }
    if out.is_empty() {
        return Err(Error::Defaults);
    }
    Ok(out)
}
fn text(image: &Option<Image>) -> &str {
    image.as_ref().map_or("", |v| &v.text)
}
impl Seeds {
    pub fn read(p: &Paths, root: &Dir, compact: bool) -> io::Result<Self> {
        let defaults = Dir::optional(&root.path.join("defaults"))?;
        let module = Dir::optional(&p.module)?;
        let scripts = match &module {
            Some(m) => Dir::optional(&m.path.join("scripts"))?,
            None => None,
        };
        let mut base: [Option<Image>; 3] = Default::default();
        for (i, item) in base.iter_mut().enumerate() {
            *item = get(&defaults, FILES[i])?;
            if item.is_none() && !compact {
                *item = get(&module, FILES[i])?;
            }
        }
        let catalog = if compact && base.iter().any(Option::is_none) {
            get(&scripts, "defaults.ini")?
        } else {
            None
        };
        Ok(Self {
            base,
            catalog,
            balanced: get(&defaults, "app_categories_bal.conf")?,
            script: get(&scripts, "deep_sleep.sh")?,
            white: get(&scripts, "builtin_white.txt")?,
        })
    }
    pub fn build(&self, old: &Snapshot, input: impl Read) -> Result<Snapshot, Error> {
        let mut output = Snapshot::default();
        let mut base = [String::new(), String::new(), String::new()];
        for (i, value) in base.iter_mut().enumerate() {
            if let Some(v) = &self.base[i] {
                value.clone_from(&v.text);
            } else if let Some(db) = &self.catalog {
                *value = section(&db.text, FILES[i])?;
            } else if i == 0 {
                return Err(Error::Defaults);
            }
        }
        let [defaults, modes, mut categories] = base;
        let previous = text(&old[0]);
        let conf = config(&defaults, previous)?;
        if self.balanced.is_some() {
            let mut user = String::new();
            for line in categories.split_terminator('\n') {
                if !line
                    .split_once('=')
                    .is_some_and(|(k, _)| scene_tx::preset_axis(k.trim_matches([' ', '\t'])))
                {
                    user.push_str(line);
                    user.push('\n');
                }
            }
            categories = user;
        }
        check(scene_tx::modes_fit(&modes) && scene_tx::categories_fit(&categories))?;
        let mut sleep = sleep_template(self.script.as_ref(), text(&old[3]), previous)?;
        whitelist(&mut sleep, text(&self.white), input)?;
        check(sleep.len() <= 65536)?;
        for (i, data) in [conf, modes, categories, sleep].into_iter().enumerate() {
            check(data.len() <= LIMIT)?;
            output[i] = Some(Image::new(data, 0o644));
        }
        Ok(output)
    }
}

// Never import an opt-in from defaults or turn an existing opt-in into a
// newly effective write. Keep local markers (including duplicates) verbatim.
fn config(defaults: &str, previous: &str) -> Result<String, Error> {
    let old = Fields::parse(previous);
    let fields = Fields::parse(defaults);
    if fields.get("STRATEGY") != Some("cap") {
        return Err(Error::Defaults);
    }
    let mut out = String::new();
    for line in defaults.split_inclusive('\n') {
        let raw = line.trim_ascii();
        if !raw.is_empty() && !raw.starts_with('#') {
            let (key, value) = raw.split_once('=').ok_or(Error::Defaults)?;
            let key = key.trim_ascii();
            if key.starts_with("R4_OPT_")
                || key.starts_with("SCENE_")
                || key == "DEEP_SLEEP_FREQ"
                || matches!(
                    key,
                    "FAS_ENABLED"
                        | "THREAD_ALLOC"
                        | "THREAD_ALLOC_GAME"
                        | "GPU_BOOST_OFF"
                        | "BIG_OFFLINE"
                        | "BIG_MIN"
                        | "KT_CPUSET"
                        | "LIMITER"
                ) && value != "0"
            {
                return Err(Error::Defaults);
            }
            // Factory KERNEL_TUNE=2 is inert without a local grant. Do not
            // awaken a dormant grant when restoring the fixed strategy.
            if key == "KERNEL_TUNE"
                && old.get("R4_OPT_KERNEL_TUNE") == Some("1")
                && (old.get("STRATEGY") != Some("cap")
                    || !matches!(old.get(key), Some("1" | "2" | "3")))
            {
                out.push_str("KERNEL_TUNE=0\n");
                continue;
            }
            if key == "FAS_OBSERVE" && old.contains(key) && old.get(key) != Some("0") {
                out.push_str("FAS_OBSERVE=1\n");
                continue;
            }
        }
        out.push_str(line);
    }
    for line in previous.split_inclusive('\n') {
        let Some((key, _)) = line.trim_ascii_start().split_once('=') else {
            continue;
        };
        if key.starts_with("R4_OPT_") {
            if !out.ends_with('\n') {
                out.push('\n');
            }
            out.push_str(line);
        }
    }
    Ok(out)
}

// Only extract the literal here-document. Neither the script nor a field from
// it can grant consent. A disabled, missing or ambiguous switch stays off.
fn sleep_template(script: Option<&Image>, raw: &str, previous: &str) -> Result<String, Error> {
    let Some(script) = script else {
        return Ok("enable=0\n".into());
    };
    let (_, body) = script
        .text
        .split_once("ds_conf_write() {")
        .ok_or(Error::Defaults)?;
    let (_, body) = body.split_once("<<'EOF'\n").ok_or(Error::Defaults)?;
    let (body, _) = body.split_once("\nEOF\n").ok_or(Error::Defaults)?;
    let mut entries = raw.lines().filter_map(|line| {
        let (k, v) = line.split('#').next()?.split_once('=')?;
        (k.trim() == "enable").then(|| v.trim())
    });
    let enabled = raw.len() <= 65536 && entries.next() == Some("1") && entries.next().is_none();
    let mut caps = raw.lines().filter_map(|line| {
        let (k, v) = line.split('#').next()?.split_once('=')?;
        (k.trim() == "sleep_caps").then(|| v.trim())
    });
    let linked = enabled
        && match caps.next() {
            Some(value) => {
                caps.next().is_none() && sleep_caps::edit("enable=1\n", "caps", value).is_some()
            }
            None => Fields::parse(previous).on("DEEP_SLEEP_FREQ", false),
        };
    let mut out = String::new();
    let mut settings = Vec::new();
    for line in body.lines() {
        if !line.trim().is_empty() && !line.trim_start().starts_with('#') {
            settings.push(line);
        }
        match line {
            "enable=1" if !enabled => out.push_str("enable=0"),
            "sleep_caps=auto" if !linked => continue,
            _ => out.push_str(line),
        }
        out.push('\n');
    }
    if settings != ["enable=1", "sleep_caps=auto"] {
        return Err(Error::Defaults);
    }
    Ok(out)
}

fn package(s: &str) -> bool {
    // Android also reports single-component system names such as `android`.
    s.len() < 256
        && s.split('.').all(|part| {
            !part.is_empty() && part.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
        })
}
fn whitelist(out: &mut String, white: &str, input: impl Read) -> Result<(), Error> {
    const MAX: u64 = 1024 * 1024;
    let mut list = String::new();
    if input
        .take(MAX + 1)
        .read_to_string(&mut list)
        .map_err(|_| Error::Packages)? as u64
        > MAX
    {
        return Err(Error::Packages);
    }
    let rows = list
        .strip_suffix("#reset-pm-end\n")
        .ok_or(Error::Packages)?;
    let mut wanted = BTreeSet::new();
    for row in white.lines() {
        let name = row.split('#').next().unwrap_or_default().trim_ascii();
        if name.is_empty() {
            continue;
        }
        if !package(name) {
            return Err(Error::Defaults);
        }
        wanted.insert(name);
    }
    if !wanted.is_empty() && !rows.ends_with('\n') {
        return Err(Error::Packages);
    }
    let mut found = BTreeSet::new();
    for line in rows.lines() {
        let name = line
            .strip_prefix("package:")
            .filter(|s| package(s))
            .ok_or(Error::Packages)?;
        if wanted.contains(name) {
            found.insert(name);
        }
    }
    for name in found {
        out.push_str("white=");
        out.push_str(name);
        out.push('\n');
    }
    Ok(())
}
