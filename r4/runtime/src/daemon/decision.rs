// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0
//! Frame decisions over immutable inputs and selector memory only. No clock,
//! paths, commands, Engine or writer. A decision never confers authorization.
use super::{
    control, Config, ControlAction, Input, Mode, Policy, RandomEvidence, RandomTrial, Scene,
};
use crate::scenes::Limits;

#[derive(Default)]
pub struct Selector {
    missing_since: Option<i64>,
    game: bool,
    previous: String,
    pub(super) daily: String,
}
impl Selector {
    pub fn classify(&mut self, c: &Config, input: &Input) -> Scene {
        // Darkness hides the foreground. Never manufacture a new name or
        // reuse a torn observation, a game, a full-app or camera exit.
        if input.screen == Some(false) {
            self.missing_since = None;
            if self.game {
                return Scene::Game;
            }
            if self.daily.is_empty() || input.boot || input.camera || c.is_game(&self.daily) {
                return Scene::Off;
            }
            let keep = match c.mode(&self.daily) {
                Mode::Full | Mode::Soff => false,
                Mode::Keep => true,
                _ => match c.fields.get("SCREEN_POLICY") {
                    Some("cap") => true,
                    Some("uncap") => false,
                    _ => !c.fields.on("SCREEN_UNCAP", false),
                },
            };
            return if keep { Scene::ScreenCap } else { Scene::Off };
        }
        self.daily.clear();
        let Some(name) = input
            .package
            .as_deref()
            .filter(|s| crate::config::valid_package(s))
        else {
            self.missing_since = None;
            return if self.game {
                Scene::Game
            } else {
                Scene::Unknown
            };
        };
        // FSM 5 describes demand, not permission to restore Max.
        if c.is_game(name) && !c.has_app_mode(name) {
            self.game = true;
            self.missing_since = None;
            self.previous = name.into();
            return Scene::Game;
        }
        if self.game {
            if input.screen != Some(true) || !input.confirmed {
                self.missing_since = None;
                return Scene::Game;
            }
            if self.previous != name {
                self.missing_since = None;
                self.previous = name.into();
            }
            let elapsed = input
                .now
                .saturating_sub(*self.missing_since.get_or_insert(input.now));
            if input.source != "window" && elapsed < i64::from(c.grace) * 1000 {
                return Scene::Game;
            }
            self.game = false;
            self.missing_since = None;
        }
        if input.boot {
            return Scene::Boot;
        }
        let mode = c.mode(name);
        if mode == Mode::Full {
            return Scene::Full;
        }
        if input.camera {
            return Scene::Camera;
        }
        if input.screen != Some(true) || !input.confirmed {
            return Scene::Unknown;
        }
        if !input.frame.camera {
            self.daily.push_str(name);
        }
        Scene::Normal
    }
}

/// Snapshot taken before releasing a departing game or updating the session.
pub(super) struct Previous {
    pub scene: Scene,
    pub last_daily: Option<i64>,
    pub same_session: bool,
    pub retry: bool,
    pub journaled: bool,
    pub failures: u32,
}

#[derive(Debug, PartialEq, Eq)]
pub(super) enum GameIntent {
    Ineligible,
    Enter,
    Continue,
}

pub(super) struct Decision {
    pub scene: Scene,
    pub game: GameIntent,
    pub reset_drift: bool,
    pub defer_cpu: bool,
    pub release_controls: bool,
    pub reset_dwell: bool,
    pub apply: Apply,
    pub loaded: bool,
    failures: u32,
}

impl Selector {
    fn select(&mut self, cfg: &Config, input: &Input, loaded: bool, old: &Previous) -> Scene {
        if !loaded {
            self.daily.clear();
            return Scene::Recovery;
        }
        // Charging changes the result, not the foreground memory used on unplug.
        let scene = self.classify(cfg, input);
        if input.sample.charging && cfg.fields.on("CHG_UNCAP", true) {
            return Scene::Charging;
        }
        if scene == Scene::ScreenCap && (!old.scene.applies() || !old.journaled || old.retry) {
            self.daily.clear();
            return Scene::Off;
        }
        scene
    }

    pub(super) fn decide(
        &mut self,
        cfg: &Config,
        input: &Input,
        loaded: bool,
        old: Previous,
    ) -> Decision {
        let selected = self.select(cfg, input, loaded, &old);
        // Reset diagnostic continuity on the unbounded classification, even
        // when the journal allows a brief focus gap to hold the old lease.
        let reset_drift = !old.same_session || old.scene != selected || !loaded;
        let scene = control::bounded_gap(
            old.scene,
            selected,
            input,
            old.last_daily,
            old.retry,
            old.journaled,
        );
        let defer_cpu = !matches!(old.scene, Scene::Recovery | Scene::FocusGap)
            && !old.scene.applies()
            && scene.applies();
        let foreground = loaded
            && input.confirmed
            && input.screen == Some(true)
            && !input.camera
            && !input.frame.camera;
        let eligible = scene == Scene::Game
            && foreground
            && !input.boot
            && input.package.as_deref().is_some_and(|pkg| {
                cfg.is_game(pkg) && !matches!(cfg.mode(pkg), Mode::Target { .. } | Mode::Full)
            });
        let game = if !eligible {
            GameIntent::Ineligible
        } else if old.scene == Scene::Game && old.same_session && !old.retry {
            GameIntent::Continue
        } else {
            GameIntent::Enter
        };
        let daily = scene == Scene::Normal && !old.retry && foreground && !cfg.smart;
        let mut apply = Apply::new(cfg, input, daily);
        let boost = foreground && !old.retry && !input.frame.screen_off && scene==Scene::Normal
            && cfg.enabled("GPU_BOOST_OFF") && input.package.as_deref().is_some_and(|n|!cfg.is_game(n));
        apply.boost=boost;
        apply.controls_run |= boost;
        // Keep a smart scene override between frames (no core offline pulse).
        let keep = loaded && scene == Scene::Normal && cfg.smart && (apply.scene_core != 0 || boost);
        let gated_switch =
            cfg.cpumax_random_evidence == RandomEvidence::Required && !old.same_session;
        let reset_dwell = scene != Scene::Normal
            || old.scene != Scene::Normal
            || !loaded
            || input.frame.camera
            || gated_switch;
        Decision {
            scene,
            game,
            reset_drift,
            defer_cpu,
            release_controls: !daily && !keep,
            reset_dwell,
            apply,
            loaded,
            failures: old.failures,
        }
    }
}

impl Decision {
    /// Releasing a previous game can itself change retry. Use the result of
    /// that handoff, not the pre-release value that determined continuity.
    pub fn action(&self, retry: bool, game_owned: bool) -> ControlAction {
        if self.game == GameIntent::Continue && game_owned {
            ControlAction::Hold
        } else {
            ControlAction::decide(self.scene, self.loaded, self.failures, retry)
        }
    }
}

pub(super) struct Apply {
    pub scene_core: u8,
    pub controls_run: bool,
    pub boost:bool,
    pub smart_override: bool,
    pub limiter: bool,
    pub eligible: bool,
    pub min_requested: bool,
    pub gpu_pct: i32,
    limit: Option<Limits>,
}
impl Apply {
    fn new(cfg: &Config, input: &Input, daily: bool) -> Self {
        let limit = cfg.scene_limits(input);
        let scene_core = limit.map_or(0, |r| r.core);
        let min_requested = match scene_core {
            3 => true,
            1 | 2 => false,
            _ => daily && cfg.enabled("BIG_MIN") && !cfg.enabled("BIG_OFFLINE"),
        };
        Self {
            scene_core,
            min_requested,
            limit,
            gpu_pct: limit.map_or(0, |r| i32::from(r.pct[4])),
            eligible: !input.frame.camera && !input.frame.screen_off,
            limiter: daily && cfg.enabled("LIMITER") && cfg.fields.on("LIMITER_APPS", true),
            boost:false,
            controls_run: daily
                || matches!(input.frame.mode, Mode::Target { .. })
                || (cfg.smart && scene_core != 0),
            smart_override: !daily && cfg.smart,
        }
    }
    pub fn scene_id(&self)->Option<usize>{ self.limit.map(|r|r.id) }
    pub fn ceiling(&self, policy: &Policy, target: i64) -> i64 {
        if target <= 0 {
            return target;
        }
        self.limit
            .map_or(target, |r| r.ceiling(policy.tier, policy.hw_max, target))
            .max(policy.hw_min)
    }
}

#[derive(Debug, PartialEq, Eq)]
pub(super) enum Retraction {
    Keep,
    Forget,
    Withdraw(i64),
}
impl RandomTrial {
    /// A lost strict gate can restore at most the confirmed old baseline.
    /// A tighter ordinary target supersedes the trial without an upward step.
    pub(super) fn retract(self, strict_ok: bool, members: u32, target: i64) -> Retraction {
        if strict_ok && self.base == target && self.members == members {
            return Retraction::Keep;
        }
        let goal = if target <= 0 {
            self.base
        } else {
            self.base.min(target)
        };
        if goal <= self.trial {
            Retraction::Forget
        } else {
            Retraction::Withdraw(goal)
        }
    }
}

/// Only the candidate gate. Standby must still sample and validate the lease
/// independently, including at device submission. A dark frame is not a lease.
pub(super) fn standby_candidate(
    action: ControlAction,
    scene: Scene,
    input: &Input,
    cfg: &Config,
    effects: bool,
    retry: bool,
    failures: u32,
) -> bool {
    action == ControlAction::Hold
        && scene == Scene::ScreenCap
        && input.screen == Some(false)
        && input.sample.stat_power == "off"
        && !input.sample.charging
        && !input.boot
        && !input.camera
        && !input.frame.camera
        && !effects
        && !retry
        && failures == 0
        && cfg.fields.get("SCREEN_POLICY") != Some("uncap")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::Fields;

    #[test]
    fn standby_cannot_replace_a_handoff_or_infer_discharge() {
        let cfg = Config::parse(Fields::parse("STRATEGY=cap\n"));
        let mut input = Input {
            screen: Some(false),
            ..Input::default()
        };
        let allowed = |action, input: &Input| {
            standby_candidate(action, Scene::ScreenCap, input, &cfg, false, false, 0)
        };
        assert!(!allowed(ControlAction::Hold, &input));
        input.sample.stat_power = "off";
        assert!(allowed(ControlAction::Hold, &input));
        assert!(!allowed(ControlAction::Handoff, &input));
        input.sample.charging = true;
        assert!(!allowed(ControlAction::Hold, &input));
    }

    #[test]
    fn game_intent_requires_continuity_and_never_becomes_an_apply() {
        let mut cfg = Config::parse(Fields::parse("STRATEGY=cap\n"));
        cfg.games = Box::new(["dev.game".into()]);
        let mut input = Input {
            now: 1000,
            screen: Some(true),
            confirmed: true,
            package: Some("dev.game".into()),
            ..Input::default()
        };
        let decide = |cfg: &Config, input: &Input, same_session, retry| {
            Selector::default().decide(
                cfg,
                input,
                true,
                Previous {
                    scene: Scene::Game,
                    same_session,
                    retry,
                    journaled: true,
                    last_daily: None,
                    failures: 0,
                },
            )
        };
        for (same, retry) in [(true, false), (false, false), (true, true)] {
            let d = decide(&cfg, &input, same, retry);
            assert_eq!(
                d.game,
                if same && !retry {
                    GameIntent::Continue
                } else {
                    GameIntent::Enter
                }
            );
            assert_eq!(d.action(retry, false), ControlAction::Handoff);
            assert_eq!(
                d.action(retry, true),
                if same && !retry {
                    ControlAction::Hold
                } else {
                    ControlAction::Handoff
                }
            );
        }
        input.frame.camera = true;
        assert_eq!(
            decide(&cfg, &input, true, false).game,
            GameIntent::Ineligible
        );
        input.frame.camera = false;
        input.sample.charging = true;
        assert_eq!(decide(&cfg, &input, true, false).scene, Scene::Charging);
        input.sample.charging = false;
        cfg.modes.insert("dev.game".into(), Mode::Full);
        let d = decide(&cfg, &input, true, false);
        assert_eq!(d.scene, Scene::Full);
        assert_eq!(d.game, GameIntent::Ineligible);
        cfg.modes.insert(
            "dev.game".into(),
            Mode::Target {
                uniform: 70,
                big: 0,
                little: 0,
                gpu: 40,
            },
        );
        let d = decide(&cfg, &input, true, false);
        assert_eq!(d.game, GameIntent::Ineligible);
        assert_eq!(d.action(false, false), ControlAction::Apply);
        assert_eq!(d.action(true, false), ControlAction::Handoff);
    }

    #[test]
    fn withdrawal_cannot_exceed_the_previous_base_or_a_tighter_positive_goal() {
        let old = RandomTrial {
            base: 100,
            trial: 80,
            members: 3,
        };
        assert_eq!(old.retract(true, 3, 100), Retraction::Keep);
        assert_eq!(old.retract(true, 5, 100), Retraction::Withdraw(100));
        for goal in [-1, 0, 75, 80, 90, 100, 110] {
            let expected = match goal {
                1..=80 => Retraction::Forget,
                81..=99 => Retraction::Withdraw(goal),
                _ => Retraction::Withdraw(100),
            };
            assert_eq!(old.retract(false, 3, goal), expected);
        }
    }
}
