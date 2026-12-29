// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0
//! Deliver exit hints to the deep-sleep worker using observations R4 already
//! takes. Never issue deviceidle commands or infer permission to change caps.
use crate::Paths;
use std::fs::{self, OpenOptions};
use std::io::{self, Write};
use std::os::unix::fs::{FileTypeExt, MetadataExt, OpenOptionsExt};

#[derive(Default)]
pub(crate) struct SleepEvents {
    dark_on_battery: bool,
}

impl SleepEvents {
    pub(crate) fn observe(&mut self, p: &Paths, screen: Option<bool>, charging: bool) {
        let dark = screen == Some(false) && !charging;
        if self.dark_on_battery && !dark {
            // No reader is normal when deep sleep is disabled. Do not retry on
            // every foreground sample; the script also has a bounded fallback.
            let _ = notify(p);
        }
        self.dark_on_battery = dark;
    }
}

fn notify(p: &Paths) -> io::Result<()> {
    let dir = p.data.join("run");
    crate::lifecycle::runtime_identity(&dir)?;
    let path = dir.join("ds_event.fifo");
    let before = path.symlink_metadata()?;
    if !before.file_type().is_fifo() || before.uid() != fs::metadata(&dir)?.uid() {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    let mut fifo = OpenOptions::new()
        .write(true)
        .custom_flags(libc::O_NONBLOCK | libc::O_NOFOLLOW | libc::O_CLOEXEC)
        .open(path)?;
    let after = fifo.metadata()?;
    if !after.file_type().is_fifo() || !crate::same_object(&before, &after) {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    fifo.write_all(b"1\n")
}

// The worker runs in a separate process. Sampling in the frequency daemon
// still only emits exit hints; it never launches a blocking Android RPC.
mod alarm;
mod probes;
mod records;
mod model;
mod worker;
mod platform;
pub(crate) use worker::{command, identity};
#[cfg(test)]
mod replay;

#[cfg(test)]
mod tests {
    use super::*;
    use std::ffi::CString;
    use std::io::Read;
    use std::os::unix::fs::{symlink, PermissionsExt};

    #[test]
    fn only_dark_exit_edges_write_to_the_current_fifo() -> io::Result<()> {
        let root = std::env::temp_dir().join(format!("sf-sleep-{}-{}", std::process::id(), crate::mono_ms()));
        let p = Paths::at(&root);
        let dir = p.data.join("run");
        fs::create_dir_all(&dir)?;
        fs::set_permissions(&dir, fs::Permissions::from_mode(0o700))?;
        let path = dir.join("ds_event.fifo");
        fs::write(&path, b"untouched")?;
        assert!(notify(&p).is_err());
        assert_eq!(fs::read(&path)?, b"untouched");
        fs::remove_file(&path)?;
        symlink("missing", &path)?;
        assert!(notify(&p).is_err());
        fs::remove_file(&path)?;
        let name = CString::new(path.as_os_str().as_encoded_bytes()).unwrap();
        // SAFETY: NUL-terminated path in a private test directory.
        if unsafe { libc::mkfifo(name.as_ptr(), 0o600) } != 0 { return Err(io::Error::last_os_error()); }
        assert!(notify(&p).is_err()); // no reader: must not wait
        let mut reader = OpenOptions::new().read(true).write(true).custom_flags(libc::O_NONBLOCK).open(&path)?;
        let mut events = SleepEvents::default();
        for (screen, plug) in [(true,false), (false,false), (false,false), (true,false), (true,false), (false,false), (false,true)] {
            events.observe(&p, Some(screen), plug);
        }
        let mut bytes = [0; 16];
        let n = reader.read(&mut bytes)?;
        assert_eq!(&bytes[..n], b"1\n1\n");
        fs::remove_dir_all(root)
    }
}
