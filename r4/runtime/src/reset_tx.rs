// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0
//! reset_all: the API owns fd 8. No paths, switches or deletion lists from argv.
//! Publish a durable rollback journal before touching any target. Until the
//! pending directory is retired even a fully published reset must roll back.
mod disk;
mod plan;
#[cfg(test)]
mod tests;

use crate::{transaction, Paths};
use disk::{Dir, Image, Journal, Snapshot};
use std::{
    ffi::OsString,
    fs,
    io::{self, Read, Write},
};

const PENDING: &str = ".reset.pending";
// First four are replaced; the rest are only removed if originally present.
const FILES: [&str; 11] = [
    "socfreq.conf",
    "app_modes.conf",
    "app_categories.conf",
    "dsleep.conf",
    "override.conf",
    "ai_app_caps.conf",
    "ai_app_caps_cap.conf",
    "learn.tsv",
    "learn_app.tsv",
    "learn.tsv.since",
    "learn_meta.tsv",
];

fn check(ok: bool) -> io::Result<()> {
    if ok {
        Ok(())
    } else {
        Err(io::ErrorKind::InvalidData.into())
    }
}

#[derive(Debug, PartialEq)]
enum Error {
    Arguments,
    Busy,
    Defaults,
    Packages,
    Write,
    Recovery,
    Verify,
}
impl From<io::Error> for Error {
    fn from(_: io::Error) -> Self {
        Self::Write
    }
}

#[cfg(test)]
type Hook<'a> = &'a dyn Fn(&str, usize) -> io::Result<()>;

struct Session<'a> {
    p: &'a Paths,
    #[cfg(test)]
    hook: Option<Hook<'a>>,
}
impl Session<'_> {
    fn step(&self, _phase: &str, _index: usize) -> io::Result<()> {
        #[cfg(test)]
        if let Some(hook) = self.hook {
            return hook(_phase, _index);
        }
        Ok(())
    }
    fn authorized(&self) -> io::Result<()> {
        #[cfg(test)]
        if self.hook.is_some() {
            return self.step("lock", 0);
        }
        transaction::require_lock(self.p)
    }
    fn guard(&self, root: &Dir, pending: &Dir) -> io::Result<()> {
        self.authorized()?;
        root.verify(&self.p.data)?;
        disk::absent(&root.path.join(".scene.pending"))?;
        pending.verify(&root.path.join(PENDING))
    }
    fn apply(&self, root: &Dir, catalog: bool, input: impl Read) -> Result<(), Error> {
        let pending = root.path.join(PENDING);
        disk::absent(&pending).map_err(|_| Error::Recovery)?;
        disk::absent(&root.path.join(".scene.pending")).map_err(|_| Error::Recovery)?;
        let old = root.snapshot()?;
        let seeds = plan::Seeds::read(self.p, root, catalog)?;
        let new = seeds.build(&old, input)?;
        let journal = Journal { old, new };
        let (path, stage) = root.private_dir()?;
        let prepare = (|| -> io::Result<()> {
            journal.save(&stage)?;
            stage.sync()?;
            self.step("prepared", 0)?;
            check(plan::Seeds::read(self.p, root, catalog)? == seeds)?;
            check(root.snapshot()? == journal.old)?;
            self.authorized()?;
            root.verify(&self.p.data)?;
            stage.verify(&path)?;
            disk::absent(&root.path.join(".scene.pending"))?;
            disk::absent(&pending)?;
            fs::rename(&path, &pending)
        })();
        if let Err(e) = prepare {
            stage.cleanup(&path);
            return Err(e.into());
        }
        // No retry, including when the final fsync fails after retirement.
        let published = root.sync().and_then(|_| {
            journal.validate(&stage)?;
            self.update(root, &stage, journal.old, &journal.new, false)
        });
        if published.is_err() {
            if disk::absent(&pending).is_ok() {
                return Err(Error::Verify);
            }
            self.guard(root, &stage)
                .and_then(|_| self.restore(root, &stage))
                .map_err(|_| Error::Recovery)?;
            return Err(Error::Write);
        }
        Ok(())
    }
    fn restore(&self, root: &Dir, pending: &Dir) -> io::Result<()> {
        self.guard(root, pending)?;
        let journal = Journal::load(pending)?;
        let current = root.snapshot()?;
        // Never overwrite a third version. Validate all eleven first, including
        // deletion targets and entries already restored by an earlier retry.
        for (i, image) in current.iter().enumerate() {
            check(disk::equal(image, &journal.old[i]) || disk::equal(image, &journal.new[i]))?;
        }
        self.update(root, pending, current, &journal.old, true)
    }
    fn update(
        &self,
        root: &Dir,
        pending: &Dir,
        mut current: Snapshot,
        goal: &Snapshot,
        undo: bool,
    ) -> io::Result<()> {
        let (before, after) = if undo {
            ("before-restore", "after-restore")
        } else {
            ("before-publish", "after-publish")
        };
        // `next` is expendable. Never consume a backup, even on rollback.
        let next = pending.path.join("next");
        disk::discard(&next)?;
        for (i, name) in FILES.iter().enumerate() {
            if disk::equal(&current[i], &goal[i]) {
                continue;
            }
            let dst = root.path.join(name);
            let staged = goal[i]
                .as_ref()
                .map(|image| image.write(&next))
                .transpose()?;
            self.step(before, i)?;
            self.guard(root, pending)?;
            check(disk::read(&dst)? == current[i])?;
            if let Some(staged) = &staged {
                check(disk::read(&next)?.as_ref() == Some(staged))?;
                fs::rename(&next, &dst)?;
            } else {
                fs::remove_file(&dst)?;
            }
            self.step(after, i)?;
            current[i] = disk::read(&dst)?;
            check(disk::equal(&current[i], &goal[i]))?;
            if let (Some(staged), Some(actual)) = (&staged, &current[i]) {
                check(staged.identity() == actual.identity())?;
            }
        }
        pending.sync()?;
        root.sync()?;
        self.step("verify", 0)?;
        check(root.snapshot()? == current)?;
        self.guard(root, pending)?;
        let (path, empty) = root.private_dir()?;
        if let Err(e) = fs::rename(root.path.join(PENDING), &path) {
            empty.cleanup(&path);
            return Err(e);
        }
        root.sync()?;
        pending.cleanup(&path);
        Ok(())
    }
    fn command(&self, args: &[OsString], input: impl Read) -> Result<(), Error> {
        let [op] = args else {
            return Err(Error::Arguments);
        };
        self.authorized().map_err(|_| Error::Busy)?;
        let root = Dir::open(&self.p.data)?;
        match op.to_str() {
            Some("recover") => {
                if let Some(pending) =
                    Dir::optional(&root.path.join(PENDING)).map_err(|_| Error::Recovery)?
                {
                    self.restore(&root, &pending).map_err(|_| Error::Recovery)?;
                }
                Ok(())
            }
            Some(op @ ("apply" | "apply-catalog")) => {
                self.apply(&root, op == "apply-catalog", input)
            }
            _ => Err(Error::Arguments),
        }
    }
}

pub(crate) fn run(p: &Paths, args: &[OsString]) -> i32 {
    let session = Session {
        p,
        #[cfg(test)]
        hook: None,
    };
    let (name, code) = match session.command(args, io::stdin().lock()) {
        Ok(()) => return 0,
        Err(Error::Arguments) => ("BAD_ARGS", 1),
        Err(Error::Busy) => ("BUSY", 8),
        Err(Error::Defaults) => ("NO_DEFAULT", 6),
        Err(Error::Packages) => ("NO_PM", 8),
        Err(Error::Write) => ("WRITE", 5),
        Err(Error::Recovery) => ("RECOVERY", 5),
        Err(Error::Verify) => ("VERIFY", 6),
    };
    let _ = writeln!(io::stderr().lock(), "E/{name}");
    code
}
