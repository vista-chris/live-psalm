//! Transition state machine.
//!
//! Scene documents carry their own transition preference (`cut`, `fade`,
//! `crossfade`, `slide-left`, `zoom` in the legacy format, normalised to the
//! six canonical kinds). The live controller tracks an in-flight transition
//! between the outgoing Programme scene and the incoming one. `cut` completes
//! immediately and never creates an active transition.

use serde::{Deserialize, Serialize};

use crate::scene::model::{
    DEFAULT_TRANSITION_DURATION_MS, MAX_TRANSITION_MS, MIN_TRANSITION_MS, TransitionKind,
    TransitionSettings,
};

/// Clamp a requested transition duration to the supported 50–5000 ms range.
pub fn clamp_transition_duration_ms(duration_ms: u32) -> u32 {
    duration_ms.clamp(MIN_TRANSITION_MS, MAX_TRANSITION_MS)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TransitionDirection {
    Forward,
    Backward,
}

/// An in-flight Programme transition.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ActiveTransition {
    pub kind: TransitionKind,
    pub duration_ms: u32,
    pub from_scene_id: String,
    pub to_scene_id: String,
    pub started_at_ms: u64,
}

impl ActiveTransition {
    /// Linear progress in `0.0..=1.0` at `now_ms`.
    pub fn progress(&self, now_ms: u64) -> f32 {
        if self.duration_ms == 0 {
            return 1.0;
        }
        let elapsed = now_ms.saturating_sub(self.started_at_ms) as f32;
        (elapsed / self.duration_ms as f32).clamp(0.0, 1.0)
    }

    pub fn is_complete(&self, now_ms: u64) -> bool {
        self.progress(now_ms) >= 1.0
    }

    pub fn remaining_ms(&self, now_ms: u64) -> u32 {
        let elapsed = now_ms
            .saturating_sub(self.started_at_ms)
            .min(u64::MAX as u64);
        self.duration_ms
            .saturating_sub(elapsed.min(u32::MAX as u64) as u32)
    }
}

/// Owns the current Programme transition.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct TransitionController {
    active: Option<ActiveTransition>,
    default_settings: TransitionSettings,
}

impl TransitionController {
    pub fn new(default_settings: TransitionSettings) -> Self {
        Self {
            active: None,
            default_settings: default_settings.normalized(),
        }
    }

    pub fn default_settings(&self) -> TransitionSettings {
        self.default_settings.clone()
    }

    pub fn set_default_settings(&mut self, settings: TransitionSettings) {
        self.default_settings = settings.normalized();
    }

    pub fn active(&self) -> Option<&ActiveTransition> {
        self.active.as_ref()
    }

    pub fn is_active(&self) -> bool {
        self.active.is_some()
    }

    /// Begin a transition from `from_scene_id` to `to_scene_id`. Returns `false`
    /// when no time-based transition is needed (same scene or `Cut`); any
    /// previously active transition is cleared in that case.
    pub fn begin(
        &mut self,
        kind: TransitionKind,
        duration_ms: u32,
        from_scene_id: &str,
        to_scene_id: &str,
        now_ms: u64,
    ) -> bool {
        let duration_ms = clamp_transition_duration_ms(duration_ms);
        if kind == TransitionKind::Cut || from_scene_id == to_scene_id {
            self.active = None;
            return false;
        }
        self.active = Some(ActiveTransition {
            kind,
            duration_ms,
            from_scene_id: from_scene_id.to_string(),
            to_scene_id: to_scene_id.to_string(),
            started_at_ms: now_ms,
        });
        true
    }

    /// Advance the clock and clear the transition once it has finished.
    /// Returns the transition that was active during this tick, if any, or
    /// `None` if no transition is running (including the tick that completes it).
    pub fn tick(&mut self, now_ms: u64) -> Option<ActiveTransition> {
        let finished = self
            .active
            .as_ref()
            .is_some_and(|transition| transition.is_complete(now_ms));
        if finished {
            self.active = None;
        }
        self.active.clone()
    }

    /// The transition still in progress after advancing time.
    pub fn active_at(&mut self, now_ms: u64) -> Option<ActiveTransition> {
        self.tick(now_ms)
    }

    pub fn progress(&self, now_ms: u64) -> Option<f32> {
        self.active
            .as_ref()
            .map(|transition| transition.progress(now_ms))
    }

    pub fn clear(&mut self) {
        self.active = None;
    }
}

/// Default duration used when callers construct settings ad hoc.
pub fn default_transition() -> TransitionSettings {
    TransitionSettings::new(TransitionKind::Fade, DEFAULT_TRANSITION_DURATION_MS)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cut_is_immediate_and_does_not_create_active_transition() {
        let mut controller = TransitionController::default();
        assert!(!controller.begin(TransitionKind::Cut, 2000, "a", "b", 100));
        assert!(!controller.is_active());
    }

    #[test]
    fn duration_is_clamped_to_supported_range() {
        let mut controller = TransitionController::default();
        assert!(controller.begin(TransitionKind::Fade, 1, "a", "b", 0));
        assert_eq!(controller.active().unwrap().duration_ms, MIN_TRANSITION_MS);
        assert!(controller.begin(TransitionKind::Fade, 99_999, "a", "b", 0));
        assert_eq!(controller.active().unwrap().duration_ms, MAX_TRANSITION_MS);
    }

    #[test]
    fn progress_advances_and_clears_when_complete() {
        let mut controller = TransitionController::default();
        assert!(controller.begin(TransitionKind::Dissolve, 400, "old", "new", 1000));
        assert_eq!(controller.progress(1200), Some(0.5));
        assert_eq!(controller.progress(1400), Some(1.0));
        assert!(controller.tick(1399).is_some());
        assert!(controller.tick(1400).is_none());
        assert!(!controller.is_active());
    }
}
