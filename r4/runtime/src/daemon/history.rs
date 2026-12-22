// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0
//! A missing optional summary must not make the owner restore its caps.
//! No queue: losing a sample is preferable to blocking or replaying stale data.
use crate::lifecycle::{self, Owner};
use std::{io, path::Path};

#[derive(Default)]
pub(super) struct History {
    pub dropped: u64,
    retry_at: i64,
}

impl History {
    pub fn record(&mut self, owner: &Owner, dir: &Path, now: i64, body: &[u8]) -> io::Result<()> {
        if !owner.alive() { return Err(io::ErrorKind::AlreadyExists.into()); }
        let before = lifecycle::runtime_identity(dir)?;
        if now < self.retry_at {
            self.dropped = self.dropped.saturating_add(1);
            return Ok(());
        }
        if let Err(err) = lifecycle::write_atomic(dir, "fas.last", body) {
            // Never hide loss of ownership or a missing/replaced/unsafe parent.
            // The main status transaction is mandatory and independently checked.
            if !owner.alive() || lifecycle::runtime_identity(dir)? != before { return Err(err); }
            self.dropped = self.dropped.saturating_add(1);
            self.retry_at = now.saturating_add(30_000);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Paths;
    use std::fs;
    #[test]
    fn history_failure_backs_off_without_masking_critical_io() -> io::Result<()> {
        let root = std::env::temp_dir().join(format!("sf-history-{}", std::process::id()));
        let p = Paths::at(&root);
        fs::create_dir_all(p.runtime.parent().unwrap())?;
        fs::create_dir_all(p.data.parent().unwrap())?;
        let owner = Owner::acquire(&p)?;
        let history = p.runtime.join("fas.last");
        fs::create_dir(&history)?;
        let mut h = History::default();
        h.record(&owner, &p.runtime, 10, b"first")?;
        owner.publish("tick=1\n")?;
        fs::remove_dir(&history)?;
        h.record(&owner, &p.runtime, 20, b"stale")?;
        assert_eq!(h.dropped, 2);
        assert!(!history.exists());
        h.record(&owner, &p.runtime, 30_010, b"latest")?;
        assert_eq!(fs::read(&history)?, b"latest");
        fs::remove_file(p.status())?;
        fs::create_dir(p.status())?;
        assert!(owner.publish("tick=2\n").is_err());
        fs::remove_file(p.lock())?;
        assert!(h.record(&owner, &p.runtime, 30_020, b"lost").is_err());
        drop(owner);
        fs::remove_dir_all(root)
    }
}
