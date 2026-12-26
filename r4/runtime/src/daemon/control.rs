// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0
//! No I/O. A scene is evidence, not a command. Only a loaded Normal frame
//! can enter the writer, and the coordinator still checks ownership and the
//! configuration generation immediately before each individual submission.
use super::{Input, Scene};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum ControlAction { Hold, Apply, Handoff }

impl ControlAction {
    pub(super) fn decide(scene: Scene, loaded: bool, failures: u32, retry: bool) -> Self {
        if !loaded {
            return if failures < 3 { Self::Hold } else { Self::Handoff };
        }
        if retry { return Self::Handoff; }
        match scene {
            Scene::Normal => Self::Apply,
            Scene::FocusGap | Scene::ScreenCap => Self::Hold,
            Scene::Game | Scene::Full | Scene::Charging | Scene::Boot | Scene::Camera |
            Scene::Off | Scene::Unknown | Scene::Recovery => Self::Handoff,
        }
    }

    pub(super) fn label(self) -> &'static str {
        match self { Self::Hold => "hold", Self::Apply => "apply", Self::Handoff => "handoff" }
    }
}

/// No cached foreground name is ever promoted into a new write request.
pub(super) fn bounded_gap(previous: Scene, next: Scene, input: &Input,
                          last_daily: Option<i64>, retry: bool, journaled: bool) -> Scene {
    if next == Scene::Unknown && matches!(previous, Scene::Normal | Scene::FocusGap)
        && !retry && journaled && input.screen != Some(false) && !input.boot && !input.camera
        && last_daily.is_some_and(|t| (0..=1500).contains(&input.now.saturating_sub(t))) {
        Scene::FocusGap
    } else { next }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_confirmed_normal_dispatches_apply() {
        for scene in [Scene::Normal, Scene::ScreenCap, Scene::Game, Scene::Full, Scene::Charging,
                      Scene::Boot, Scene::Camera, Scene::Off, Scene::Unknown,
                      Scene::FocusGap, Scene::Recovery] {
            for failures in 0..=4 {
                for retry in [false, true] {
                    for loaded in [false, true] {
                        let a = ControlAction::decide(scene, loaded, failures, retry);
                        assert_eq!(a == ControlAction::Apply, loaded && !retry && scene == Scene::Normal);
                        assert_eq!(a == ControlAction::Hold, (!loaded && failures < 3) ||
                            (loaded && !retry && matches!(scene, Scene::ScreenCap | Scene::FocusGap)));
                    }
                }
            }
        }
    }

    #[test]
    fn focus_lease_is_bounded_and_never_masks_a_handoff() {
        for dt in [-1, 0, 1499, 1500, 1501] {
            let input = Input { now: 5_000 + dt, ..Input::default() };
            let decide = |next, retry, owned| bounded_gap(Scene::Normal, next, &input, Some(5000), retry, owned);
            assert_eq!(decide(Scene::Unknown, false, true) == Scene::FocusGap, (0..=1500).contains(&dt));
            assert_eq!(decide(Scene::Unknown, true, true), Scene::Unknown);
            assert_eq!(decide(Scene::Unknown, false, false), Scene::Unknown);
            assert_eq!(decide(Scene::Game, false, true), Scene::Game);
        }
    }
}
