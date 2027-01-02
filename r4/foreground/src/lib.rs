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
use std::cell::Cell;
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
        Self { package: Some(pick.package), source: pick.source.into(), confirmed, screen_on, overlay: pick.overlay }
    }
}

/// A fresh, strict, cancellable check for a short user-authorized experiment.
/// No fallback, no focus caching and no foreground identity returned to callers.
pub struct FocusFence { prior:Snapshot, uid:u32 }
impl FocusFence {
    pub fn acquire(path:&Path,name:&str,protected:impl Fn(&str)->bool,keep:impl Fn()->bool)->Option<Self>{
        let root=Root::new(path).ok()?;
        let prior=Snapshot::read(&root,true);
        if prior.hint.as_ref().is_some_and(|h| !h.verified || h.package!=name) || !keep(){return None;}
        let uid=window::one_visible(&root,name,&keep)?;
        if !prior.top.passive_only(&root,name,uid,&protected) || !prior.unchanged(&root,true) || !keep(){return None;}
        Some(Self{prior,uid})
    }
    pub fn stable(&self,path:&Path)->bool{Root::new(path).is_ok_and(|root|self.prior.unchanged(&root,true))}
    pub fn same_window(&self,path:&Path,name:&str,keep:impl Fn()->bool)->bool{
        let Ok(root)=Root::new(path) else{return false;};
        window::one_visible(&root,name,keep)==Some(self.uid) && self.prior.unchanged(&root,true)
    }
}

#[derive(Default)]
pub struct Observer {
    root: Option<(u64, u64)>,
    previous: Option<Snapshot>,
    last_ms: Option<i64>,
    screen: Screen,
    failed_at: Option<i64>,
    mixed_failure: Option<i64>,
    ignore_acc: bool,
    paths: [u64; 5],
    passive:Option<(u32,String)>,
    repeat:bool,
    // Set only by `idle_dark_hint`; consumed by the next full observe so its
    // power evidence is always re-verified strictly even before the old due
    // period. Never grants anything and never survives invalidation.
    revalidate_power: Cell<bool>,
}
impl Observer {
    /// Window probe causes, not permissions. No names, no per-sample history.
    /// Order: forced, game, conflicting hint, mixed/incomplete, launcher.
    pub fn window_causes(&self)->[u64;5]{self.paths}
    pub fn invalidate(&mut self) {
        self.screen.invalidate(); self.previous = None; self.last_ms = None; self.failed_at = None; self.mixed_failure=None;
        self.revalidate_power.set(false); self.passive=None;
    }
    pub fn set_acc(&mut self, enabled: bool) {
        if self.ignore_acc == enabled { self.ignore_acc = !enabled; self.invalidate(); }
    }
    pub fn stable_lit(&self, root:&Path) -> bool {
        self.previous.as_ref().is_some_and(|s|s.top.clean().is_some() && (s.hint.is_none() || s.agreed().is_some()))
            && self.screen.stable_lit() && !self.changed(root)
    }
    /// No package is returned, and this cannot be used to authorize a write.
    pub fn unchanged_window_group(&self,root:&Path,app:&str,game:impl Fn(&str)->bool)->bool {
        self.previous.as_ref().is_some_and(|s|s.top.only_window_hint(app,&game)
            && s.hint.as_ref().is_none_or(|h|h.verified && h.package==app))
            && self.screen.stable_lit() && !self.changed(root)
    }
    /// A failed probe, game, launcher, competing main process, overlay,
    /// PID substitution or ambiguous identity restores the normal deadline.
    /// Never returns a package and never authorizes an action.
    pub fn checkpoint_lit(&self,root:&Path,app:&str,now:i64,protected:impl Fn(&str)->bool)->bool {
        if !self.screen.pace_lit(now){return false;}
        let Some(s)=self.previous.as_ref().filter(|s|s.hint.is_none()) else{return false;};
        if s.top.checkpoint(app,&protected){return !self.changed(root);}
        let Some((uid,name))=self.passive.as_ref().filter(|_|self.repeat) else{return false;};
        if name!=app{return false;}
        if !self.last_ms.is_some_and(|t|(0..=580).contains(&now.saturating_sub(t))){return false;}
        let Ok(dir)=Root::new(root) else{return false;};
        self.root==Some(dir.id) && s.top.passive_only(&dir,app,*uid,&protected)
            && !self.screen.changed(&dir) && s.unchanged(&dir,!self.ignore_acc)
    }
    /// The clean group must refer to the *same* package as the last decision.
    pub fn stable_package(&self, root:&Path, app:&str)->bool {
        self.previous.as_ref().and_then(|s|s.top.clean())==Some(app) && self.stable_lit(root)
    }
    pub fn changed(&self, root: &Path) -> bool { self.recheck(root).is_err() }

    /// Ok means the old frame still agrees. An error always revokes focus;
    /// the only reusable display fact on error is a verified positive signal.
    pub fn recheck(&self, root: &Path) -> Result<(),Option<bool>> {
        let root=Root::new(root).map_err(|_|None)?;
        if self.root!=Some(root.id) || self.screen.changed(&root){return Err(None);}
        if self.screen.on==Some(false){return Ok(());}
        if !self.previous.as_ref().is_some_and(|s|s.unchanged(&root,!self.ignore_acc)) {
            return Err(self.screen.on.filter(|lit|*lit && !self.screen.changed(&root)));
        }
        Ok(())
    }
    /// A pre-existing hint enables a revocation watch, not a new grant.
    pub fn has_hint(&self)->bool { self.previous.as_ref().is_some_and(|p|p.hint.is_some()) }
    pub fn deep_idle(&self) -> bool { self.screen.deep_idle() }
    /// Veto-only light check for a caller that is already in a normal,
    /// trusted-dark phase with no control active and nothing to restore.
    /// True means only: the same root, the last verified dark state and the
    /// previously selected fast panel still agree and the panel still reads
    /// dark. Any uncertainty or positive wake signal returns false. It never
    /// issues a window or power RPC, never returns a package or authorizes a
    /// write/off-screen cap. Returning true only marks the *next* full
    /// `observe` (`sample`/`patrol`) to force its strict power verification
    /// even if the old due period has not elapsed. Keep separate
    /// screen/charging/media and deep-sleep lease checks; do not use it while
    /// a lease is active.
    pub fn idle_dark_hint(&self, root: &Path) -> bool {
        let Ok(root) = Root::new(root) else { return false };
        let ok = self.root == Some(root.id) && self.screen.trusted_dark(&root);
        if ok { self.revalidate_power.set(true); }
        ok
    }
    /// An off-screen limit requires both a reliable fast wake signal and the
    /// independent system power observation, never a zero node alone.
    pub fn dark_panel(&self, root: &Path) -> Option<DarkPanel> {
        let root = Root::new(root).ok()?;
        if !self.deep_idle() || self.root != Some(root.id) { return None; }
        self.screen.dark_panel(&root)
    }
    pub fn still_dark(&mut self, root: &Path, now: i64) -> bool {
        let Ok(root) = Root::new(root) else { return false };
        self.root == Some(root.id) && self.screen.still_dark(&root, now)
    }
    pub fn sample(&mut self, root: &Path, now_ms: i64, force: bool) -> Focus {
        self.sample_with_game(root, now_ms, force, |_| false)
    }
    pub fn sample_with_game(&mut self, root: &Path, now_ms: i64, force: bool, game: impl Fn(&str) -> bool) -> Focus {
        self.observe(root,now_ms,force,force,game,|_|false)
    }
    /// Recheck window identity without forcing two independent system RPCs.
    /// Untrusted/transitioning panels keep the previous strict power cadence.
    pub fn patrol(&mut self,root:&Path,now_ms:i64,held:bool,verify_idle:bool,game:impl Fn(&str)->bool)->Focus {
        let power=verify_idle || (held && !self.screen.stable_lit());
        self.observe(root,now_ms,held||verify_idle,power,game,|_|false)
    }
    /// A clean group with a per-app overlay would need a strict read again
    /// after the sensors. Request the strict observation from the outset;
    /// a contradictory focus revokes the clean hint, never grants it.
    pub fn patrol_strict(&mut self,root:&Path,now:i64,held:bool,verify:bool,game:impl Fn(&str)->bool,strict:impl Fn(&str)->bool)->Focus{
        let power=verify || (held && !self.screen.stable_lit());
        self.observe(root,now,held||verify,power,game,strict)
    }
    /// Only an already released game may reuse a positive power result for
    /// less than a second. Always requery the window. A possible game exit
    /// requires a second full power + window pair before any daily decision.
    pub fn released_game(&mut self,root:&Path,now:i64,game:impl Fn(&str)->bool)->Focus {
        let recent=self.screen.recent_awake(now);
        let f=self.observe(root,now,true,!recent,&game,|_|false);
        if !recent || f.screen_on==Some(false) || (f.confirmed && !f.overlay
            && f.screen_on==Some(true) && f.source=="window" && f.package.as_deref().is_some_and(&game)) {return f;}
        if f.confirmed && f.screen_on==Some(true) && f.package.is_some() {
            return self.observe(root,now,true,true,game,|_|false);
        }
        f
    }
    fn observe(&mut self,root:&Path,now_ms:i64,force:bool,force_power:bool,game:impl Fn(&str)->bool,strict:impl Fn(&str)->bool)->Focus {
        let prior=self.passive.take();
        let previous_at=self.last_ms;
        self.repeat=false;
        let Ok(root) = Root::new(root) else { self.invalidate(); return Focus::missing(None, false); };
        if self.root != Some(root.id) { self.screen = Screen::default(); self.root = Some(root.id); self.invalidate(); }
        if self.last_ms.is_some_and(|at| now_ms < at) { self.invalidate(); }
        if force { self.previous=None; self.failed_at=None; }
        self.last_ms = Some(now_ms);
        let hinted = self.revalidate_power.replace(false);
        let lit = self.screen.sample(&root, now_ms, force_power || hinted);
        if lit == Some(false) {
            self.previous=None; self.failed_at=None; self.mixed_failure=None;
            return Focus::missing(lit,false);
        }
        let before = Snapshot::read(&root, !self.ignore_acc);
        let same=self.previous.as_ref()==Some(&before);
        if !same {self.failed_at=None;}
        let clean = before.top.clean();
        let direct = before.agreed();
        let game_seen = before.top.contains_game(&game);
        let needs_direct=clean.is_some_and(&strict);
        let slow = force || needs_direct || (direct.is_none() && (before.hint.is_some() || game_seen || clean.is_none() || clean.is_some_and(package::home)));
        if slow && (before.top.mixed || before.top.candidate().is_none()) && lit.is_none() && !force && !game_seen && !needs_direct {
            self.previous=None; self.failed_at=None; self.mixed_failure=None;
            return Focus::missing(None,false);
        }
        let can_back_off = !force && !game_seen && before.hint.is_none();
        // No cached app: only an unsuccessful, neither forced nor game-related
        // pair of lookups may suppress another attempt. Take, never renew.
        let failed=self.mixed_failure.take();
        if slow && can_back_off && !needs_direct && before.top.mixed
            && self.previous.as_ref()==Some(&before) && self.screen.stable_lit()
            && failed.is_some_and(|at| (1..600).contains(&now_ms.saturating_sub(at))) {
            return Focus::missing(lit,true);
        }
        if slow && can_back_off && self.failed_at.is_some_and(|t| (0..8_000).contains(&now_ms.saturating_sub(t))) { return Focus::missing(lit, before.top.mixed); }
        if slow {
            let index=if force || needs_direct {0} else if game_seen {1} else if before.hint.is_some(){2}
                else if clean.is_none(){3} else {4};
            self.paths[index]=self.paths[index].saturating_add(1);
        }
        let mut verified=None;
        let (window, overlay) = if slow { window::probe(&root, &game, needs_direct,&mut verified) } else { (None, false) };
        let unchanged = before.unchanged(&root, !self.ignore_acc);
        if self.screen.changed(&root) { self.invalidate(); return Focus::missing(None,false); }
        if !unchanged {
            self.previous=None;self.failed_at=None;
            return Focus::missing(lit.filter(|x|*x),false);
        }
        self.previous = Some(before); self.failed_at = None;
        let Some(before)=self.previous.as_ref() else {return Focus::missing(lit,true);};
        let clean=before.top.clean();let direct=before.agreed();
        if needs_direct && window.as_ref().is_none_or(|p| p.source!="window" || p.overlay || clean!=Some(&p.package)) {
            self.previous=None;return Focus::missing(lit,true);
        }
        if let Some(pick) = window {
            if !force && !needs_direct && lit==Some(true) && !game_seen && !strict(&pick.package) {
                self.repeat=verified.is_some_and(|uid|prior.as_ref().is_some_and(|(old,name)|*old==uid && name==&pick.package)) && same
                    && previous_at.is_some_and(|at|(1..=1200).contains(&now_ms.saturating_sub(at)));
                self.passive=verified.map(|uid|(uid,pick.package.clone()));
            }
            return Focus::found(pick, lit, true);
        }
        if overlay { return Focus::missing(lit, true); }
        if let Some(p) = direct.filter(|_| !force) { return Focus::found(Pick::new(p, "acc", false), lit, true); }
        if let Some(p) = clean {
            if before.hint.as_ref().is_some_and(|h| h.package != p) { return Focus::missing(lit, false); }
            return Focus::found(Pick::new(p, "top", false), lit, !slow);
        }
        if before.top.mixed {
            if can_back_off && self.screen.stable_lit() { self.mixed_failure=Some(now_ms); }
            return Focus::missing(lit, true);
        }
        if let Some(h) = &before.hint {
            if h.verified && before.top.empty() { return Focus::found(Pick::new(&h.package, "acc", false), lit, false); }
        } else if let Some(p) = before.top.candidate().filter(|p| !game(p)) {
            return Focus::found(Pick::new(p, "top", false), lit, false);
        } else if can_back_off { self.failed_at = Some(now_ms); }
        Focus::missing(lit, false)
    }
}

pub use screen::DarkPanel;

/// Stage-B cost totals for the out-of-process foreground queries, in the
/// fixed order `[Window, Input, Power, other (camera AppOps)]`. Each entry is
/// `(calls, failures including timeouts, elapsed milliseconds)` accumulated
/// over the lifetime of this process. It only reports what the existing query
/// paths already did: no extra command, file, log, thread, wakeup or network,
/// no package name, a single monotonic clock read per query, and 12 counters
/// (96 bytes) of fixed memory. A call is one guarded query attempt, including
/// attempts refused before spawning; failures never exceed calls. Reading it
/// does not reset or consume anything, and it never feeds a decision.
pub fn query_costs() -> [(u64, u64, u64); 4] { query::costs() }
