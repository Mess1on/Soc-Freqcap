// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0
//! Bounded Android queries. No RPC runs on the frequency owner's thread.
use super::{
    alarm::{self, Alarm},
    model::*,
    probes::{self, Deep, Media, PanelHistory, Probe, Screen, Supply},
    records::{self, Board, Config, Snapshot},
};
use crate::{current_owner, lifecycle, read_small, service::elapsed_ms, stamp, Paths};
use std::{
    cell::{Cell, RefCell},
    fs,
    io::{self, Read},
    os::fd::AsRawFd,
    path::Path,
    process::{Command, Stdio},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

pub(super) fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}
pub(super) fn uptime() -> u64 {
    elapsed_ms().max(0) as u64 / 1000
}
pub(super) fn text(path: &Path, max: usize) -> Option<String> {
    String::from_utf8(read_small(path, max).ok()?)
        .ok()
        .filter(|s| !s.contains('\0'))
}
pub(super) fn boot(p: &Paths) -> Option<String> {
    let v = text(&p.root.join("proc/sys/kernel/random/boot_id"), 64)?;
    let id = v.trim();
    (id.len() == 36
        && id.bytes().enumerate().all(|(i, b)| {
            if matches!(i, 8 | 13 | 18 | 23) {
                b == b'-'
            } else {
                b.is_ascii_hexdigit()
            }
        }))
    .then(|| id.to_owned())
}
pub(super) fn config(p: &Paths) -> Option<(Config, u64)> {
    let file = p.data.join("dsleep.conf");
    let id = stamp(&file);
    let raw = text(&file, 65536)?;
    (id != 0 && id == stamp(&file)).then(|| (Config::parse(&raw), id))
}
pub(super) fn blocked(p: &Paths) -> bool {
    lifecycle::blocked(p)
        || lifecycle::paused(p)
        || lifecycle::stopping()
        || p.data.join(".reset.pending").symlink_metadata().is_ok()
        || ["NoActive", "noactive"].iter().any(|n| {
            p.module
                .parent()
                .is_none_or(|d| d.join(n).try_exists().unwrap_or(true))
        })
}

const MAX: usize = 4 * 1024 * 1024;
#[derive(Debug)]
enum Capture {
    Data(String),
    Timeout,
    Truncated,
    Unsupported,
}
impl Capture {
    fn probe(&self) -> Probe<'_> {
        match self {
            Self::Data(s) => Probe::Complete(s),
            Self::Truncated => Probe::Truncated,
            _ => Probe::Timeout,
        }
    }
    fn ok(&self) -> bool {
        self.probe().text().is_some()
    }
}
fn decode(b: Vec<u8>) -> io::Result<String> {
    if b.len() > MAX || b.contains(&0) {
        return Err(io::ErrorKind::InvalidData.into());
    }
    String::from_utf8(b).map_err(|_| io::ErrorKind::InvalidData.into())
}
// Timeout applies to the service process, not just the first byte. Do not
// accept an incomplete stream even if it began with a plausible answer.
fn call(p: &Paths, tool: &str, args: &[&str]) -> Capture {
    if p.root != Path::new("/") || cfg!(test) {
        return Capture::Timeout;
    }
    let secs = if args == ["alarm"] || args == ["deviceidle", "whitelist"] {
        3
    } else {
        2
    };
    let mut c = Command::new("/system/bin/timeout");
    c.arg(secs.to_string())
        .arg(format!("/system/bin/{tool}"))
        .args(args)
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .stdout(Stdio::piped());
    let Ok(mut child) = c.spawn() else {
        return Capture::Timeout;
    };
    let limit = Instant::now() + Duration::from_secs(secs + 1);
    let result = (|| -> io::Result<Capture> {
        let mut pipe = child.stdout.take().ok_or(io::ErrorKind::BrokenPipe)?;
        let fd = pipe.as_raw_fd();
        // SAFETY: the owned pipe remains open throughout the read and poll.
        if unsafe { libc::fcntl(fd, libc::F_SETFL, libc::O_NONBLOCK) } < 0 {
            return Err(io::Error::last_os_error());
        }
        let mut buf = Vec::with_capacity(8192);
        let mut block = [0u8; 16384];
        let mut eof = false;
        while Instant::now() < limit {
            if eof {
                if let Some(status) = child.try_wait()? {
                    let s = decode(buf)?;
                    if s.contains("Unknown command") || s.starts_with("not found") {
                        return Ok(Capture::Unsupported);
                    }
                    return Ok(if status.success() {
                        Capture::Data(s)
                    } else {
                        Capture::Timeout
                    });
                }
            } else {
                match pipe.read(&mut block) {
                    Ok(0) => {
                        eof = true;
                        continue;
                    }
                    Ok(n) if buf.len() + n <= MAX => {
                        buf.extend_from_slice(&block[..n]);
                        continue;
                    }
                    Ok(_) => return Err(io::ErrorKind::InvalidData.into()),
                    Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                    Err(e) if e.kind() == io::ErrorKind::WouldBlock => (),
                    Err(e) => return Err(e),
                }
            }
            let mut item = libc::pollfd {
                fd: if eof { -1 } else { fd },
                events: libc::POLLIN,
                revents: 0,
            };
            // SAFETY: one valid writable pollfd; negative fd only waits for exit.
            unsafe {
                libc::poll(&mut item, 1, if eof { 2 } else { 40 });
            }
        }
        Err(io::ErrorKind::TimedOut.into())
    })();
    result.unwrap_or_else(|e| {
        // Drop our pipe; the timeout supervisor still owns the service deadline.
        let _ = std::thread::Builder::new().spawn(move || {
            let _ = child.wait();
        });
        if e.kind() == io::ErrorKind::TimedOut {
            Capture::Timeout
        } else {
            Capture::Truncated
        }
    })
}
fn dump(p: &Paths, service: &str) -> Capture {
    call(p, "dumpsys", &[service])
}
fn device(p: &Paths, src: Source, args: &[&str]) -> Capture {
    let mut argv = vec!["deviceidle"];
    argv.extend_from_slice(args);
    call(p, if src == Source::Cmd { "cmd" } else { "dumpsys" }, &argv)
}
const SOURCES: [Source; 2] = [Source::Cmd, Source::Dumpsys];
fn force_state(p: &Paths) -> Option<bool> {
    SOURCES
        .into_iter()
        .find_map(|src| probes::idle(&[(device(p, src, &["get", "force"]).probe(), false)]).1)
        .or_else(|| probes::idle(&[(dump(p, "deviceidle").probe(), true)]).1)
}
fn readback(p: &Paths) -> Readback {
    let mut r = Readback {
        deep: None,
        force: None,
    };
    for src in SOURCES {
        if r.force.is_none() {
            r.force = probes::idle(&[(device(p, src, &["get", "force"]).probe(), false)]).1;
        }
        if r.deep.is_none() {
            r.deep = probes::idle(&[(device(p, src, &["get", "deep"]).probe(), false)]).0;
        }
        if r.force.is_some() && r.deep.is_some() {
            return r;
        }
    }
    let (deep, force) = probes::idle(&[(dump(p, "deviceidle").probe(), true)]);
    Readback {
        deep: r.deep.or(deep),
        force: r.force.or(force),
    }
}
fn enabled(p: &Paths) -> [Option<bool>; 2] {
    let mut out = [None; 2];
    for (i, src) in SOURCES.into_iter().enumerate() {
        out[i] = match device(p, src, &["enabled", "deep"])
            .probe()
            .text()
            .map(str::trim)
        {
            Some("1" | "true") => Some(true),
            Some("0" | "false") => Some(false),
            _ => continue,
        };
        break;
    }
    out
}
fn node(f: &Path) -> String {
    text(f, 128).unwrap_or_default().trim().into()
}
fn power(p: &Paths) -> Option<bool> {
    let rows: Vec<_> = fs::read_dir(p.root.join("sys/class/power_supply"))
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| {
            let d = e.path();
            (
                e.file_name().to_string_lossy().into_owned(),
                node(&d.join("type")),
                node(&d.join("online")),
                node(&d.join("status")),
            )
        })
        .collect();
    let supplies: Vec<_> = rows
        .iter()
        .map(|(name, kind, online, status)| Supply {
            name,
            kind,
            online,
            status,
        })
        .collect();
    probes::charging(&supplies, &[]).or_else(|| {
        ["battery", "power"]
            .into_iter()
            .find_map(|s| probes::charging(&[], &[dump(p, s).probe()]))
    })
}
fn panel(p: &Paths) -> Option<Screen> {
    let blank = node(&p.root.join("sys/class/graphics/fb0/blank"));
    let values: Vec<_> = fs::read_dir(p.root.join("sys/class/backlight"))
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| node(&e.path().join("brightness")))
        .collect();
    probes::panel(
        &blank,
        &values.iter().map(String::as_str).collect::<Vec<_>>(),
    )
}
fn game(p: &Paths) -> Option<bool> {
    let raw = text(&p.status(), 8191)?;
    if !raw.ends_with('\n') {
        return None;
    }
    let pid = current_owner(p)?;
    let mut owners = raw.lines().filter_map(|l| l.strip_prefix("pid="));
    if owners.next()?.parse::<i32>().ok()? != pid || owners.next().is_some() {
        return None;
    }
    // During quiet-night patrol the last off-screen frame can legitimately
    // be older than 30 s. Only trust it with a live, independently renewed
    // heartbeat and an explicit off-screen observation from the same owner.
    let mut stamps = raw.lines().filter_map(|l| l.strip_prefix("snapshot_ms="));
    let at = stamps.next()?.parse::<i64>().ok()?;
    let now = crate::mono_ms();
    let beat = text(&p.runtime.join("heartbeat"), 32)?
        .trim()
        .parse::<i64>()
        .ok()?;
    if stamps.next().is_some()
        || at <= 0
        || beat <= 0
        || !(0..=90).contains(&(now / 1000 - beat))
        || !(0..=1_815_000).contains(&now.saturating_sub(at))
    {
        return None;
    }
    if now - at > 30_000 && !raw.lines().any(|l| l == "screen=off") {
        return None;
    }
    probes::game(Probe::Complete(&raw))
}
fn sms(p: &Paths) -> Option<String> {
    for (tool, args) in [
        ("cmd", ["role", "get-role-holders", "android.app.role.SMS"]),
        ("settings", ["get", "secure", "sms_default_application"]),
    ] {
        if let Some(s) = call(p, tool, &args)
            .probe()
            .text()
            .and_then(|s| s.lines().next())
            .filter(|s| records::package(s) && s.contains('.'))
        {
            return Some(s.into());
        }
    }
    let packages = call(p, "pm", &["list", "packages"]);
    let installed = packages.probe().text()?;
    [
        "com.hihonor.mms",
        "com.huawei.mms",
        "com.android.mms",
        "com.google.android.apps.messaging",
        "com.samsung.android.messaging",
        "com.oplus.mms",
        "com.coloros.mms",
        "com.miui.mms",
        "com.vivo.mms",
    ]
    .into_iter()
    .find(|pkg| {
        installed
            .lines()
            .any(|l| l.strip_prefix("package:") == Some(*pkg))
    })
    .map(str::to_owned)
}
const UNKNOWN: Readback = Readback {
    deep: None,
    force: None,
};
const NO_GUARD: Guard = Guard {
    screen: None,
    charging: None,
    game: None,
};
const NO_ATTEMPT: Attempt = Attempt {
    at: 0,
    guard: NO_GUARD,
    permitted: false,
    before: UNKNOWN,
    reply: Reply::Failure,
    observed: UNKNOWN,
};

pub(super) struct Android<'a> {
    pub p: &'a Paths,
    pub id: Identity<'a>,
    pub generation: u64,
    pub history: &'a RefCell<PanelHistory>,
    pub fresh: Cell<bool>,
    pub checked: u64,
}
impl Android<'_> {
    fn permitted(&self) -> bool {
        let p = self.p;
        !blocked(p)
            && current_owner(p).is_some()
            && self.generation != 0
            && stamp(&p.data.join("dsleep.conf")) == self.generation
            && super::identity(p, self.id.pid, self.id.start)
            && boot(p).as_deref() == Some(self.id.boot)
    }
    pub(super) fn still_dark(&self) -> bool {
        matches!(self.screen(false), Some(Screen::Dark | Screen::Busy))
            && power(self.p) == Some(false)
            && self.permitted()
    }
    fn screen(&self, verify: bool) -> Option<Screen> {
        let t = now();
        let n = panel(self.p);
        let mut history = self.history.borrow_mut();
        let fresh = self.fresh.get();
        let system = if history.needs_system(t, n, verify, fresh) {
            self.fresh.set(true);
            ["power", "display"]
                .into_iter()
                .find_map(|s| probes::screen(dump(self.p, s).probe()))
        } else {
            None
        };
        history.observe(t, n, system, verify, fresh)
    }
    fn guard(&self, verify: bool) -> Guard {
        let charging = power(self.p);
        let screen = if charging == Some(false) {
            self.screen(verify)
        } else {
            None
        };
        let game = if matches!(screen, Some(Screen::Dark | Screen::Busy)) {
            game(self.p)
        } else {
            None
        };
        Guard {
            charging,
            screen,
            game,
        }
    }
    pub fn frame<'a>(
        &'a self,
        m: &Model,
        cfg: &'a Config,
        event: Event,
        fifo: bool,
        sms_pkg: &'a mut Option<String>,
    ) -> Frame<'a> {
        let p = self.p;
        let t = self.checked;
        let mut f = Frame {
            live: Some(self),
            now: t,
            end: t,
            event,
            worker: self.id,
            config: cfg,
            paused: blocked(p),
            no_active: false,
            alarm: Alarm::Unknown,
            guard: NO_GUARD,
            verify: NO_GUARD,
            after: NO_GUARD,
            first: UNKNOWN,
            last: UNKNOWN,
            enabled: [None; 2],
            attempts: [NO_ATTEMPT; 2],
            release: [[None; 3]; 2],
            media: Media::default(),
            sharing: None,
            white: None,
            white_after: None,
            sms: None,
            counters: Board::default(),
            fail_snapshot: None,
            fail_idle: false,
            fifo,
        };
        if matches!(event, Event::Stop | Event::Exit)
            || f.paused
            || !cfg.enabled
            || m.pending
            || !alarm::valid(t)
        {
            return f;
        }
        f.guard = self.guard(m.owned());
        let dark = matches!(f.guard.screen, Some(Screen::Dark | Screen::Busy));
        let due = dark && m.alarm_due(t) && (m.active || f.guard.game == Some(false));
        if due || ((!m.active || dark) && m.counters_due(t, f.guard.charging)) {
            let a = dump(p, "alarm");
            if due {
                f.alarm = alarm::classify(a.probe(), t, now(), m.checked);
            }
            f.counters = Board::collect(a.probe());
        }
        if !dark || (due && matches!(f.alarm, Alarm::Soon | Alarm::Unknown)) {
            return f;
        }
        let enter = due && !m.active;
        let white = enter || m.white_due(cfg, t);
        if due && m.active && matches!(f.alarm, Alarm::Future | Alarm::Clear) {
            f.first = readback(p);
        }
        let verify = f.first.force.is_some()
            && (m.owned() || f.first.force == Some(false))
            && !matches!(f.first.deep, None | Some(Deep::Active | Deep::Maintenance))
            && (f.first.deep == Some(Deep::Idle) || t >= m.next);
        if white || verify {
            let sessions = dump(p, "media_session");
            let audio = dump(p, "audio");
            f.media = probes::media(sessions.probe(), audio.probe());
        }
        if white {
            f.white = self.whitelist();
        }
        if enter {
            *sms_pkg = sms(p);
            f.sms = sms_pkg.as_deref();
        }
        if verify && f.media.playing == Some(false) && f.guard.game == Some(false) {
            f.sharing = probes::sharing(
                dump(p, "tethering").probe(),
                dump(p, "media_projection").probe(),
            );
            if f.sharing == Some(false) {
                f.verify = self.guard(true);
                if f.first.deep != Some(Deep::Idle) && f.first.force == Some(false) {
                    f.enabled = enabled(p);
                }
            }
        }
        f.end = now();
        f
    }
}
impl Effects for Android<'_> {
    fn counters(&self) -> Board {
        Board::collect(dump(self.p, "alarm").probe())
    }
    fn persist(&self, s: &str) -> bool {
        let file = self.p.data.join("ds_snap.conf");
        s.len() <= 262144
            && lifecycle::write_atomic(&self.p.data, "ds_snap.conf", s.as_bytes()).is_ok()
            && crate::open_read(&self.p.data)
                .and_then(|d| d.sync_all())
                .is_ok()
            && text(&file, 262144).as_deref() == Some(s)
    }
    fn clear(&self) {
        let _ = fs::remove_file(self.p.data.join("run/ds_idle"));
    }
    fn release(&self, owner: &str) -> bool {
        let Some(id) = boot(self.p) else { return false };
        if owner != id {
            return true;
        }
        let Some(raw) = text(&self.p.data.join("ds_snap.conf"), 262144) else {
            return false;
        };
        if Snapshot::parse(Probe::Complete(&raw))
            .and_then(|s| s.owner)
            .as_deref()
            != Some(owner)
        {
            return false;
        }
        let mut state = force_state(self.p);
        for src in SOURCES {
            if state != Some(true) {
                break;
            }
            device(self.p, src, &["unforce"]);
            state = force_state(self.p);
        }
        state == Some(false)
    }
    fn preflight(&self, _src: Source, before: Readback, checked: u64) -> bool {
        if before.force != Some(false) || before != readback(self.p) {
            return false;
        }
        let g = self.guard(true);
        g.screen == Some(Screen::Dark)
            && g.charging == Some(false)
            && g.game == Some(false)
            && self.permitted()
            && (checked..=checked + 15).contains(&now())
    }
    fn force(&self, src: Source) -> (Reply, Readback) {
        if force_state(self.p) != Some(false)
            || !self.permitted()
            || !(self.checked..=self.checked + 15).contains(&now())
            || !matches!(
                self.guard(true),
                Guard {
                    screen: Some(Screen::Dark),
                    charging: Some(false),
                    game: Some(false)
                }
            )
        {
            return (Reply::NotSent, UNKNOWN);
        }
        let r = device(self.p, src, &["force-idle", "deep"]);
        let reply = if matches!(r, Capture::Unsupported) {
            Reply::Unsupported
        } else if r.ok() {
            Reply::Success
        } else {
            Reply::Failure
        };
        (reply, readback(self.p))
    }
    fn final_sample(&self, requested: bool) -> (Guard, Readback, u64, u64) {
        if requested {
            self.fresh.set(false);
        }
        let last = readback(self.p);
        let g = self.guard(true);
        (g, last, now(), uptime())
    }
    fn publish(&self, lease: &str) -> bool {
        self.permitted()
            && (self.checked..=self.checked + 15).contains(&now())
            && lifecycle::write_atomic(&self.p.data.join("run"), "ds_idle", lease.as_bytes())
                .is_ok()
    }
    fn change_white(&self, pkg: &str, add: bool) -> bool {
        if !records::package(pkg) || !pkg.contains('.') {
            return false;
        }
        if add && (!self.permitted() || panel(self.p) == Some(Screen::Lit)) {
            return false;
        }
        if !add {
            let Some((cfg, _)) = config(self.p) else {
                return false;
            };
            if cfg.white.iter().any(|s| s == pkg) {
                return true;
            }
        }
        let item = format!("{}{pkg}", if add { '+' } else { '-' });
        for src in [Source::Dumpsys, Source::Cmd] {
            device(self.p, src, &["whitelist", &item]);
        }
        add || self
            .whitelist()
            .is_some_and(|items| !items.iter().any(|s| s == pkg))
    }
    fn whitelist(&self) -> Option<Vec<String>> {
        let reply = device(self.p, Source::Dumpsys, &["whitelist"]);
        let names = records::whitelist(reply.probe())?;
        (!names.is_empty()).then_some(names)
    }
    fn constants(&self, old: &str) -> bool {
        if old == "@none" {
            call(
                self.p,
                "settings",
                &["delete", "global", "device_idle_constants"],
            )
            .ok()
        } else if old.is_empty() || old.starts_with('-') || old.contains(char::is_control) {
            false
        } else {
            call(
                self.p,
                "settings",
                &["put", "global", "device_idle_constants", old],
            )
            .ok()
        }
    }
}

pub(super) fn check(p: &Paths) -> io::Result<()> {
    let t = now();
    let a = dump(p, "alarm");
    let result = alarm::classify(a.probe(), t, now(), 0);
    let r = readback(p);
    let media = probes::media(dump(p, "media_session").probe(), dump(p, "audio").probe());
    let sharing = probes::sharing(
        dump(p, "tethering").probe(),
        dump(p, "media_projection").probe(),
    );
    println!("alarm={} deep={:?} force={:?} power={:?} panel={:?} screen={:?} game={:?} media={:?} sharing={:?}",result.label(),r.deep,r.force,power(p),panel(p),probes::screen(dump(p,"power").probe()),game(p),media.playing,sharing);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn incomplete_or_oversized_rpc_never_supplies_permission() {
        assert!(decode(vec![b'x'; MAX + 1]).is_err());
        assert!(decode(b"IDLE\0".to_vec()).is_err());
        assert!(decode(vec![255]).is_err());
        for r in [Capture::Timeout, Capture::Truncated, Capture::Unsupported] {
            assert_eq!(probes::idle(&[(r.probe(), false)]), (None, None));
            assert_eq!(
                alarm::classify(r.probe(), 1800000000, 1800000000, 0),
                Alarm::Unknown
            );
        }
    }
}
