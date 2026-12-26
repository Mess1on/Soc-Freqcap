// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0
use super::*;
#[derive(Debug, PartialEq, Eq)]
pub(super) enum Restore {
    Done,
    Pending,
    Write,
}

pub(super) fn restore_action(before: Mask, applied: Mask, cur: Mask, live: Mask) -> Restore {
    if cur == before {
        return Restore::Done;
    }
    // Hotplug/cpuset changes can clip either our hint or a racing restore.
    if before & live != before && (cur == applied || cur == applied & live || cur == before & live)
    {
        return Restore::Pending;
    }
    if cur == applied {
        Restore::Write
    } else {
        Restore::Done
    } // external owner
}

fn valid_boot(s: &str) -> bool {
    s.len() == 36
        && s.bytes().enumerate().all(|(i, b)| match i {
            8 | 13 | 18 | 23 => b == b'-',
            _ => b.is_ascii_hexdigit(),
        })
}

fn boot_id(p: &Paths) -> io::Result<String> {
    let v = text(&p.root.join("proc/sys/kernel/random/boot_id"), 64)?;
    let s = std::str::from_utf8(&v).ok().map(str::trim).unwrap_or("");
    if valid_boot(s) {
        Ok(s.to_owned())
    } else {
        Err(err("invalid boot id"))
    }
}

impl Threads {
    pub(super) fn save(&mut self, p: &Paths) -> io::Result<()> {
        if self.owned.is_empty() {
            match fs::remove_file(p.runtime.join("affinity.saved")) {
                Ok(()) => {}
                Err(e) if e.kind() == io::ErrorKind::NotFound => {}
                Err(e) => return Err(e),
            }
            self.dirty = false;
            return Ok(());
        }
        let id = boot_id(p)?;
        let mut out = format!("v2 {id}\n");
        for r in &self.owned {
            let _ = writeln!(
                out,
                "{} {} {} {} {} {:x} {:x} {} {}",
                r.pid,
                r.tid,
                r.uid,
                r.process_start,
                r.task_start,
                r.before,
                r.applied,
                r.role.n(),
                if r.pending { "pending" } else { "active" }
            );
        }
        lifecycle::write_atomic(&p.runtime, "affinity.saved", out.as_bytes())?;
        self.dirty = false;
        Ok(())
    }
    pub(super) fn load(&mut self, p: &Paths) -> io::Result<()> {
        if self.loaded {
            return Ok(());
        }
        let raw = match text(&p.runtime.join("affinity.saved"), 49152) {
            Ok(v) => v,
            Err(e) if e.kind() == io::ErrorKind::NotFound => {
                self.loaded = true;
                return Ok(());
            }
            Err(e) => return Err(e),
        };
        if p.root != Path::new("/") || !raw.ends_with(b"\n") {
            return Err(err("unexpected affinity source"));
        }
        self.owned = decode(&raw, &boot_id(p)?)?;
        self.dirty = self.owned.is_empty();
        self.loaded = true;
        Ok(())
    }
    pub(super) fn flush_if_dirty(&mut self, p: &Paths) -> io::Result<()> {
        if self.dirty {
            self.save(p)
        } else {
            Ok(())
        }
    }
    pub(super) fn owned_index(&self, tid: i32) -> Option<usize> {
        self.owned.iter().position(|r| r.tid == tid)
    }
}

fn decode(raw: &[u8], boot: &str) -> io::Result<Vec<Owned>> {
    if !raw.ends_with(b"\n") {
        return Err(err("short affinity journal"));
    }
    let mut lines = std::str::from_utf8(raw)
        .map_err(|_| err("invalid journal"))?
        .lines();
    let Some(header) = lines.next() else {
        return Err(err("bad affinity journal"));
    };
    let mut hi = header.split_whitespace();
    let legacy = match hi.next() {
        Some("v1") => true,
        Some("v2") => false,
        _ => return Err(err("bad affinity journal")),
    };
    let saved_boot = hi
        .next()
        .filter(|id| valid_boot(id))
        .ok_or_else(|| err("bad affinity journal"))?;
    if hi.next().is_some() {
        return Err(err("bad affinity journal"));
    }
    let mut rows = Vec::new();
    for line in lines.filter(|x| !x.is_empty()) {
        let f = line.split_whitespace().collect::<Vec<_>>();
        if (legacy && f.len() != 8)
            || (!legacy && (f.len() != 9 || !matches!(f[8], "pending" | "active")))
        {
            return Err(err("bad affinity journal"));
        }
        let nums = (
            f[0].parse::<i32>(),
            f[1].parse::<i32>(),
            f[2].parse::<u32>(),
            f[3].parse::<u64>(),
            f[4].parse::<u64>(),
            Mask::from_str_radix(f[5], 16),
            Mask::from_str_radix(f[6], 16),
            f[7].parse::<usize>(),
        );
        let (Ok(pid), Ok(tid), Ok(uid), Ok(ps), Ok(ts), Ok(before), Ok(applied), Ok(rr)) = nums
        else {
            return Err(err("bad affinity journal"));
        };
        if pid <= 1
            || tid <= 1
            || (pid == tid && (rr != 4 || ps != ts))
            || !app_uid(uid)
            || ps == 0
            || ts < ps
            || !valid_mask(before)
            || !valid_mask(applied)
            || applied == before
            || applied & !before != 0
            || (rr != 4 && count(applied) < 2)
            || rr > 4
            || (legacy && rr == 4)
            || (legacy && before > u64::from(u32::MAX))
            || rows.iter().any(|r: &Owned| r.tid == tid)
        {
            return Err(err("bad affinity journal"));
        }
        let r = [
            Role::Maint,
            Role::Io,
            Role::Render,
            Role::Work,
            Role::Custom,
        ][rr];
        rows.push(Owned {
            pid,
            tid,
            uid,
            process_start: ps,
            task_start: ts,
            before,
            applied,
            role: r,
            pending: true,
        });
        if rows.len() > MAX_TASKS + MAX_CUSTOM {
            return Err(err("too many affinity rows"));
        }
    }
    let custom = rows.iter().filter(|r| r.role == Role::Custom).count();
    if custom > MAX_CUSTOM || rows.len() - custom > MAX_TASKS {
        return Err(err("affinity class overflow"));
    }
    Ok(if saved_boot == boot { rows } else { Vec::new() })
}

#[cfg(test)]
mod tests {
    use super::*;
    const BOOT: &str = "11111111-2222-3333-4444-555555555555";
    #[test]
    fn validate_generations_and_recover_as_pending() {
        let legacy = format!("v1 {BOOT}\n99 101 10000 90 91 ff 3f 1\n");
        let old = decode(legacy.as_bytes(), BOOT).unwrap();
        assert!(old[0].pending);
        assert_eq!(old[0].before, 255);
        assert!(
            decode(legacy.as_bytes(), "00000000-2222-3333-4444-555555555555")
                .unwrap()
                .is_empty()
        );
        for stage in ["active", "pending"] {
            let row = format!("99 101 10000 90 91 8000000000000003 3 2 {stage}\n");
            let raw = format!("v2 {BOOT}\n{row}");
            let rows = decode(raw.as_bytes(), BOOT).unwrap();
            assert_eq!(rows[0].before, (1 << 63) | 3);
            assert!(rows[0].pending);
            assert!(decode(format!("{raw}{row}").as_bytes(), BOOT).is_err());
            assert!(decode(raw.trim_end().as_bytes(), BOOT).is_err());
        }
        for bad in [
            "ff 1 0 active",
            "ff 3 0 x",
            "ff ff 0 pending",
            "ff 103 0 active",
            "10000000000000000 3 0 pending",
        ] {
            assert!(decode(
                format!("v2 {BOOT}\n99 101 10000 90 91 {bad}\n").as_bytes(),
                BOOT
            )
            .is_err());
        }
        let mut huge = format!("v2 {BOOT}\n");
        for t in 111..=127 {
            writeln!(huge, "99 {t} 10000 90 91 ff 3 0 pending").unwrap();
        }
        assert!(decode(huge.as_bytes(), BOOT).is_err());
    }
}
