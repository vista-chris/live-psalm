//! Unified Programme source state for Studio (presentation) and Scene output.
//!
//! [`ProgrammeSource`] makes the active source explicit. When it is `Studio`,
//! Preview and Programme frames are rendered from the same content
//! presentation snapshot that feeds the operator monitors, while the scene
//! compositor remains available unchanged when `Scene` is selected. A `Take`
//! or source switch updates this coordinator so the encoder, recorder, network
//! distribution and output windows all consume one Programme pipeline.

use content::{MediaBackground, PresentationSlide, Theme, Transition};
use serde::{Deserialize, Serialize};

/// Church identity overlay rendered by the Logo standby screen.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct StudioLogo {
    /// Church name.
    pub name: String,
    /// Church tagline.
    pub tagline: String,
    /// Local logo image path, when configured.
    pub source: Option<String>,
}

/// Active Programme source under the unified coordinator.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ProgrammeSource {
    /// Scene compositor output (Cameras, Media, Browser, NDI, scenes).
    #[default]
    Scene,
    /// Studio presentation slide output (Preview/Programme content runtime).
    Studio,
}

impl ProgrammeSource {
    /// Operator-facing label.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Scene => "Scene",
            Self::Studio => "Studio",
        }
    }

    /// Stable identifier.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Scene => "scene",
            Self::Studio => "studio",
        }
    }
}

/// Snapshot of one Studio surface ready for native slide rendering.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct StudioSurface {
    /// Presentation identifier.
    pub presentation_id: String,
    /// Presentation title.
    pub presentation_title: String,
    /// Active slide identifier.
    pub slide_id: String,
    /// Active slide name.
    pub slide_name: String,
    /// Zero-based slide index.
    pub slide_index: usize,
    /// Total slide count.
    pub slide_count: usize,
    /// Slide snapshot (independent of later edits, matching Programme rules).
    pub slide: PresentationSlide,
    /// Theme snapshot used to render the slide.
    pub theme: Theme,
    /// Item-level media background snapshot for this surface.
    #[serde(default)]
    pub item_background: Option<MediaBackground>,
    /// Service-wide media background snapshot for this surface.
    #[serde(default)]
    pub global_background: Option<MediaBackground>,
    /// Whether the Logo standby screen is active on this surface.
    #[serde(default)]
    pub show_logo: bool,
    /// Church identity content for the logo screen.
    #[serde(default)]
    pub logo: Option<StudioLogo>,
    /// Whether the surface is blacked out.
    pub black: bool,
    /// Whether the surface is cleared/transparent.
    pub cleared: bool,
}

/// Complete Studio Preview/Programme snapshot plus transition override.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct StudioOutputState {
    /// Preview surface.
    pub preview: Option<StudioSurface>,
    /// Programme surface.
    pub programme: Option<StudioSurface>,
    /// Transition override configured by the operator, if any.
    pub transition_override: Option<Transition>,
}

/// An in-flight Studio Programme transition.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct StudioTransition {
    /// Outgoing Programme surface.
    pub from: StudioSurface,
    /// Transition definition.
    pub transition: Transition,
    /// Timestamp (milliseconds) when the transition began.
    pub started_ms: u64,
}

impl StudioTransition {
    /// Transition progress in the range 0..=1 at `now_ms`.
    #[must_use]
    pub fn progress(&self, now_ms: u64) -> f32 {
        if self.transition.duration_ms == 0 {
            return 1.0;
        }
        let elapsed = now_ms.saturating_sub(self.started_ms);
        (elapsed as f32 / f32::from(self.transition.duration_ms)).clamp(0.0, 1.0)
    }

    /// Whether the transition has completed at `now_ms`.
    #[must_use]
    pub fn is_complete(&self, now_ms: u64) -> bool {
        self.progress(now_ms) >= 1.0
    }
}
