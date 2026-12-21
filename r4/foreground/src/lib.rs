// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0
//! Read-only Android observations. Pass `/` only in production on Android.
//! Any other absolute root is an isolated fixture: service replies are plain
//! `dev/soc_freqcap/dumpsys_{window,input,power}` files inside it, never programs.
//! `now_ms` is monotonic. Only fg_acc expiry uses Unix wall time.
//!
//! No background tasks or persistent fds. Call `changed` during interruptible
//! waits (e.g. 250 ms on / 3 s off) and sample on change or periodic timeout.
//! Pass force=true while holding a game, for manual refresh, or for strict AI
//! focus verification. Only source `window` denotes direct current focus.
mod package;
mod query;
mod root;
mod screen;
mod camera;
pub use camera::Scan;
mod top;
mod window;

use root::Root;
use screen::Screen;
use std::path::Path;
use top::Snapshot;
use window::Pick;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Focus {
    pub package: Option<String>,
    pub source: String,
    /// Current evidence, not a replayed name. The caller still owns game
    /// membership, exit grace, screen and all policy decisions.
    pub confirmed: bool,
    pub screen_on: Option<bool>,
    pub overlay: bool,
}

impl Focus {
    fn missing(screen_on: Option<bool>, overlay: bool) -> Self {
        Self { source: "sys".into(), screen_on, overlay, ..Self::default() }
    }

    fn found(pick: Pick, screen_on: Option<bool>, confirmed: bool) -> Self {
        Self { package: Some(pick.package), source: pick.source.into(), confirmed,
            screen_on, overlay: pick.overlay }
    }
}

#[derive(Default)]
pub struct Observer {
    root: Option<(u64, u64)>,
    previous: Option<Snapshot>,
    last_ms: Option<i64>,
    screen: Screen,
    failed_at: Option<i64>,
    ignore_acc: bool,
}

impl Observer {
    /// Clear evidence and negative backoff. A repeatedly contradicted panel
    /// stays disabled across configuration reloads, but not root changes.
    pub fn invalidate(&mut self) {
        self.screen.invalidate();
        self.previous = None;
        self.last_ms = None;
        self.failed_at = None;
    }

    /// Honor FG_ACC=0 without opening the companion's push file.
    pub fn set_acc(&mut self, enabled: bool) {
        if self.ignore_acc == enabled {
            self.ignore_acc = !enabled;
            self.invalidate();
        }
    }

    /// Read only cheap signals; no service processes and no policy decision.
    pub fn changed(&self, root: &Path) -> bool {
        let Ok(root) = Root::new(root) else { return true };
        if self.root != Some(root.id) || self.screen.changed(&root) { return true; }
        if self.screen.on == Some(false) { return false; }
        self.previous.as_ref() != Some(&Snapshot::read(&root, !self.ignore_acc))
    }

    /// No foreground lookup or hardware writes. A missing or changing panel
    /// must trigger a fresh foreground sample, not authorize a sleeping cap.
    pub fn still_dark(&mut self,root:&Path,now:i64)->bool {
        let Ok(root)=Root::new(root) else {return false;};
        self.root==Some(root.id) && !self.screen.changed(&root) && self.screen.sample(&root,now,false)==Some(false)
    }

    pub fn sample(&mut self, root: &Path, now_ms: i64, force: bool) -> Focus {
        self.sample_with_game(root, now_ms, force, |_| false)
    }

    /// Optional callback for R3 game-specific *probe priority*, e.g.
    /// `observer.sample_with_game(root, now, held, |p| config.is_game(p))`.
    /// No list is read or retained. Invalidate on reload of that list.
    pub fn sample_with_game(
        &mut self, root: &Path, now_ms: i64, force: bool, game: impl Fn(&str) -> bool,
    ) -> Focus {
        let Ok(root) = Root::new(root) else {
            self.invalidate();
            return Focus::missing(None, false);
        };
        if self.root != Some(root.id) {
            self.screen = Screen::default();
            self.root = Some(root.id);
            self.invalidate();
        }
        if force || self.last_ms.is_some_and(|at| now_ms < at) { self.invalidate(); }
        self.last_ms = Some(now_ms);
        let lit = self.screen.sample(&root, now_ms, force);
        if lit == Some(false) {
            self.previous = None;
            self.failed_at = None;
            return Focus::missing(lit, false);
        }
        let before = Snapshot::read(&root, !self.ignore_acc);
        if self.previous.as_ref() != Some(&before) { self.failed_at = None; }
        let clean = before.top.clean();
        let direct = before.agreed();
        let game_seen = before.top.contains_game(&game);
        let slow = force || (direct.is_none() && (before.hint.is_some()
            || game_seen || clean.is_none() || clean.is_some_and(package::home)));
        let can_back_off = !force && !game_seen && before.hint.is_none();
        if slow && can_back_off
            && self.failed_at.is_some_and(|t| (0..8_000).contains(&now_ms.saturating_sub(t)))
        {
            return Focus::missing(lit, before.top.mixed);
        }
        let (window, overlay) = if slow { window::probe(&root, &game) } else { (None, false) };
        // Slow IPC can straddle a switch. Verify the entire group (including
        // argv[0], pid and starttime), hint kind and panel before publishing.
        let after = Snapshot::read(&root, !self.ignore_acc);
        if before != after || self.screen.changed(&root) {
            self.invalidate();
            return Focus::missing(None, false);
        }
        self.previous = Some(after);
        self.failed_at = None;
        if let Some(pick) = window { return Focus::found(pick, lit, true); }
        if overlay { return Focus::missing(lit, true); }
        if let Some(p) = direct { return Focus::found(Pick::new(p, "acc", false), lit, true); }
        if let Some(p) = clean {
            if before.hint.as_ref().is_some_and(|h| h.package != p) {
                return Focus::missing(lit, false);
            }
            // A failed forced query, or home lingering in the scheduler,
            // does not prove that a previously held game exited.
            return Focus::found(Pick::new(p, "top", false), lit, !slow);
        }
        if before.top.mixed { return Focus::missing(lit, true); }
        if let Some(h) = &before.hint {
            if h.verified && before.top.empty() {
                return Focus::found(Pick::new(&h.package, "acc", false), lit, false);
            }
        } else if let Some(p) = before.top.candidate() {
            return Focus::found(Pick::new(p, "top", false), lit, false);
        } else if can_back_off {
            self.failed_at = Some(now_ms);
        }
        Focus::missing(lit, false)
    }
}
