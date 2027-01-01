// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0
use sf_foreground::Observer;
use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};

const PANEL: &str = "sys/class/backlight/panel0-backlight/brightness";
const POWER: &str = "dev/soc_freqcap/dumpsys_power";

struct Fixture(PathBuf);
impl Fixture {
    fn new() -> Self {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let serial = NEXT.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!("sf-idle-cost-{}-{serial}", std::process::id()));
        fs::create_dir(&path).unwrap();
        Self(fs::canonicalize(path).unwrap())
    }
    fn write(&self, file: &str, text: &str) {
        let path = self.0.join(file);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    }
    fn remove(&self, file: &str) { fs::remove_file(self.0.join(file)).unwrap(); }
}
impl Drop for Fixture {
    fn drop(&mut self) { let _ = fs::remove_dir_all(&self.0); }
}

// Dedicated test process: no other test increments the global RPC totals.
#[test]
fn idle_dark_hint_is_veto_only_and_next_full_sample_revalidates_power() {
    let f=Fixture::new(); let mut o=Observer::default();
    // No verified state, relative path or another root can never offer it.
    assert!(!o.idle_dark_hint(&f.0));
    assert!(!o.idle_dark_hint(std::path::Path::new("relative")));
    assert!(!o.idle_dark_hint(&Fixture::new().0));
    f.write(PANEL,"0"); f.write(POWER,"mWakefulness=Asleep\nmDeviceIdleMode=true");
    let empty=Fixture::new();
    let mut unknown=Observer::default();
    empty.write(PANEL,"0");
    assert_eq!(unknown.sample(&empty.0,1,false).screen_on,None);
    assert!(!unknown.idle_dark_hint(&empty.0),"unverified dark is not a hint");
    let base=sf_foreground::query_costs();
    assert_eq!(o.sample(&f.0,10,false).screen_on,Some(false));
    let dark=sf_foreground::query_costs();
    assert!(dark[2].0>base[2].0 && dark[0].0==base[0].0,"dark sample owns one power read");
    // The hint only re-reads the selected fast panel: no RPC and no state change.
    assert!(o.idle_dark_hint(&f.0));
    assert_eq!(sf_foreground::query_costs(),dark,"idle hint must not issue RPC");
    // A lit, missing or changed panel vetoes immediately without any RPC.
    f.write(PANEL,"77");
    assert!(!o.idle_dark_hint(&f.0));
    assert_eq!(sf_foreground::query_costs(),dark);
    f.remove(PANEL);
    assert!(!o.idle_dark_hint(&f.0));
    f.write(PANEL,"0");
    assert!(o.idle_dark_hint(&f.0));
    // The next full sample still does its strict power verification even
    // before the old due period; the hint cannot suppress or renew it.
    let strict=o.patrol(&f.0,100,false,false,|_|false);
    assert_eq!(strict.screen_on,Some(false));
    let after_strict=sf_foreground::query_costs();
    assert!(after_strict[2].0>dark[2].0,"full sample must revalidate power");
    assert!(o.idle_dark_hint(&f.0));
    // A later positive power observation wins over the previous dark hint.
    f.write(POWER,"mWakefulness=Awake");
    assert_eq!(o.patrol(&f.0,200,false,false,|_|false).screen_on,Some(true));
    assert!(sf_foreground::query_costs()[2].0>after_strict[2].0);
    assert!(!o.idle_dark_hint(&f.0));
}
