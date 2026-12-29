// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0
//! Single-file publication for the script's existing exclusive API session.
//! No arbitrary path argument, second lock, shell retry or device writes.
use crate::{
    config::LIMIT,
    control::{self, Error},
    lifecycle, open_read, read_small, same_object, Paths,
};
use std::ffi::OsString;
use std::fs::{self, File, Metadata, OpenOptions, Permissions};
use std::io::{self, Read, Write};
use std::os::unix::fs::{MetadataExt, OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
#[cfg(test)]
mod tests;
mod lists;
mod ai;
mod ai_probe;
pub(crate) use ai_probe::ai_probe;

fn invalid() -> io::Error {
    io::ErrorKind::InvalidData.into()
}
fn error(code: i32, reason: &str) -> Error {
    Error(code, reason.into())
}
fn write_error(_: io::Error) -> Error {
    error(5, "WRITE")
}
fn unconfirmed(_: io::Error) -> Error {
    error(6, "VERIFY")
}
fn regular(m: &Metadata, uid: u32) -> bool {
    m.is_file() && m.nlink() == 1 && m.uid() == uid && m.mode() & 0o7022 == 0
}

// fd 8 is inherited explicitly, including when mksh sets CLOEXEC. flock(1)
// acquired it on the shell's open file description; its reported PID may
// already have exited. Check that description, not just the legacy PID file.
pub(crate) fn require_lock(p: &Paths) -> io::Result<()> {
    lifecycle::runtime_identity(&p.data)?;
    let dir = p.data.symlink_metadata()?;
    let fd = fs::metadata("/proc/self/fd/8")?;
    if !same_object(&dir, &fd) {
        return Err(invalid());
    }
    let info =
        String::from_utf8(read_small(Path::new("/proc/self/fdinfo/8"), 65536)?).map_err(|_| invalid())?;
    let held = info.lines().any(|row| {
        let f: Vec<_> = row.split_ascii_whitespace().collect();
        matches!(
            f.as_slice(),
            ["lock:", _, "FLOCK", "ADVISORY", "WRITE", _, _, "0", "EOF"]
        ) && f[6].rsplit(':').next().and_then(|n| n.parse::<u64>().ok()) == Some(dir.ino())
    });
    if !held {
        return Err(invalid());
    }
    let marker = p.data.join(".api-write.lock");
    lifecycle::runtime_identity(&marker)?;
    let file = marker.join("pid");
    if !regular(&file.symlink_metadata()?, dir.uid()) {
        return Err(invalid());
    }
    let pid = String::from_utf8(read_small(&file, 32)?).map_err(|_| invalid())?;
    let n = pid.trim_end().parse::<i32>().map_err(|_| invalid())?;
    if n <= 1 || pid != format!("{n}\n") || !same_object(&dir, &fs::metadata(format!("/proc/{n}/fd/8"))?) {
        return Err(invalid());
    }
    Ok(())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    Config,
    Fas,
    Rules,
    Profile,
    Sleep,
    Modes,
    Games,
    Categories,
    AiSmart,
    AiCap,
}
impl Kind {
    fn auxiliary(name: &str) -> Result<Self, Error> {
        match name {
            "fas" => Ok(Self::Fas),
            "rules" => Ok(Self::Rules),
            "profile" => Ok(Self::Profile),
            "sleep" => Ok(Self::Sleep),
            _ => Err(error(1, "BAD_ARGS")),
        }
    }
    fn spec(self) -> (&'static str, usize, u32) {
        match self {
            Self::Config => ("socfreq.conf", LIMIT, 0o644),
            Self::Fas => ("fas_excluded.txt", 512 * 161, 0o600),
            Self::Rules => ("thread_rules.conf", 98304, 0o600),
            Self::Profile => ("thread_profile.conf", 32768, 0o600),
            Self::Sleep => ("dsleep.conf", 65536, 0o644),
            Self::Modes => ("app_modes.conf", LIMIT, 0o644),
            Self::Games => ("games.txt", LIMIT, 0o644),
            Self::Categories => ("app_categories.conf", LIMIT, 0o644),
            Self::AiSmart => ("ai_app_caps.conf", LIMIT, 0o600),
            Self::AiCap => ("ai_app_caps_cap.conf", LIMIT, 0o600),
        }
    }
}

#[derive(PartialEq, Eq, Debug)]
struct Snapshot {
    token: String,
    bytes: Vec<u8>,
}
fn token(m: &Metadata) -> String {
    format!(
        "{}:{}:{}:{}:{}:{}:{}:{}",
        m.dev(),
        m.ino(),
        m.len(),
        m.mode(),
        m.mtime(),
        m.mtime_nsec(),
        m.ctime(),
        m.ctime_nsec()
    )
}
struct Staged {
    path: PathBuf,
    file: File,
}
impl Drop for Staged {
    fn drop(&mut self) {
        if self
            .file
            .metadata()
            .ok()
            .zip(self.path.symlink_metadata().ok())
            .is_some_and(|(a, b)| same_object(&a, &b))
        {
            let _ = fs::remove_file(&self.path);
        }
    }
}

struct Target {
    dir: File,
    root: PathBuf,
    path: PathBuf,
    uid: u32,
    limit: usize,
    mode: u32,
}
impl Target {
    fn new(p: &Paths, kind: Kind) -> io::Result<Self> {
        lifecycle::runtime_identity(&p.data)?;
        let dir = open_read(&p.data)?;
        let m = dir.metadata()?;
        if !m.is_dir() || !same_object(&m, &p.data.symlink_metadata()?) {
            return Err(invalid());
        }
        // Pin the parent directory even if an upgrade replaces the original path.
        use std::os::fd::AsRawFd;
        let root = PathBuf::from(format!("/proc/self/fd/{}", dir.as_raw_fd()));
        let (name, limit, mode) = kind.spec();
        Ok(Self {
            path: root.join(name),
            root,
            dir,
            uid: m.uid(),
            limit,
            mode,
        })
    }
    fn load(&self) -> io::Result<Snapshot> {
        let file = match open_read(&self.path) {
            Err(e) if e.kind() == io::ErrorKind::NotFound => {
                return Ok(Snapshot {
                    token: "absent".into(),
                    bytes: vec![],
                })
            }
            other => other?,
        };
        let m = file.metadata()?;
        if !regular(&m, self.uid) || m.len() > self.limit as u64 {
            return Err(invalid());
        }
        let mut bytes = Vec::with_capacity(m.len() as usize);
        file.take(self.limit as u64 + 1).read_to_end(&mut bytes)?;
        if bytes.len() as u64 != m.len() || token(&self.path.symlink_metadata()?) != token(&m) {
            return Err(invalid());
        }
        Ok(Snapshot {
            token: token(&m),
            bytes,
        })
    }
    fn stage(&self) -> io::Result<Staged> {
        static SEQ: AtomicU64 = AtomicU64::new(0);
        let path = self.root.join(format!(
            ".soc-tx.{}.{}.{}",
            std::process::id(),
            crate::mono_ms(),
            SEQ.fetch_add(1, Ordering::Relaxed)
        ));
        let file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .custom_flags(libc::O_CLOEXEC | libc::O_NOFOLLOW)
            .open(&path)?;
        Ok(Staged { path, file })
    }
    fn publish(
        &self,
        old: &Snapshot,
        body: Option<&[u8]>,
        guard: impl Fn() -> io::Result<()>,
    ) -> Result<(), Error> {
        let mut staged = None;
        if let Some(bytes) = body {
            if bytes.len() > self.limit {
                return Err(error(5, "WRITE"));
            }
            let mut tmp = self.stage().map_err(write_error)?;
            tmp.file.write_all(bytes).map_err(write_error)?;
            tmp.file
                .set_permissions(Permissions::from_mode(self.mode))
                .map_err(write_error)?;
            tmp.file.sync_all().map_err(write_error)?;
            let st = tmp.file.metadata().map_err(write_error)?;
            if !regular(&st, self.uid)
                || st.len() != bytes.len() as u64
                || !same_object(&st, &tmp.path.symlink_metadata().map_err(write_error)?)
            {
                return Err(error(5, "WRITE"));
            }
            staged = Some(tmp);
        }
        guard().map_err(|_| error(8, "BUSY"))?;
        if &self.load().map_err(write_error)? != old {
            return Err(error(8, "STALE"));
        }
        if let Some(tmp) = &staged {
            // A changed pathname is not our scratch file, even after sync.
            let check = tmp.path.symlink_metadata().map_err(write_error)?;
            if !regular(&check, self.uid) || !same_object(&check, &tmp.file.metadata().map_err(write_error)?)
            {
                return Err(error(5, "WRITE"));
            }
            fs::rename(&tmp.path, &self.path).map_err(write_error)?;
        } else if old.token != "absent" {
            fs::remove_file(&self.path).map_err(write_error)?;
        } else {
            return Ok(());
        }
        // From this point the rename/unlink may already be visible. Never retry.
        self.dir.sync_all().map_err(unconfirmed)?;
        guard().map_err(unconfirmed)?;
        let actual = self.load().map_err(unconfirmed)?;
        if let (Some(bytes), Some(tmp)) = (body, staged) {
            let meta = tmp.file.metadata().map_err(unconfirmed)?;
            if actual.bytes != bytes || actual.token != token(&meta) || meta.mode() & 0o777 != self.mode {
                return Err(error(6, "VERIFY"));
            }
        } else if actual.token != "absent" {
            return Err(error(6, "VERIFY"));
        }
        Ok(())
    }
}

fn conf(p: &Paths, args: &[&str], guard: impl Fn() -> io::Result<()>) -> Result<String, Error> {
    if !matches!(
        args.first(),
        Some(&("conf_sync" | "conf_set" | "conf_set_many" | "conf_import_many"))
    ) {
        return Err(error(1, "BAD_ARGS"));
    }
    let target = Target::new(p, Kind::Config).map_err(write_error)?;
    let old = target.load().map_err(|_| {
        if args[0] == "conf_sync" {
            error(4, "NO_CONF")
        } else {
            error(5, "WRITE")
        }
    })?;
    if old.token == "absent" {
        return Err(error(4, "NO_CONF"));
    }
    let plan = control::execute(args, old.bytes.as_slice())?;
    if args[0] == "conf_sync" {
        return Ok(plan);
    }
    let (receipt, bytes) = plan.split_once('\n').ok_or_else(|| error(6, "VERIFY"))?;
    let count = receipt
        .strip_prefix("OK ")
        .and_then(|n| n.parse::<usize>().ok())
        .ok_or_else(|| error(6, "VERIFY"))?;
    if count != 0 {
        if bytes.is_empty() {
            return Err(error(6, "VERIFY"));
        }
        target.publish(&old, Some(bytes.as_bytes()), guard)?;
    }
    if let ["conf_set", k, v] = args {
        Ok(format!("OK {k}={v}\n"))
    } else {
        Ok(format!("{receipt}\n"))
    }
}

// A whitelist operation cannot change any non-whitelist line, including
// duplicate or malformed grants. Only an explicit caps edit may add a grant
// to an existing file. Validate the result again against the locked bytes.
fn sleep_change(old: &Snapshot, body: &[u8], intent: &[&str]) -> bool {
    let (Ok(raw), Ok(new)) = (std::str::from_utf8(&old.bytes), std::str::from_utf8(body)) else {
        return false;
    };
    let fresh = old.token == "absent";
    let [key, value] = intent else { return false };
    if !fresh && matches!(*key, "enable" | "caps") {
        return crate::sleep_caps::edit(raw, key, value).as_deref() == Some(new);
    }
    if !matches!(*key, "add" | "del" | "seed") && !(fresh && matches!(*key, "init" | "enable")) {
        return false;
    }
    let keep = |line: &&str| !line.starts_with("white=");
    let lines = new.split_terminator('\n').filter(keep);
    if fresh {
        let enable = match (*key, *value) {
            ("enable", "0") => "enable=0",
            ("enable", "1") | ("init" | "add" | "del" | "seed", _) => "enable=1",
            _ => return false,
        };
        let fields: Vec<_> = lines.filter(|s| !s.starts_with('#') && !s.is_empty()).collect();
        return fields == [enable, "sleep_caps=auto"] || fields == ["sleep_caps=auto", enable];
    }
    lines.eq(raw.split_terminator('\n').filter(keep))
}

fn execute(p: &Paths, args: &[&str], input: impl Read) -> Result<String, Error> {
    let guard = || require_lock(p);
    guard().map_err(|_| error(8, "BUSY"))?;
    if let [op @ ("ai-plan" | "ai-commit"), rest @ ..] = args {
        return ai::edit(p, rest, *op == "ai-plan", input, guard);
    }
    if let [op @ ("list" | "list-catalog"), rest @ ..] = args {
        return lists::edit(p, rest, *op == "list-catalog", guard);
    }
    if let ["conf", rest @ ..] = args {
        return conf(p, rest, guard);
    }
    let [op, key, rest @ ..] = args else {
        return Err(error(1, "BAD_ARGS"));
    };
    let kind = Kind::auxiliary(key)?;
    let t = Target::new(p, kind).map_err(write_error)?;
    let old = t.load().map_err(write_error)?;
    if old.bytes.contains(&0) || std::str::from_utf8(&old.bytes).is_err() {
        return Err(error(5, "WRITE"));
    }
    if *op == "stamp" && rest.is_empty() {
        return Ok(format!("{}\n", old.token));
    }
    let [expected, intent @ ..] = rest else {
        return Err(error(1, "BAD_ARGS"));
    };
    if kind != Kind::Sleep && !intent.is_empty() {
        return Err(error(1, "BAD_ARGS"));
    }
    if *expected != old.token {
        return Err(error(8, "STALE"));
    }
    match *op {
        "put" => {
            let mut body = Vec::new();
            input
                .take(t.limit as u64 + 1)
                .read_to_end(&mut body)
                .map_err(write_error)?;
            if body.len() > t.limit || body.contains(&0) || std::str::from_utf8(&body).is_err() {
                return Err(error(5, "WRITE"));
            }
            let valid = match kind {
                Kind::Rules => crate::threads::inspect(p, &body).is_some(),
                Kind::Profile => crate::threads::profile_inspect(&body).is_some(),
                Kind::Fas => sf_fas::valid_exclusions(std::str::from_utf8(&body).unwrap_or_default()),
                Kind::Sleep => sleep_change(&old, &body, intent),
                Kind::Config | Kind::Modes | Kind::Games | Kind::Categories | Kind::AiSmart | Kind::AiCap => false,
            };
            if !valid {
                return Err(error(5, "WRITE"));
            }
            t.publish(&old, Some(&body), guard)?;
        }
        "remove" if kind == Kind::Profile => t.publish(&old, None, guard)?,
        _ => return Err(error(1, "BAD_ARGS")),
    }
    Ok(String::new())
}

pub(crate) fn run(p: &Paths, args: &[OsString]) -> i32 {
    let result = args
        .iter()
        .map(|s| s.to_str())
        .collect::<Option<Vec<_>>>()
        .ok_or_else(|| error(1, "BAD_ARGS"))
        .and_then(|a| execute(p, &a, io::stdin().lock()));
    match result {
        Ok(answer) => {
            let mut output = io::stdout().lock();
            if output
                .write_all(answer.as_bytes())
                .and_then(|_| output.flush())
                .is_ok()
            {
                0
            } else {
                eprintln!("E/VERIFY");
                6
            }
        }
        Err(Error(code, why)) => {
            eprintln!("E/{why}");
            code
        }
    }
}
