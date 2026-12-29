// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0
//! Alarm capture classifier. Keep RTC and elapsed units distinct;
//! a record's package, flags and time must never come from different alarms.
use super::probes::Probe;
use std::collections::BTreeSet;

const WINDOW: u64 = 1_800_000; // milliseconds
const MAX_DELTA: u64 = 315_360_000_000;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum Alarm {
    #[default]
    Unknown,
    Soon,
    Ordinary,
    Reminder,
    Future,
    Clear,
}
impl Alarm {
    pub(super) fn label(self) -> &'static str {
        match self {
            Self::Unknown => "unknown",
            Self::Soon => "soon",
            Self::Ordinary => "ordinary",
            Self::Reminder => "reminder",
            Self::Future => "future",
            Self::Clear => "clear",
        }
    }
}
pub(super) fn valid(sec: u64) -> bool {
    (1_577_836_800..2_147_400_000).contains(&sec)
}
fn stamp(raw: &str) -> Option<u64> {
    if !raw.bytes().all(|c| c.is_ascii_digit()) {
        return None;
    }
    let ms = raw.parse::<u64>().ok()?
        * match raw.len() {
            10 => 1000,
            13 => 1,
            _ => return None,
        };
    (1_577_836_800_000..2_147_483_648_000)
        .contains(&ms)
        .then_some(ms)
}
fn duration(raw: &str) -> Option<u64> {
    let mut s = raw.strip_prefix('+')?;
    let mut ms = 0;
    let mut prev = u64::MAX;
    while !s.is_empty() {
        let n = s.find(|c: char| !c.is_ascii_digit())?;
        let (head, tail) = s.split_at(n);
        let (unit, factor) = [
            ("ms", 1),
            ("d", 86_400_000),
            ("h", 3_600_000),
            ("m", 60_000),
            ("s", 1000),
        ]
        .into_iter()
        .find(|(u, _)| tail.starts_with(u))?;
        if n + unit.len() > 10 || factor >= prev {
            return None;
        }
        prev = factor;
        ms += head.parse::<u64>().ok()? * factor;
        if ms > MAX_DELTA {
            return None;
        }
        s = &tail[unit.len()..];
    }
    (prev != u64::MAX).then_some(ms)
}
fn field<'a>(s: &'a str, key: &str) -> Option<&'a str> {
    let (_, tail) = s.split_once(key)?;
    if !tail.starts_with([' ', ':', '=']) {
        return None;
    }
    tail.trim_start_matches([' ', ':', '='])
        .split([' ', '\t', ',', '}'])
        .next()
}
fn any(s: &str, terms: &[&str]) -> bool {
    terms.iter().any(|t| s.contains(t))
}

#[derive(Default)]
struct Evidence {
    known: bool,
    soon: bool,
    future: bool,
    reminder: bool,
    elapsed: u64,
    rtc: bool,
}
impl Evidence {
    fn clock(&mut self, row: &str, now: u64) -> Option<()> {
        let mut s = row.trim_start_matches([' ', ':', '=', ',', '{', '}']);
        if let Some(user) = s.strip_prefix('[') {
            let (uid, rest) = user.split_once(']')?;
            uid.parse::<u32>().ok()?;
            s = rest.trim_start_matches([' ', ':', '=']);
        }
        for prefix in ["for user", "userid", "user", "u"] {
            if let Some(rest) = s.strip_prefix(prefix) {
                let rest = rest.trim_start_matches([' ', ':', '=']);
                let n = rest.find(|c: char| !c.is_ascii_digit())?;
                rest[..n].parse::<u32>().ok()?;
                s = rest[n..].trim_start_matches([' ', ':', '=', ',']);
                break;
            }
        }
        if let Some((uid, rest)) = s.split_once([':', '=']) {
            if uid.len() < 9 && uid.trim().parse::<u32>().is_ok() {
                s = rest.trim_start();
            }
        }
        if s.starts_with("pendingsend") {
            if field(s, "pendingsend")? != "false" {
                return None;
            }
            s = s.split_once("false")?.1.trim_start_matches([' ', ',']);
        }
        for prefixes in [
            &["mnextalarmclock", "nextalarmclock"][..],
            &["alarmclockinfo"],
            &[
                "mtriggertimemillis",
                "triggertimemillis",
                "mtriggertime",
                "triggertime",
                "trigger",
                "time",
            ],
        ] {
            if let Some(rest) = prefixes.iter().find_map(|p| s.strip_prefix(p)) {
                s = rest.trim_start_matches([' ', ':', '=', '{']);
            }
        }
        self.known = true;
        if matches!(s.trim_end_matches(['}', ' ']), "none" | "null" | "(none)") {
            return Some(());
        }
        let t = stamp(s.split([' ', ',', '}', '=']).next()?)?;
        let delta = t.checked_sub(now)?;
        if delta <= WINDOW {
            self.soon = true;
        } else {
            self.future = true;
        }
        Some(())
    }
    fn row(&mut self, s: &str, now: u64) -> Option<()> {
        let mut start = 0;
        for (i, _) in s.match_indices(',') {
            let next = s[i + 1..].trim_start();
            let uid = next
                .split_once('=')
                .is_some_and(|(uid, _)| uid.trim().parse::<u32>().is_ok());
            if uid || next.starts_with("user") {
                self.clock(&s[start..i], now)?;
                start = i + 1;
            }
        }
        self.clock(&s[start..], now)
    }
    fn finish(&mut self, record: &mut String, now: u64) {
        let raw = std::mem::take(record);
        if raw.is_empty() {
            return;
        }
        let mut s = raw
            .replace("alarmclock=null", "")
            .replace("alarmclock=false", "");
        let flags = field(&s, "flags")
            .and_then(|v| match v.strip_prefix("0x") {
                Some(x) => u32::from_str_radix(x, 16).ok(),
                None => v.parse().ok(),
            })
            .unwrap_or(0);
        let wake = flags & 2 != 0
            || s.starts_with("next wake from idle:")
            || s.contains("alarm clock: triggertime=");
        let mut allow = wake || flags & 12 != 0 || s.contains("alarmclockinfo{");
        if let Some(time) = field(&s, "triggertime").or_else(|| field(&s, "triggertimemillis")) {
            // AOSP's local date is not an epoch. Only origWhen supplies its time.
            if !(time.len() == 10 && time.as_bytes()[4] == b'-' && time.as_bytes()[7] == b'-') {
                if stamp(time).is_none_or(|t| t <= now + WINDOW) {
                    self.soon = true;
                    return;
                }
                self.future = true;
                allow = true;
            }
        }
        if !wake && s.starts_with("elapsed") && s.contains("_wakeup ")
            && ["android","coloros"].iter().any(|vendor| ["calendarprovider2","taskprovider"].iter().any(|provider|
                s.split_ascii_whitespace().any(|tag| tag.trim_end_matches('}')==format!("tag=*walarm*:com.{vendor}.providers.calendar.intent.{provider}"))))
            && field(&s,"window")==Some("+4h30m0s0ms") && field(&s,"repeatinterval")==Some("21600000")
            && !any(&s,&["alarmclock","deskclock","alert","remind","notify","notification","alarm_fired","闹钟","提醒"]) {return;}
        let typ = field(&s, "type");
        if s.starts_with("rtc ") && !matches!(typ, Some("0" | "2" | "3")) {
            for prefix in ["tag=*alarm*:", "action=", "action: "] {
                s=s.replace(&format!("{prefix}com.google.android.gms.reminders.notification.action_refresh_time_reminders"),"");
            }
        }
        let clock_pkg = s.split([' ', '/', '}', ':', ',']).any(|p| {
            p.strip_prefix("com.")
                .and_then(|p| p.split_once('.'))
                .is_some_and(|(vendor, name)| {
                    matches!(
                        vendor,
                        "android" | "miui" | "xiaomi" | "vivo" | "bbk" | "oplus" | "coloros"
                    ) && matches!(name, "alarm" | "clock")
                })
        });
        let strong = wake
            || clock_pkg
            || any(
                &s,
                &[
                    "alarmclock",
                    "deskclock",
                    "bbkclock",
                    "clockpackage",
                    "reminder",
                    "alarmalert",
                    "alarm_alert",
                    "alarm_fired",
                    "闹钟",
                    "提醒",
                ],
            )
            || ["event", "event_", "event.", "event "]
                .iter()
                .any(|prefix| {
                    ["alert", "notify"]
                        .iter()
                        .any(|suffix| s.contains(&format!("{prefix}{suffix}")))
                });
        if !strong {
            if !any(
                &s,
                &[
                    "calendar",
                    "todo",
                    "ticktick",
                    "com.google.android.apps.tasks",
                    "待办",
                ],
            ) {
                return;
            }
            if any(
                &s,
                &[
                    "calendarsync",
                    "syncadapter",
                    ".sync",
                    "_sync",
                    ":sync",
                    "cleanup",
                    "maintenance",
                    "widgetupdate",
                    "refreshwidget",
                    "jobscheduler",
                ],
            ) && !any(&s, &["alert", "remind", "notify", "notification"])
            {
                return;
            }
        }
        let delta = field(&s, "origwhen").and_then(|v| {
            if s.starts_with("elapsed") || matches!(field(&s, "type"), Some("2" | "3")) {
                if self.elapsed == 0 || v.len() > 13 {
                    return None;
                }
                v.parse::<u64>().ok()?.checked_sub(self.elapsed)
            } else if s.starts_with("rtc") || matches!(field(&s, "type"), Some("0" | "1")) {
                stamp(v)?.checked_sub(now)
            } else {
                None
            }
        });
        if delta.is_some_and(|d| d > WINDOW && d <= MAX_DELTA) {
            if allow {
                self.future = true;
            } else {
                self.reminder = true;
            }
        } else {
            self.soon = true;
        }
    }
}

#[derive(Default)]
struct Pending<'a> {
    expected: Option<usize>,
    records: usize,
    flags: usize,
    need: Option<&'a str>,
    malformed: bool,
    closed: bool,
    no_blocked: bool,
    complete: bool,
    ordinary: bool,
}
impl<'a> Pending<'a> {
    fn header(&mut self, s: &'a str) -> Option<()> {
        let (kind, rest) = s.split_once(" #")?;
        let typ = match kind {
            "rtc_wakeup" => 0,
            "rtc" => 1,
            "elapsed_wakeup" | "elapsed_realtime_wakeup" => 2,
            "elapsed" | "elapsed_realtime" => 3,
            _ => return None,
        };
        let (index, rest) = rest.split_once(':')?;
        let (details, tail) = rest.trim_start().strip_prefix("alarm{")?.split_once('}')?;
        self.records += 1;
        self.need = Some(kind);
        let mut fields = details
            .split_ascii_whitespace()
            .skip_while(|v| *v != "type");
        if self.closed
            || index.parse::<usize>().ok()? != self.records
            || fields.next()? != "type"
            || fields.next()?.parse::<i32>().ok()? != typ
            || fields.next()? != "origwhen"
            || fields.next()?.parse::<u64>().is_err()
            || fields.next()? != "whenelapsed"
            || fields.next()?.parse::<u64>().is_err()
            || fields.next()?.is_empty()
            || !(tail.is_empty() || tail.starts_with(" uid "))
        {
            return None;
        }
        Some(())
    }
    fn flag(&mut self, s: &str) -> Option<()> {
        let kind = self.need.take()?;
        let value = field(s, "flags")?.strip_prefix("0x")?;
        u32::from_str_radix(value, 16).ok()?;
        if s.starts_with(&format!("type={kind} ")) && s.contains(" origwhen=") {
            self.flags += 1;
            Some(())
        } else {
            None
        }
    }
}

fn scan(raw: &str, now: u64) -> Option<Alarm> {
    let text = raw.to_ascii_lowercase();
    let mut ev = Evidence::default();
    let mut pending = Pending::default();
    let mut record = String::new();
    let mut users = BTreeSet::new();
    let (mut user_store, mut user_header, mut user_count, mut no_store) =
        (false, false, None, false);
    let (mut clock, mut rows, mut history, mut blocked, mut uid_tail) =
        (false, false, false, false, false);
    for s in text.lines().map(str::trim).filter(|s| !s.is_empty()) {
        if s.starts_with("nowrtc") {
            // Android may append '=YYYY-MM-DD hh:mm:ss.SSS' after the epoch.
            // Only this field allows the extra separator, never alarm times.
            let epoch = field(s, "nowrtc")?.split('=').next()?;
            if ev.rtc || stamp(epoch)?.abs_diff(now) > 10_000 {
                return None;
            }
            ev.rtc = true;
        }
        if let Some(v) = field(s, "nowelapsed") {
            ev.elapsed = v.parse().ok()?;
        }
        if user_count.is_some_and(|n| users.len() < n) {
            let (id, time) = s.strip_prefix("userid:")?.split_once(',')?;
            if !users.insert(id.trim().parse::<u32>().ok()?) {
                return None;
            }
            let delta = duration(time.trim_start().strip_prefix("userstarttime: ")?.trim())?;
            if delta <= WINDOW {
                ev.soon = true;
            } else {
                ev.future = true;
            }
            continue;
        }
        if s == "scheduled user wakeups:" {
            if user_store {
                return None;
            }
            user_store = true;
            user_header = true;
            continue;
        }
        if user_header {
            if s.starts_with("user wakeup store file path:") {
                continue;
            }
            let (n, label) = s.split_once(' ')?;
            if !matches!(label, "user wakeups scheduled:" | "user wakeup scheduled:") {
                return None;
            }
            user_count = Some(n.parse::<usize>().ok()?);
            user_header = false;
            continue;
        }
        if pending.expected.is_some() && s == "lazyalarmstore stats:" {
            ev.finish(&mut record, now);
            pending.closed = true;
            continue;
        }
        if s == "pending user blocked background alarms:" {
            blocked = true;
            continue;
        }
        if blocked {
            blocked = false;
            pending.no_blocked = s == "none";
            pending.malformed |= !pending.no_blocked;
        }
        if s.starts_with("pending alarms per uid:")
            && s.ends_with(']')
            && s.contains('[')
            && pending.closed
            && pending.no_blocked
        {
            uid_tail = true;
            continue;
        }
        if uid_tail {
            no_store = s == "app alarm history:" && !user_store;
            uid_tail = false;
        }
        if s == "alarm stats:" {
            pending.complete = true;
        }
        if let Some(n) = s
            .strip_suffix(" pending alarms:")
            .or_else(|| s.strip_suffix(" pending alarm:"))
        {
            if pending.expected.is_some() {
                return None;
            }
            pending.expected = Some(n.trim().parse().ok()?);
            pending.ordinary = clock && !rows;
            ev.finish(&mut record, now);
            history = false;
            clock = false;
            continue;
        }
        if let Some(row) = [
            "mnextalarmclockforuser",
            "nextalarmclockforuser",
            "next alarm clock information",
            "nextalarmclockinformation",
            "mnextalarmclock",
            "nextalarmclock",
            "next alarm clock",
        ]
        .iter()
        .find_map(|k| {
            s.strip_prefix(k)
                .filter(|r| r.starts_with([' ', ':', '=', '[']))
        }) {
            if clock && !rows {
                return None;
            }
            ev.finish(&mut record, now);
            clock = true;
            let row = row.trim_start_matches([' ', ':', '=']);
            rows = !row.is_empty();
            if rows {
                ev.row(row, now)?;
            }
            continue;
        }
        if clock {
            if [
                "pending ",
                "batch ",
                "alarm stats",
                "top alarms",
                "last ",
                "next ",
            ]
            .iter()
            .any(|k| s.starts_with(k))
                || s.contains("alarm{")
            {
                if !rows {
                    return None;
                }
                clock = false;
            } else {
                ev.row(s, now)?;
                rows = true;
                continue;
            }
        }
        if s.starts_with("top alarms:")
            || s.starts_with("alarm stats")
            || s.ends_with("alarm history:")
            || (s.ends_with("alarms:")
                && ["past-", "past ", "last ", "recent "]
                    .iter()
                    .any(|k| s.starts_with(k)))
        {
            ev.finish(&mut record, now);
            history = true;
            continue;
        }
        if s.starts_with("next wake from idle:") {
            ev.finish(&mut record, now);
            history = false;
            if !matches!(s.split_once(':')?.1.trim(), "none" | "null") {
                record.push_str(s);
            }
            continue;
        }
        if s.starts_with("pending alarm") {
            history = false;
        }
        if history {
            continue;
        }
        if s.contains("alarm{")
            || ((s.starts_with("rtc") || s.starts_with("elapsed")) && s.contains(" #"))
        {
            ev.finish(&mut record, now);
            record.push_str(s);
            if pending.expected.is_some() && pending.header(s).is_none() {
                pending.malformed = true;
            }
        } else if s.starts_with("batch ") || s.starts_with("pending ") {
            ev.finish(&mut record, now);
        } else if !record.is_empty() {
            if pending.expected.is_some()
                && !pending.closed
                && s.starts_with("type=")
                && pending.flag(s).is_none()
            {
                pending.malformed = true;
            }
            record.push(' ');
            record.push_str(s);
        } else if s.starts_with("alarmclock") && !s.ends_with("null") && !s.ends_with("false") {
            ev.soon = true;
        }
    }
    ev.finish(&mut record, now);
    if (clock && !rows)
        || user_header
        || user_count.is_some_and(|n| n != users.len())
        || pending.expected.is_some_and(|n| n != pending.records)
    {
        return None;
    }
    if ev.soon {
        return Some(Alarm::Soon);
    }
    let proof = ev.rtc
        && ev.elapsed > 0
        && pending.records > 0
        && pending.flags == pending.records
        && !pending.malformed
        && pending.closed
        && pending.no_blocked
        && pending.complete;
    if pending.expected.is_some()
        && (!proof || (pending.ordinary && user_count.is_none() && !no_store))
    {
        return (pending.ordinary && ev.rtc).then_some(Alarm::Ordinary);
    }
    if !ev.known && !pending.ordinary {
        return None;
    }
    if ev.reminder {
        Some(Alarm::Reminder)
    } else if ev.future {
        Some(Alarm::Future)
    } else if ev.known || (pending.ordinary && proof && (user_count == Some(0) || no_store)) {
        Some(Alarm::Clear)
    } else {
        None
    }
}

pub(super) fn classify(input: Probe<'_>, start: u64, end: u64, previous: u64) -> Alarm {
    if !valid(start) || !valid(end) || start < previous || !(start..=start + 10).contains(&end) {
        return Alarm::Unknown;
    }
    input
        .text()
        .and_then(|s| scan(s, start * 1000))
        .unwrap_or_default()
}
