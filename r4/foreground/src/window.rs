// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0
//! Only current, anchored display records count. Focus history, freeform and
//! pinned activities do not establish that an underlying app was dismissed.
use crate::{package::{auxiliary, base, home}, query::Query, root::Root};

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Pick {
    pub package: String,
    pub source: &'static str,
    pub overlay: bool,
}

impl Pick {
    pub fn new(package: &str, source: &'static str, overlay: bool) -> Self {
        Self { package: package.into(), source, overlay }
    }
}

fn component(line: &str) -> Option<&str> {
    // Token boundaries handle Window{pkg/...}, u0, u10a123 and OEMs with
    // no user token. Do not accept a valid-looking suffix of an invalid id.
    let (prefix, activity) = line.split_once('/')?;
    let name = prefix.rsplit(|c: char| c.is_ascii_whitespace() || matches!(c, '{' | '=' | '\''))
        .next()?;
    if !activity.starts_with(|c: char| c.is_ascii_alphabetic() || c == '.' || c == '_') {
        return None;
    }
    base(name)
}

fn task(line: &str) -> Option<(&str, bool)> {
    let line = line.strip_prefix("* Task{")?.trim_end_matches('}');
    let field = |key: &str| line.split_ascii_whitespace().find_map(|s| s.strip_prefix(key));
    if field("visible=") != Some("true") || field("visibleRequested=") != Some("true") {
        return None;
    }
    let floating = match field("mode=")? {
        "freeform" | "pinned" => true,
        "fullscreen" => false,
        _ => return None,
    };
    let package = if let Some(affinity) = field("A=") {
        let (uid, app) = affinity.split_once(':')?;
        if uid.is_empty() || !uid.bytes().all(|b| b.is_ascii_digit()) { return None; }
        base(app)?
    } else {
        component(field("I=")?)?
    };
    Some((package, floating))
}

#[derive(Default)]
struct Windows {
    secondary: bool,
    other: Option<String>,
    focus: Option<String>,
    app: Option<String>,
    resumed: Option<String>,
    top: Option<String>,
    full: Option<String>,
    floats: Vec<String>,
    unknown_float: bool,
    conflict: bool,
    seen_focus: bool,
    torn_focus: bool,
    panels:u8, eligible_display:bool, visible:u8, task_uid:Option<u32>, no_delay:bool, ime_hidden:u8,
    shade: bool,
}

impl Windows {
    fn line(&mut self, s: &str) {
        if let Some(id) = s.strip_prefix("Display: mDisplayId=").or_else(|| s.strip_prefix("Display #")) {
            self.panels=self.panels.saturating_add(1);
            self.eligible_display=id.split([' ',':',',']).next()==Some("0");
            self.secondary = id.split([' ', ':', ',']).next() != Some("0");
            return;
        }
        if self.secondary {
            if s.starts_with("mCurrentFocus=") && self.other.is_none() {
                self.other = component(s).map(str::to_owned);
            }
            return;
        }
        for (key,bit) in [("mIsImeShowing=",1),("mImeShowing=",2)] {
            if let Some(raw)=s.strip_prefix(key) {
                self.no_delay |= self.ime_hidden&bit!=0 || raw.split_ascii_whitespace().next()!=Some("false");
                self.ime_hidden |= bit;
                return;
            }
        }
        if s.starts_with("* Task{") && !(s.contains(" visible=false ") && s.contains(" visibleRequested=false ")
            && !s.contains("visible=true") && !s.contains("visibleRequested=true")) {
            self.visible=self.visible.saturating_add(1);
            for key in ["visible=","visibleRequested=","mode="] {
                if s.split_ascii_whitespace().filter(|part|part.starts_with(key)).count()!=1 {self.no_delay=true;}
            }
            self.no_delay |= !matches!(task(s),Some((_,false)));
            let mut ids=s.trim_end_matches('}').split_ascii_whitespace().filter_map(|v|v.strip_prefix("A="));
            self.task_uid=ids.next().and_then(|t|t.split_once(':')).and_then(|(u,_)|u.parse().ok());
            self.no_delay |= ids.next().is_some();
        }
        if let Some((name, floating)) = task(s) {
            if floating {
                if self.floats.len() < 8 { self.floats.push(name.to_owned()); }
                else { self.unknown_float = true; }
            } else if let Some(first) = &self.full {
                self.conflict |= first != name;
            } else {
                self.full = Some(name.into());
            }
            return;
        }
        let slot = if s.starts_with("mCurrentFocus=") {
            if self.seen_focus && component(s)!=self.focus.as_deref(){self.torn_focus=true;}
            self.seen_focus=true;
            self.shade |= s.contains("NotificationShade") || s.contains("StatusBar") || s.contains("InputMethod");
            &mut self.focus
        } else if s.starts_with("mFocusedApp=") {
            &mut self.app
        } else if s.starts_with("mResumedActivity:") || s.starts_with("mResumedActivity=")
            || s.starts_with("topResumedActivity=") || s.starts_with("topResumedActivity:")
        {
            &mut self.resumed
        } else if s.starts_with("mTopFullscreenOpaqueWindowState=") {
            &mut self.top
        } else {
            return;
        };
        let candidate = component(s);
        self.no_delay |= candidate.is_none() || !s.contains(" u0 ") || slot.is_some();
        if let Some(first) = slot.as_deref() {
            self.conflict |= candidate != Some(first);
        } else {
            *slot = candidate.map(str::to_owned);
        }
    }

    // Never a pick. Only delays an optional second probe on unanimous output.
    fn passive_uid(&self,name:&str)->Option<u32>{
        if self.ime_hidden!=3 || self.panels!=1 || !self.eligible_display || self.visible!=1 || self.no_delay
            || self.torn_focus || self.conflict || self.shade || self.unknown_float
            || !self.floats.is_empty() || self.other.is_some() || self.resumed.as_deref().is_some_and(|p|p!=name)
            || [self.focus.as_deref(),self.app.as_deref(),self.top.as_deref(),self.full.as_deref()].iter().any(|v|*v!=Some(name)){return None;}
        self.task_uid.filter(|u|(10000..20000).contains(u))
    }
    fn floating(&self, p: &str) -> bool {
        self.unknown_float || self.floats.iter().any(|f| f == p)
    }

    fn overlay(&self) -> bool {
        self.shade || self.focus.as_deref().is_some_and(|p| auxiliary(p) || self.floating(p))
    }

    // A monitor may be auxiliary in the cpuset. Only a complete WM snapshot
    // can prove that it owns a fullscreen task rather than a monitor overlay.
    fn monitor_window(&self, game: &impl Fn(&str) -> bool) -> Option<Pick> {
        const SCENE: &str = "com.omarea.vtools";
        let app = self.app.as_deref();
        let top = self.top.as_deref();
        let full = self.full.as_deref();
        let scene = Some(SCENE);
        if let Some(p) = full.or(top).filter(|p| !auxiliary(p) && game(p)) {
            return Some(Pick::new(p, "visible", true));
        }
        // A secondary-display game previously took precedence over the monitor.
        if app == scene && top == scene {
            if let Some(p) = self.other.as_deref().filter(|p| !auxiliary(p) && game(p)) {
                return Some(Pick::new(p, "visible", true));
            }
        }
        if self.shade || self.unknown_float || self.conflict { return None; }
        if full == scene && app == scene && top == scene && !self.floating(SCENE)
            && self.resumed.as_deref().is_none_or(|p| p == SCENE)
        {
            return Some(Pick::new(SCENE, "window", false));
        }
        // Under a floating monitor, existing fullscreen evidence belongs to
        // the app underneath. This is not direct focus for AI or game exit.
        if let Some(p) = full.filter(|p| !auxiliary(p) && !self.floating(p)) {
            if top == full && (app == full || self.resumed.as_deref() == full
                || (self.floating(SCENE) && app == scene))
            {
                return Some(Pick::new(p, "underlay", true));
            }
        }
        None
    }

    fn pick(&self, game: &impl Fn(&str) -> bool) -> Option<Pick> {
        if self.torn_focus {return None;}
        let focus = self.focus.as_deref();
        if focus == Some("com.omarea.vtools") { return self.monitor_window(game); }
        let app = self.app.as_deref();
        let overlay = self.overlay();
        let top = self.top.as_deref().filter(|p| !auxiliary(p));
        let visible = self.full.as_deref().or(top).filter(|p| !auxiliary(p));
        if let Some(p) = focus.filter(|p| home(p)) {
            return Some(Pick::new(p, "window", false));
        }
        if self.full.is_none() && app.is_none() && self.resumed.is_none() {
            if let Some(p) = top.filter(|p| game(p)) {
                return Some(Pick::new(p, "visible", overlay || focus.is_some_and(|f| f != p)));
            }
        }
        if let Some(p) = focus.filter(|_| !overlay) {
            return Some(Pick::new(p, "window", false));
        }
        if let Some(p) = visible.filter(|p| game(p)) {
            return Some(Pick::new(p, "visible", overlay));
        }
        if let Some(p) = app.filter(|p| home(p) && visible.is_none()) {
            return Some(Pick::new(p, "visible", overlay));
        }
        if let Some(p) = self.resumed.as_deref().filter(|p| !auxiliary(p) && !self.floating(p)) {
            return Some(Pick::new(p, "resumed", overlay));
        }
        if let Some(p) = visible { return Some(Pick::new(p, "visible", overlay)); }
        None
    }
}

#[derive(Default)]
struct Input {
    section: bool,
    primary_seen: bool,
    done: bool,
    overlay: bool,
    pick: Option<Pick>,
}

impl Input {
    fn line(&mut self, s: &str) {
        if self.done { return; }
        if !self.section {
            self.section = s == "FocusedWindows:";
            return;
        }
        if !s.starts_with("displayId=") { self.done = true; return; }
        let Some(rest) = s.strip_prefix("displayId=0,") else { return };
        // A second conflicting display-0 record invalidates the whole
        // fallback. Never promote an overlay, empty title or broken row.
        let previous=self.primary_seen;
        self.primary_seen=true;
        if previous { self.overlay=true; self.pick=None; return; }
        let Some(title) = rest.trim_start().strip_prefix("name='")
            .or_else(|| rest.split_once(" name='").map(|(_, value)| value))
        else { return };
        let Some((name, _)) = title.split_once('\'') else { return };
        let Some(pkg) = component(name) else { return };
        self.overlay = auxiliary(pkg);
        if !self.overlay { self.pick = Some(Pick::new(pkg, "input", false)); }
    }
}

pub(crate) fn one_visible(root:&Root,name:&str,keep:impl Fn()->bool)->Option<u32>{
    let mut windows=Windows::default();
    if !Query::TrialWindow.guarded(root,|line|windows.line(line),&keep) || !keep(){return None;}
    windows.passive_uid(name)
}

pub(crate) fn probe(root: &Root, game: &impl Fn(&str) -> bool, direct_only: bool, passive:&mut Option<u32>) -> (Option<Pick>, bool) {
    *passive=None;
    let mut windows = Windows::default();
    if Query::Window.run(root, |line| windows.line(line)) {
        if let Some(pick) = windows.pick(game) {
            if !direct_only && !pick.overlay && pick.source=="window" && !game(&pick.package) {
                *passive=windows.passive_uid(&pick.package);
            }
            let overlay = pick.overlay;
            return (Some(pick), overlay);
        }
        // Do not convert a floating window into a confirmed exit via input.
        if windows.torn_focus || windows.overlay() { return (None, true); }
    }
    // A strict per-app decision must come from WM. Input cannot satisfy it.
    if direct_only { return (None, false); }
    let mut input = Input::default();
    if Query::Input.run(root, |line| input.line(line)) {
        return (input.pick, input.overlay);
    }
    (None, false)
}

#[cfg(test)]
mod tests {
    use super::*;
    fn parse(s: &str) -> Option<Pick> {
        let mut window = Windows::default();
        for line in s.lines() { window.line(line.trim()); }
        window.pick(&|p| p == "com.test.game")
    }
    #[test]
    fn default_display_and_fresh_records() {
        let s = "Display: mDisplayId=0\nmCurrentFocus=Window{1 u10a123 com.real.chat:ui/.Main}\nmFocusedApp=ActivityRecord{a u0 com.test.game/.Old}\nDisplay #1:\nmCurrentFocus=Window{1 u0 com.test.game/.Mirror}";
        assert_eq!(parse(s), Some(Pick::new("com.real.chat", "window", false)));
        assert_eq!(parse("mCurrentFocus=Window{com.real.app/.Main}").unwrap().package, "com.real.app");
        assert!(parse("mFocusedApp=ActivityRecord{a u0 com.test.game/.Old}").is_none());
        assert!(parse("mCurrentFocus=Window{1 u0 bad-com.real.app/.Main}").is_none());
        assert!(parse("Display #2:\nmCurrentFocus=Window{1 u0 com.test.game/.Mirror}").is_none());
        assert_eq!(parse("mResumedActivity: ActivityRecord{u0 com.test.chat/.Main}").unwrap().source, "resumed");
    }
    #[test]
    fn freeform_and_ime_preserve_visible_game_but_not_stale_focus() {
        let task = "* Task{b #11 A=123:com.test.game visible=true visibleRequested=true mode=fullscreen}";
        for app in ["com.android.incallui", "com.tencent.wetype", "com.vendor.gameassist", "com.chat.app"] {
            let s = format!("mCurrentFocus=Window{{f u0 {app}/.Float}}\n* Task{{a A=45:com.chat.app visible=true visibleRequested=true mode=freeform}}\n{task}");
            assert_eq!(parse(&s), Some(Pick::new("com.test.game", "visible", true)));
            assert!(parse(&s.replace("mode=fullscreen", "mode=pinned")).is_none());
        }
        let home = format!("mCurrentFocus=Window{{u0 com.miui.home/.Home}}\n{task}");
        assert_eq!(parse(&home), Some(Pick::new("com.miui.home", "window", false)));
        let shade = format!("mCurrentFocus=Window{{u0 NotificationShade}}\nmFocusedApp=ActivityRecord{{u0 com.android.launcher/.Home}}\n{task}");
        assert_eq!(parse(&shade).unwrap().package, "com.test.game");
        assert_eq!(parse(&shade.replace("visible=true", "visible=false")).unwrap().package, "com.android.launcher");
    }
    #[test]
    fn scene_requires_visible_fullscreen_agreement() {
        let s = "Display: mDisplayId=0\nmCurrentFocus=Window{a u0 com.omarea.vtools/.Main}\nmFocusedApp=ActivityRecord{b u0 com.omarea.vtools/.Main t42}\n* Task{c #42 A=10399:com.omarea.vtools visible=true visibleRequested=true mode=fullscreen}\nmTopFullscreenOpaqueWindowState=Window{a u0 com.omarea.vtools/.Main}";
        assert_eq!(parse(s), Some(Pick::new("com.omarea.vtools", "window", false)));
        for bad in [
            s.replace("visibleRequested=true", "visibleRequested=false"),
            s.replace("visible=true", "visible=false"),
            s.replace("mode=fullscreen", "mode=pinned"),
            s.replace("mode=fullscreen", "mode=freeform"),
            s.replace("mFocusedApp=", "mPriorApp="),
            s.replace("mTopFullscreenOpaqueWindowState=", "mOldWindow="),
            s.replace("mDisplayId=0", "mDisplayId=2"),
            format!("{s}\nmCurrentFocus=Window{{a u0 NotificationShade}}"),
            format!("{s}\n* Task{{d A=20:com.chat.other visible=true visibleRequested=true mode=fullscreen}}"),
        ] {
            assert!(parse(&bad).is_none(), "unexpected foreground: {bad}");
        }
        let secondary = format!("{s}\nDisplay #2:\nmCurrentFocus=Window{{u0 com.test.game/.Game}}");
        assert_eq!(parse(&secondary), Some(Pick::new("com.test.game", "visible", true)));
    }
    #[test]
    fn scene_does_not_take_focus_from_content_under_monitor() {
        let d = "mCurrentFocus=Window{x u0 com.omarea.vtools/.Float}\nmFocusedApp=ActivityRecord{u0 com.real.chat/.Main}\n* Task{x A=42:com.omarea.vtools visible=true visibleRequested=true mode=freeform}\n* Task{y A=123:com.real.chat visible=true visibleRequested=true mode=fullscreen}\nmTopFullscreenOpaqueWindowState=Window{u0 com.real.chat/.Main}";
        assert_eq!(parse(d), Some(Pick::new("com.real.chat", "underlay", true)));
        assert!(parse(&d.replace("mTopFullscreenOpaqueWindowState=", "mOldTop=")).is_none());
        assert_eq!(parse(&d.replace("com.real.chat", "com.test.game")), Some(Pick::new("com.test.game", "visible", true)));
    }
    #[test]
    fn no_input_history() {
        let mut input = Input::default();
        for s in ["FocusedWindows:", "displayId=1, name='foo com.chat.app/.Mirror'", "displayId=0, name='bar com.tencent.wetype/.Ime'", "FocusRequests:", "displayId=0, name='bar com.test.game/.Main'"] {
            input.line(s);
        }
        assert!(input.overlay && input.pick.is_none());
    }
}
