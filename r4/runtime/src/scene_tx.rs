// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0
//! One lock owner (api.sh), one journal, one commit point (retiring pending).
//! A crash before retirement always rolls back, including after the last rename.
mod disk;
mod plan;
pub(crate) use plan::{categories_fit, editable_group, games_fit, modes_fit, package_ok, preset_axis};
#[cfg(test)]
mod tests;

use crate::{transaction, Paths};
use disk::{directory, optional_directory, read, write, Image, Snapshot};
use std::{
    ffi::OsString,
    fs,
    io::{self, Write},
    path::PathBuf,
};

const FILES: [(&str, &str); 3] = [
    ("modes", "app_modes.conf"),
    ("categories", "app_categories.conf"),
    ("games", "games.txt"),
];
const PENDING: &str = ".scene.pending";

/// Only the standalone category editor strips preset axes on a balanced install.
/// A joint scene transaction retains its existing unfiltered seed semantics.
pub(crate) fn category_seed(p: &Paths, catalog: bool, standalone: bool) -> io::Result<Option<String>> {
    let defaults = p.data.join("defaults");
    if optional_directory(&defaults)?.is_some() {
        if let Some(image) = read(&defaults.join(FILES[1].1))? {
            if standalone && read(&defaults.join("app_categories_bal.conf"))?.is_some() {
                let mut seed = String::new();
                for line in image.text.split_terminator('\n') {
                    if !line.split_once('=').is_some_and(|(k, _)| plan::preset_axis(k.trim_matches([' ', '\t']))) {
                        seed.push_str(line);
                        seed.push('\n');
                    }
                }
                return Ok(Some(seed));
            }
            return Ok(Some(image.text));
        }
    }
    if !catalog && optional_directory(&p.module)?.is_some() {
        return Ok(read(&p.module.join(FILES[1].1))?.map(|image| image.text));
    }
    Ok(None)
}

#[derive(Debug, PartialEq)]
enum Error {
    Arguments,
    Category,
    Package,
    Limit,
    Write,
    Recovery,
}
impl From<io::Error> for Error {
    fn from(_: io::Error) -> Self {
        Self::Write
    }
}
fn check(ok: bool) -> io::Result<()> {
    if ok {
        Ok(())
    } else {
        Err(io::ErrorKind::InvalidData.into())
    }
}

#[cfg(test)]
type Hook<'a> = &'a dyn Fn(&str, usize) -> io::Result<()>;

struct Journal<'a> {
    p: &'a Paths,
    pending: PathBuf,
    #[cfg(test)]
    hook: Option<Hook<'a>>,
}
impl<'a> Journal<'a> {
    fn new(p: &'a Paths) -> Self {
        Self {
            p,
            pending: p.data.join(PENDING),
            #[cfg(test)]
            hook: None,
        }
    }
    fn authorized(&self) -> io::Result<()> {
        #[cfg(test)]
        if self.hook.is_some() {
            return self.step("lock", 0);
        }
        transaction::require_lock(self.p)
    }
    fn step(&self, _op: &str, _i: usize) -> io::Result<()> {
        #[cfg(test)]
        if let Some(hook) = self.hook {
            return hook(_op, _i);
        }
        Ok(())
    }
    fn defaults(&self, catalog: bool) -> io::Result<String> {
        Ok(category_seed(self.p, catalog, false)?.unwrap_or_default())
    }
    fn set(&self, args: &[OsString], catalog: bool) -> Result<(), Error> {
        self.authorized()?;
        let req = plan::Request::parse(args)?;
        let root = directory(&self.p.data)?;
        if optional_directory(&self.pending)?.is_some() {
            return Err(Error::Recovery);
        }
        let old = disk::snapshot(&self.p.data)?;
        let defaults = if old[1].is_none() {
            self.defaults(catalog)?
        } else {
            String::new()
        };
        let new = req.build(&old, &defaults)?;
        let stage = disk::private_dir(&self.p.data, "scene")?;
        let prepare = (|| -> io::Result<()> {
            for (i, (key, _)) in FILES.iter().enumerate() {
                self.step("backup", i)?;
                match &old[i] {
                    Some(image) => write(&stage.join(format!("{key}.old")), image)?,
                    None => write(
                        &stage.join(format!("{key}.absent")),
                        &Image::private(String::new()),
                    )?,
                }
                write(&stage.join(key), &new[i])?;
            }
            write(&stage.join("manifest"), &disk::manifest(&old, &new))?;
            directory(&stage)?.sync_all()?;
            self.authorized()?;
            check(
                disk::snapshot(&self.p.data)? == old
                    && optional_directory(&self.pending)?.is_none(),
            )?;
            fs::rename(&stage, &self.pending)
        })();
        if let Err(e) = prepare {
            let _ = fs::remove_dir_all(stage);
            return Err(e.into());
        }
        // Never retry publication. A normal failure may restore only while the
        // pending marker is still present and the original lock is held.
        if root
            .sync_all()
            .and_then(|_| self.publish(&old, &new))
            .is_err()
        {
            self.restore().map_err(|_| Error::Recovery)?;
            return Err(Error::Write);
        }
        Ok(())
    }
    fn publish(&self, old: &Snapshot, new: &[Image; 3]) -> io::Result<()> {
        for (i, (key, name)) in FILES.iter().enumerate() {
            let dst = self.p.data.join(name);
            let src = self.pending.join(key);
            self.step("before-publish", i)?;
            self.authorized()?;
            check(read(&dst)? == old[i] && read(&src)?.as_ref() == Some(&new[i]))?;
            fs::rename(&src, &dst)?;
            self.step("after-publish", i)?;
            check(read(&dst)?.as_ref() == Some(&new[i]))?;
        }
        self.retire(new.each_ref().map(Some))
    }
    fn restore(&self) -> io::Result<()> {
        self.authorized()?;
        directory(&self.p.data)?;
        directory(&self.pending)?;
        // Validate all records and every target before the first rollback.
        let current = disk::snapshot(&self.p.data)?;
        let old = disk::backups(&self.pending, &current)?;
        for (i, (key, name)) in FILES.iter().enumerate() {
            if current[i] == old[i] {
                continue;
            }
            let dst = self.p.data.join(name);
            self.step("before-restore", i)?;
            self.authorized()?;
            check(read(&dst)? == current[i])?;
            if let Some(image) = &old[i] {
                // Never consume .old. A previous interrupted copy (.back) is
                // expendable; unlink it rather than following or truncating it.
                let scratch = self.pending.join(format!("{key}.back"));
                disk::discard_scratch(&scratch)?;
                write(&scratch, image)?;
                check(read(&dst)? == current[i])?;
                fs::rename(scratch, &dst)?;
            } else {
                fs::remove_file(&dst)?;
            }
            self.step("after-restore", i)?;
            check(read(&dst)? == old[i])?;
        }
        self.retire(old.each_ref().map(Option::as_ref))
    }
    fn retire(&self, expected: [Option<&Image>; 3]) -> io::Result<()> {
        let root = directory(&self.p.data)?;
        directory(&self.pending)?.sync_all()?;
        root.sync_all()?;
        self.step("verify", 0)?;
        self.authorized()?;
        check(disk::snapshot(&self.p.data)?.each_ref().map(Option::as_ref) == expected)?;
        let retired = disk::private_dir(&self.p.data, "retired")?;
        if let Err(e) = fs::rename(&self.pending, &retired) {
            let _ = fs::remove_dir(retired);
            return Err(e);
        }
        // Retirement, not cleanup, is the commit point. On an fsync failure
        // preserve the retired copies for inspection; never republish them.
        root.sync_all()?;
        let _ = fs::remove_dir_all(retired);
        Ok(())
    }
    fn command(&self, args: &[OsString]) -> Result<(), Error> {
        match args.first().and_then(|v| v.to_str()) {
            Some("recover") if args.len() == 1 => self
                .authorized()
                .and_then(|_| {
                    if optional_directory(&self.pending)?.is_some() {
                        self.restore()?;
                    }
                    Ok(())
                })
                .map_err(|_| Error::Recovery),
            Some(op @ ("set" | "set-catalog")) => {
                self.set(&args[1..], op == "set-catalog")?;
                writeln!(io::stdout().lock(), "OK {}", args.len() - 2)?;
                Ok(())
            }
            _ => Err(Error::Arguments),
        }
    }
}

pub(super) fn run(p: &Paths, args: &[OsString]) -> i32 {
    let (name, code) = match Journal::new(p).command(args) {
        Ok(()) => return 0,
        Err(Error::Arguments) => ("BAD_ARGS", 1),
        Err(Error::Category) => ("BAD_CAT", 1),
        Err(Error::Package) => ("BAD_PKG", 1),
        Err(Error::Limit) => ("LIMIT", 8),
        Err(Error::Write) => ("WRITE", 5),
        Err(Error::Recovery) => ("RECOVERY", 5),
    };
    let _ = writeln!(io::stderr().lock(), "E/{name}");
    code
}
