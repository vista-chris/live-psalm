//! Independent Preview and Program states, transitions and output assignment.
//!
//! Program is a snapshot of the presentation at the moment Preview is sent to
//! air. Further edits in Preview do not change the live output until another
//! send. Output plans are derived from the Program revision so every connected
//! audience window and stage monitor observes the same state.

use std::collections::HashSet;

use serde::{Deserialize, Serialize};

use crate::error::{ContentError, invalid, not_found};
use crate::media::{MediaAsset, MediaBackground};
use crate::presentation::{
    Color, Presentation, PresentationSlide, Theme, Transition, TransitionKind, builtin_themes,
};

/// Preview-side selection state.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct PreviewState {
    /// Presentation shown in Preview.
    pub presentation_id: Option<String>,
    /// Currently selected slide.
    pub slide_id: Option<String>,
    /// Selected slide index.
    pub slide_index: Option<usize>,
    /// Total slides in Preview.
    pub slide_count: usize,
}

/// Program-side live state.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct ProgramState {
    /// Presentation on air, if any.
    pub presentation_id: Option<String>,
    /// Title of the on-air presentation.
    pub title: Option<String>,
    /// Active slide identifier.
    pub slide_id: Option<String>,
    /// Active slide index.
    pub slide_index: Option<usize>,
    /// Total slide count in the on-air snapshot.
    pub slide_count: usize,
    /// Whether the audience output is blacked out.
    pub black: bool,
    /// Whether the audience output is cleared (transparent/blank) rather than
    /// showing the slide.
    pub cleared: bool,
    /// Whether the church logo standby screen is active.
    #[serde(default)]
    pub logo: bool,
    /// Program revision. Increments on every Program state change.
    pub revision: u64,
    /// Transition selected for the most recent Program change.
    pub last_transition: Option<Transition>,
}

/// Complete Preview/Program runtime.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PreviewProgram {
    /// Preview presentation snapshot.
    preview_presentation: Option<Presentation>,
    /// Theme used by Preview.
    preview_theme: Theme,
    /// Preview selection state.
    preview: PreviewState,
    /// Program presentation snapshot.
    program_presentation: Option<Presentation>,
    /// Theme used by Program.
    program_theme: Theme,
    /// Program state.
    program: ProgramState,
    /// Optional transition override applied to the next and subsequent
    /// Program changes.
    transition_override: Option<Transition>,
    /// Media previewed in the Preview monitor without taking it on air.
    #[serde(default)]
    preview_media: Option<MediaAsset>,
    /// Service-wide media background layer behind every slide.
    #[serde(default)]
    global_background: Option<MediaBackground>,
    /// Item-level background snapshot for the Preview surface.
    #[serde(default)]
    preview_item_background: Option<MediaBackground>,
    /// Item-level background snapshot for the Programme surface.
    #[serde(default)]
    program_item_background: Option<MediaBackground>,
}

impl Default for PreviewProgram {
    fn default() -> Self {
        Self {
            preview_presentation: None,
            preview_theme: default_theme(),
            preview: PreviewState::default(),
            program_presentation: None,
            program_theme: default_theme(),
            program: ProgramState::default(),
            transition_override: None,
            preview_media: None,
            global_background: None,
            preview_item_background: None,
            program_item_background: None,
        }
    }
}

fn default_theme() -> Theme {
    builtin_themes().into_iter().next().unwrap_or(Theme {
        id: "theme-modern-worship".to_owned(),
        name: "Midnight".to_owned(),
        background: crate::presentation::Background::Solid {
            color: Color::rgb(18, 22, 28),
        },
        foreground: Color::WHITE,
        accent: Color::WHITE,
        font_family: "Inter".to_owned(),
        heading_font_family: "Inter".to_owned(),
        body_size: 120.0,
        title_size: 96.0,
        builtin: true,
        ..Theme::default()
    })
}

impl PreviewProgram {
    /// Preview state.
    #[must_use]
    pub const fn preview_state(&self) -> &PreviewState {
        &self.preview
    }

    /// Preview presentation, if one is loaded.
    #[must_use]
    pub fn preview_presentation(&self) -> Option<&Presentation> {
        self.preview_presentation.as_ref()
    }

    /// Theme used by Preview.
    #[must_use]
    pub const fn preview_theme(&self) -> &Theme {
        &self.preview_theme
    }

    /// Currently previewed slide.
    #[must_use]
    pub fn preview_slide(&self) -> Option<&PresentationSlide> {
        self.preview
            .slide_id
            .as_deref()
            .and_then(|id| self.preview_presentation.as_ref()?.slide(id))
    }

    /// Program state.
    #[must_use]
    pub const fn program_state(&self) -> &ProgramState {
        &self.program
    }

    /// Program presentation snapshot.
    #[must_use]
    pub fn program_presentation(&self) -> Option<&Presentation> {
        self.program_presentation.as_ref()
    }

    /// Theme on air.
    #[must_use]
    pub const fn program_theme(&self) -> &Theme {
        &self.program_theme
    }

    /// Currently live slide.
    #[must_use]
    pub fn program_slide(&self) -> Option<&PresentationSlide> {
        self.program
            .slide_id
            .as_deref()
            .and_then(|id| self.program_presentation.as_ref()?.slide(id))
    }

    /// The next visible slide after the live slide, if any. Used by the stage
    /// display and by normal Program advancement.
    #[must_use]
    pub fn program_next_slide(&self) -> Option<&PresentationSlide> {
        let presentation = self.program_presentation.as_ref()?;
        let index = self.program.slide_index?;
        presentation
            .slides
            .iter()
            .skip(index + 1)
            .find(|slide| !slide.hidden)
    }

    /// The previous visible slide before the live slide, if any.
    #[must_use]
    pub fn program_previous_slide(&self) -> Option<&PresentationSlide> {
        let presentation = self.program_presentation.as_ref()?;
        let index = self.program.slide_index?;
        presentation
            .slides
            .iter()
            .take(index)
            .rev()
            .find(|slide| !slide.hidden)
    }

    /// Replace the resolved display themes for Preview and Program snapshots
    /// without changing slide selection/content snapshots.
    pub fn set_surface_themes(&mut self, preview_theme: Theme, program_theme: Theme) {
        if self.preview_theme != preview_theme {
            self.preview_theme = preview_theme;
        }
        if self.program_theme != program_theme {
            self.program_theme = program_theme;
            self.bump_program();
        }
    }

    /// Refresh the Program presentation snapshot with updated generated-slide
    /// typography while preserving the live state and immutable text snapshot.
    pub fn restyle_program_snapshot(&mut self, presentation: Presentation, theme: Theme) {
        if self.program_presentation.is_none() {
            return;
        }
        self.program_presentation = Some(presentation);
        self.program_theme = theme;
        self.bump_program();
    }

    /// Media asset previewed in the Preview monitor, if any.
    #[must_use]
    pub const fn preview_media(&self) -> Option<&MediaAsset> {
        self.preview_media.as_ref()
    }

    /// Set or clear the Preview media asset.
    pub fn set_preview_media(&mut self, asset: Option<MediaAsset>) {
        self.preview_media = asset;
    }

    /// Service-wide media background layer.
    #[must_use]
    pub const fn global_background(&self) -> Option<&MediaBackground> {
        self.global_background.as_ref()
    }

    /// Update the service-wide background layer.
    pub fn set_global_background(&mut self, background: Option<MediaBackground>) {
        if self.global_background != background {
            self.global_background = background;
            self.bump_program();
        }
    }

    /// Item-level background snapshot for Preview.
    #[must_use]
    pub const fn preview_item_background(&self) -> Option<&MediaBackground> {
        self.preview_item_background.as_ref()
    }

    /// Update the Preview item-level background.
    pub fn set_preview_item_background(&mut self, background: Option<MediaBackground>) {
        self.preview_item_background = background;
    }

    /// Item-level background snapshot for Programme.
    #[must_use]
    pub const fn program_item_background(&self) -> Option<&MediaBackground> {
        self.program_item_background.as_ref()
    }

    /// Update the Programme item-level background.
    pub fn set_program_item_background(&mut self, background: Option<MediaBackground>) {
        if self.program_item_background != background {
            self.program_item_background = background;
            self.bump_program();
        }
    }

    /// Clear service-level slide backgrounds from the live Programme snapshot
    /// while preserving textless foreground media slides.
    pub fn clear_program_service_backgrounds(&mut self) -> bool {
        let Some(presentation) = self.program_presentation.as_mut() else {
            return false;
        };
        let mut changed = false;
        for slide in &mut presentation.slides {
            if crate::media::slide_is_pure_media(slide) {
                continue;
            }
            if !matches!(slide.background, crate::presentation::Background::Theme)
                || slide.background_media.is_some()
            {
                slide.background = crate::presentation::Background::Theme;
                slide.background_media = None;
                changed = true;
            }
        }
        if changed {
            self.bump_program();
        }
        changed
    }

    /// Update one live-presentation slide background in-place (keeps the
    /// Program snapshot and revision authoritative).
    pub fn update_program_slide_background(
        &mut self,
        presentation_id: &str,
        slide_id: &str,
        background: crate::presentation::Background,
        background_media: Option<MediaBackground>,
    ) -> bool {
        let Some(presentation) = self.program_presentation.as_mut() else {
            return false;
        };
        if presentation.id != presentation_id {
            return false;
        }
        let Some(slide) = presentation.slide_mut(slide_id) else {
            return false;
        };
        if slide.background == background && slide.background_media == background_media {
            return false;
        }
        slide.background = background;
        slide.background_media = background_media;
        self.bump_program();
        true
    }

    /// Transition override, if configured.
    #[must_use]
    pub const fn transition_override(&self) -> Option<&Transition> {
        self.transition_override.as_ref()
    }

    /// Load a presentation into Preview, selecting the first visible slide or
    /// the first slide when every slide is hidden.
    ///
    /// # Errors
    ///
    /// Returns a validation error for an invalid presentation.
    pub fn load_preview(
        &mut self,
        presentation: &Presentation,
        theme: &Theme,
    ) -> Result<(), ContentError> {
        presentation.validate()?;
        theme.validate()?;
        let index = presentation
            .slides
            .iter()
            .position(|slide| !slide.hidden)
            .unwrap_or(0);
        self.preview_presentation = Some(presentation.clone());
        self.preview_theme = theme.clone();
        self.preview_media = None;
        self.preview_item_background = None;
        self.preview = PreviewState {
            presentation_id: Some(presentation.id.clone()),
            slide_id: presentation.slides.get(index).map(|slide| slide.id.clone()),
            slide_index: presentation.slides.get(index).map(|_| index),
            slide_count: presentation.slides.len(),
        };
        Ok(())
    }

    /// Unload Preview, for example after the previewed presentation is
    /// deleted. Program state is intentionally untouched.
    pub fn unload_preview(&mut self) {
        self.preview_presentation = None;
        self.preview = PreviewState::default();
    }

    /// Select a Preview slide by identifier.
    ///
    /// # Errors
    ///
    /// Returns a not-found error when Preview is empty or the slide is absent.
    pub fn select_preview_slide(&mut self, slide_id: &str) -> Result<(), ContentError> {
        let presentation = self.preview_presentation.as_ref().ok_or_else(|| {
            ContentError::Empty("no presentation is loaded in Preview".to_owned())
        })?;
        let index = presentation
            .slide_index(slide_id)
            .ok_or_else(|| not_found(format!("preview slide {slide_id}")))?;
        self.preview.slide_id = Some(slide_id.to_owned());
        self.preview.slide_index = Some(index);
        self.preview_media = None;
        Ok(())
    }

    /// Select a Preview slide by index.
    ///
    /// # Errors
    ///
    /// Returns an out-of-range error.
    pub fn select_preview_index(&mut self, index: usize) -> Result<(), ContentError> {
        let presentation = self.preview_presentation.as_ref().ok_or_else(|| {
            ContentError::Empty("no presentation is loaded in Preview".to_owned())
        })?;
        let slide = presentation
            .slides
            .get(index)
            .ok_or_else(|| invalid(format!("preview slide index {index} is out of range")))?;
        self.preview.slide_id = Some(slide.id.clone());
        self.preview.slide_index = Some(index);
        Ok(())
    }

    /// Step Preview selection by `delta`, skipping hidden slides.
    ///
    /// # Errors
    ///
    /// Returns an empty-selection error when Preview has no slides.
    pub fn step_preview(&mut self, delta: i32) -> Result<(), ContentError> {
        let presentation = self.preview_presentation.as_ref().ok_or_else(|| {
            ContentError::Empty("no presentation is loaded in Preview".to_owned())
        })?;
        let Some(current) = self.preview.slide_index else {
            return Err(ContentError::Empty(
                "no slide is selected in Preview".to_owned(),
            ));
        };
        let next = step_visible(presentation, current, delta)
            .ok_or_else(|| invalid("there is no further visible slide in that direction"))?;
        self.preview.slide_id = Some(presentation.slides[next].id.clone());
        self.preview.slide_index = Some(next);
        Ok(())
    }

    /// Copy the current Preview presentation snapshot and selected slide to
    /// Program. The copy is independent from later Preview changes.
    ///
    /// # Errors
    ///
    /// Returns an empty-state error when Preview has no presentation.
    pub fn send_preview_to_program(&mut self) -> Result<(), ContentError> {
        let presentation = self.preview_presentation.clone().ok_or_else(|| {
            ContentError::Empty("no presentation is loaded in Preview".to_owned())
        })?;
        let index = self
            .preview
            .slide_index
            .unwrap_or(0)
            .min(presentation.slides.len() - 1);
        let slide = presentation.slides[index].clone();
        self.program_presentation = Some(presentation.clone());
        self.program_theme = self.preview_theme.clone();
        self.program.presentation_id = Some(presentation.id.clone());
        self.program.title = Some(presentation.metadata.title.clone());
        self.program.slide_id = Some(slide.id);
        self.program.slide_index = Some(index);
        self.program.slide_count = presentation.slides.len();
        self.program.black = false;
        self.program.cleared = false;
        self.program.logo = false;
        self.program_item_background = self.preview_item_background.clone();
        self.preview_media = None;
        self.program.last_transition = Some(
            self.transition_override
                .clone()
                .unwrap_or(presentation.slides[index].transition.clone()),
        );
        self.bump_program();
        Ok(())
    }

    /// Advance Program by one visible slide.
    ///
    /// # Errors
    ///
    /// Returns an error at the end of the Program deck or when Program is
    /// empty.
    pub fn program_next(&mut self) -> Result<(), ContentError> {
        self.step_program(1)
    }

    /// Move Program back by one visible slide.
    ///
    /// # Errors
    ///
    /// Returns an error at the beginning of the Program deck or when Program is
    /// empty.
    pub fn program_previous(&mut self) -> Result<(), ContentError> {
        self.step_program(-1)
    }

    fn step_program(&mut self, delta: i32) -> Result<(), ContentError> {
        let (next_index, transition) = {
            let presentation = self
                .program_presentation
                .as_ref()
                .ok_or_else(|| ContentError::Empty("Program has no presentation".to_owned()))?;
            let current = self
                .program
                .slide_index
                .ok_or_else(|| ContentError::Empty("Program has no live slide".to_owned()))?;
            let next = step_visible(presentation, current, delta)
                .ok_or_else(|| invalid("there is no further visible slide in that direction"))?;
            let transition = self
                .transition_override
                .clone()
                .unwrap_or_else(|| presentation.slides[next].transition.clone());
            (next, transition)
        };
        self.set_program_index_internal(next_index, Some(transition));
        Ok(())
    }

    /// Switch Program directly to a slide index. Hidden slides can be selected
    /// explicitly by index.
    ///
    /// # Errors
    ///
    /// Returns an error when Program is empty or the index is out of range.
    pub fn program_goto(&mut self, index: usize) -> Result<(), ContentError> {
        let (transition, exists) = {
            let presentation = self
                .program_presentation
                .as_ref()
                .ok_or_else(|| ContentError::Empty("Program has no presentation".to_owned()))?;
            let slide = presentation
                .slides
                .get(index)
                .ok_or_else(|| invalid(format!("program slide index {index} is out of range")))?;
            let transition = self
                .transition_override
                .clone()
                .unwrap_or_else(|| slide.transition.clone());
            (transition, true)
        };
        if !exists {
            return Ok(());
        }
        self.set_program_index_internal(index, Some(transition));
        Ok(())
    }

    /// Switch Program directly to a slide identifier.
    ///
    /// # Errors
    ///
    /// Returns a not-found error.
    pub fn program_goto_slide(&mut self, slide_id: &str) -> Result<(), ContentError> {
        let index = self
            .program_presentation
            .as_ref()
            .ok_or_else(|| ContentError::Empty("Program has no presentation".to_owned()))?
            .slide_index(slide_id)
            .ok_or_else(|| not_found(format!("program slide {slide_id}")))?;
        self.program_goto(index)
    }

    fn set_program_index_internal(&mut self, index: usize, transition: Option<Transition>) {
        if let Some(presentation) = &self.program_presentation
            && let Some(slide) = presentation.slides.get(index)
        {
            self.program.slide_id = Some(slide.id.clone());
            self.program.slide_index = Some(index);
        }
        self.program.last_transition = transition;
        self.bump_program();
    }

    /// Black out the audience output. The live slide stays selected.
    pub fn set_black(&mut self, black: bool) {
        if self.program.black != black {
            self.program.black = black;
            self.bump_program();
        }
    }

    /// Show or clear the church logo standby screen.
    pub fn set_logo(&mut self, logo: bool) {
        if self.program.logo != logo {
            self.program.logo = logo;
            self.bump_program();
        }
    }

    /// Clear the audience output. This is distinct from black.
    pub fn clear_output(&mut self, cleared: bool) {
        if self.program.cleared != cleared {
            self.program.cleared = cleared;
            self.bump_program();
        }
    }

    /// Restore normal audience output by removing both black and clear.
    pub fn restore_output(&mut self) {
        if self.program.black || self.program.cleared {
            self.program.black = false;
            self.program.cleared = false;
            self.bump_program();
        }
    }

    /// Set or clear a transition override for Program changes.
    ///
    /// # Errors
    ///
    /// Returns a validation error for an unsupported duration.
    pub fn set_transition_override(
        &mut self,
        transition: Option<Transition>,
    ) -> Result<(), ContentError> {
        if let Some(transition) = &transition {
            transition.validate()?;
        }
        self.transition_override = transition;
        Ok(())
    }

    /// Replace the Preview snapshot after the library document changed while
    /// keeping the selected slide when it still exists.
    ///
    /// # Errors
    ///
    /// Returns a validation error for an invalid presentation.
    pub fn refresh_preview(
        &mut self,
        presentation: &Presentation,
        theme: &Theme,
    ) -> Result<(), ContentError> {
        presentation.validate()?;
        let previous = self.preview.slide_id.clone();
        let previous_index = self.preview.slide_index;
        self.preview_presentation = Some(presentation.clone());
        self.preview_theme = theme.clone();
        self.preview_media = None;
        self.preview.presentation_id = Some(presentation.id.clone());
        self.preview.slide_count = presentation.slides.len();
        let index = previous
            .as_deref()
            .and_then(|id| presentation.slide_index(id))
            .or_else(|| previous_index.map(|index| index.min(presentation.slides.len() - 1)))
            .unwrap_or(0);
        self.preview.slide_id = presentation.slides.get(index).map(|slide| slide.id.clone());
        self.preview.slide_index = presentation.slides.get(index).map(|_| index);
        Ok(())
    }

    fn bump_program(&mut self) {
        self.program.revision = self.program.revision.wrapping_add(1);
    }
}

fn step_visible(presentation: &Presentation, current: usize, delta: i32) -> Option<usize> {
    if delta == 0 {
        return Some(current);
    }
    let mut index = current;
    let mut remaining = delta.unsigned_abs() as usize;
    while remaining > 0 {
        if delta > 0 {
            index = index.checked_add(1)?;
            if index >= presentation.slides.len() {
                return None;
            }
        } else {
            index = index.checked_sub(1)?;
        }
        if !presentation.slides[index].hidden {
            remaining -= 1;
        }
    }
    Some(index)
}

// ---------------------------------------------------------------------------
// Outputs
// ---------------------------------------------------------------------------

/// Role of an output window.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OutputRole {
    /// Fullscreen audience output.
    Audience,
    /// Presenter/stage monitor.
    Stage,
}

impl OutputRole {
    /// Stable identifier.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Audience => "audience",
            Self::Stage => "stage",
        }
    }

    /// Operator-facing label.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Audience => "Audience",
            Self::Stage => "Stage",
        }
    }
}

/// Output resolution override.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct OutputResolution {
    /// Pixel width.
    pub width: u32,
    /// Pixel height.
    pub height: u32,
}

impl OutputResolution {
    /// Standard 1920 × 1080.
    pub const FULL_HD: Self = Self {
        width: 1920,
        height: 1080,
    };
    /// Standard 1280 × 720.
    pub const HD: Self = Self {
        width: 1280,
        height: 720,
    };

    /// Validate reasonable dimensions.
    ///
    /// # Errors
    ///
    /// Returns [`ContentError::Invalid`] for zero or enormous sizes.
    pub fn validate(&self) -> Result<(), ContentError> {
        if self.width == 0 || self.height == 0 {
            return Err(invalid("output resolution must be positive"));
        }
        if self.width > 16_384 || self.height > 16_384 {
            return Err(invalid("output resolution is too large"));
        }
        Ok(())
    }

    /// Aspect ratio as a floating-point value.
    #[must_use]
    pub fn ratio(self) -> f32 {
        self.width as f32 / self.height.max(1) as f32
    }
}

/// Output aspect-ratio policy.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AspectRatio {
    /// Use the selected output resolution.
    Native,
    /// 16:9.
    Ratio16x9,
    /// 16:10.
    Ratio16x10,
    /// 4:3.
    Ratio4x3,
    /// Custom ratio.
    Custom {
        /// Numerator.
        width: u16,
        /// Denominator.
        height: u16,
    },
}

impl AspectRatio {
    /// Numeric ratio for a base size, when the policy specifies one.
    #[must_use]
    pub const fn numeric(self) -> Option<(u32, u32)> {
        match self {
            Self::Native => None,
            Self::Ratio16x9 => Some((16, 9)),
            Self::Ratio16x10 => Some((16, 10)),
            Self::Ratio4x3 => Some((4, 3)),
            Self::Custom { width, height } => Some((width as u32, height as u32)),
        }
    }

    /// Compute a canvas inside `width × height` that satisfies the policy,
    /// preserving the requested ratio and leaving letterbox bars around it.
    #[must_use]
    pub fn fit_into(self, width: u32, height: u32) -> CanvasFit {
        let Some((ratio_w, ratio_h)) = self.numeric().filter(|(w, h)| *w > 0 && *h > 0) else {
            return CanvasFit {
                full_width: width,
                full_height: height,
                canvas_x: 0,
                canvas_y: 0,
                canvas_width: width,
                canvas_height: height,
            };
        };
        let target = ratio_w as f32 / ratio_h as f32;
        let display_ratio = width as f32 / height.max(1) as f32;
        if display_ratio > target {
            let canvas_width = ((height as f32) * target).round() as u32;
            let x = (width.saturating_sub(canvas_width)) / 2;
            CanvasFit {
                full_width: width,
                full_height: height,
                canvas_x: x,
                canvas_y: 0,
                canvas_width: canvas_width.min(width),
                canvas_height: height,
            }
        } else {
            let canvas_height = ((width as f32) / target).round() as u32;
            let y = (height.saturating_sub(canvas_height)) / 2;
            CanvasFit {
                full_width: width,
                full_height: height,
                canvas_x: 0,
                canvas_y: y,
                canvas_width: width,
                canvas_height: canvas_height.min(height),
            }
        }
    }
}

/// Canvas rectangle inside a physical output surface.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct CanvasFit {
    /// Full output width.
    pub full_width: u32,
    /// Full output height.
    pub full_height: u32,
    /// Canvas left offset.
    pub canvas_x: u32,
    /// Canvas top offset.
    pub canvas_y: u32,
    /// Canvas width.
    pub canvas_width: u32,
    /// Canvas height.
    pub canvas_height: u32,
}

/// A display known to the output manager.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Display {
    /// Platform identifier.
    pub id: String,
    /// Display name.
    pub name: String,
    /// Physical width.
    pub width: u32,
    /// Physical height.
    pub height: u32,
    /// Left edge in virtual desktop coordinates.
    pub x: i32,
    /// Top edge in virtual desktop coordinates.
    pub y: i32,
    /// Scale factor when reported.
    pub scale_factor: Option<f32>,
    /// Whether this is the primary display.
    pub primary: bool,
    /// Whether the display is currently connected.
    pub connected: bool,
}

/// Output window assigned to a display.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct OutputAssignment {
    /// Stable assignment identifier.
    pub id: String,
    /// Display the window belongs to.
    pub display_id: String,
    /// Audience or stage role.
    pub role: OutputRole,
    /// Whether the operator enabled this output.
    pub enabled: bool,
    /// Fullscreen audience window policy.
    pub fullscreen: bool,
    /// Optional resolution override.
    pub resolution: Option<OutputResolution>,
    /// Aspect-ratio policy.
    pub aspect_ratio: AspectRatio,
}

/// A change observed while refreshing displays.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum OutputEvent {
    /// A display was connected.
    DisplayConnected {
        /// Display identifier.
        display_id: String,
    },
    /// A display was disconnected. Its assignments are retained and become
    /// eligible for automatic recovery when the display returns.
    DisplayDisconnected {
        /// Display identifier.
        display_id: String,
        /// Assignments that are no longer active.
        affected_assignments: Vec<String>,
    },
    /// A previously disconnected display returned and its assignments resumed.
    DisplayRecovered {
        /// Display identifier.
        display_id: String,
        /// Assignments that resumed.
        assignment_ids: Vec<String>,
    },
}

/// Output state included in the content read model.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct OutputManager {
    /// Known displays, including recently disconnected ones.
    pub displays: Vec<Display>,
    /// Configured output windows.
    pub assignments: Vec<OutputAssignment>,
}

impl OutputManager {
    /// Refresh the known display list, preserving assignments and returning
    /// connection, disconnection and recovery events.
    pub fn refresh_displays(&mut self, detected: &[Display]) -> Vec<OutputEvent> {
        let now: HashSet<&str> = detected.iter().map(|display| display.id.as_str()).collect();
        let mut events = Vec::new();
        // Mark displays that vanished before processing incoming displays so
        // a reconnect can emit both a recovery event and reuse its assignment.
        for display in &mut self.displays {
            let present = now.contains(display.id.as_str());
            if display.connected && !present {
                display.connected = false;
                let affected = self
                    .assignments
                    .iter()
                    .filter(|assignment| assignment.display_id == display.id)
                    .map(|assignment| assignment.id.clone())
                    .collect();
                events.push(OutputEvent::DisplayDisconnected {
                    display_id: display.id.clone(),
                    affected_assignments: affected,
                });
            }
        }
        for incoming in detected {
            if let Some(existing) = self
                .displays
                .iter_mut()
                .find(|display| display.id == incoming.id)
            {
                let was_down = !existing.connected;
                *existing = incoming.clone();
                existing.connected = true;
                if was_down {
                    let assignment_ids = self
                        .assignments
                        .iter()
                        .filter(|assignment| assignment.display_id == existing.id)
                        .map(|assignment| assignment.id.clone())
                        .collect::<Vec<String>>();
                    if !assignment_ids.is_empty() {
                        events.push(OutputEvent::DisplayRecovered {
                            display_id: existing.id.clone(),
                            assignment_ids,
                        });
                    }
                }
            } else {
                let mut display = incoming.clone();
                display.connected = true;
                let id = display.id.clone();
                self.displays.push(display);
                events.push(OutputEvent::DisplayConnected { display_id: id });
            }
        }
        // Preserve order while deduplicating events for displays that were
        // already disconnected and reported again.
        events
    }

    /// Assign a display to an output role.
    ///
    /// # Errors
    ///
    /// Returns a not-found or validation error.
    pub fn assign(
        &mut self,
        display_id: &str,
        role: OutputRole,
        resolution: Option<OutputResolution>,
        aspect_ratio: AspectRatio,
        fullscreen: bool,
    ) -> Result<String, ContentError> {
        if !self.displays.iter().any(|display| display.id == display_id) {
            return Err(not_found(format!("display {display_id}")));
        }
        if let Some(resolution) = resolution {
            resolution.validate()?;
        }
        if let AspectRatio::Custom { width, height } = aspect_ratio
            && (width == 0 || height == 0)
        {
            return Err(invalid("custom aspect ratio must be positive"));
        }
        let assignment = OutputAssignment {
            id: crate::presentation::new_id("out"),
            display_id: display_id.to_owned(),
            role,
            enabled: true,
            fullscreen,
            resolution,
            aspect_ratio,
        };
        let id = assignment.id.clone();
        self.assignments.push(assignment);
        Ok(id)
    }

    /// Remove an assignment.
    ///
    /// # Errors
    ///
    /// Returns a not-found error.
    pub fn unassign(&mut self, assignment_id: &str) -> Result<(), ContentError> {
        let before = self.assignments.len();
        self.assignments
            .retain(|assignment| assignment.id != assignment_id);
        if self.assignments.len() == before {
            return Err(not_found(format!("output assignment {assignment_id}")));
        }
        Ok(())
    }

    /// Enable or disable an assignment.
    ///
    /// # Errors
    ///
    /// Returns a not-found error.
    pub fn set_assignment_enabled(
        &mut self,
        assignment_id: &str,
        enabled: bool,
    ) -> Result<(), ContentError> {
        let assignment = self
            .assignments
            .iter_mut()
            .find(|assignment| assignment.id == assignment_id)
            .ok_or_else(|| not_found(format!("output assignment {assignment_id}")))?;
        assignment.enabled = enabled;
        Ok(())
    }

    /// Change resolution for an assignment.
    ///
    /// # Errors
    ///
    /// Returns a not-found or validation error.
    pub fn set_assignment_resolution(
        &mut self,
        assignment_id: &str,
        resolution: Option<OutputResolution>,
    ) -> Result<(), ContentError> {
        if let Some(resolution) = resolution {
            resolution.validate()?;
        }
        let assignment = self
            .assignments
            .iter_mut()
            .find(|assignment| assignment.id == assignment_id)
            .ok_or_else(|| not_found(format!("output assignment {assignment_id}")))?;
        assignment.resolution = resolution;
        Ok(())
    }

    /// Change aspect-ratio policy for an assignment.
    ///
    /// # Errors
    ///
    /// Returns a not-found or validation error.
    pub fn set_assignment_aspect_ratio(
        &mut self,
        assignment_id: &str,
        aspect_ratio: AspectRatio,
    ) -> Result<(), ContentError> {
        if let AspectRatio::Custom { width, height } = aspect_ratio
            && (width == 0 || height == 0)
        {
            return Err(invalid("custom aspect ratio must be positive"));
        }
        let assignment = self
            .assignments
            .iter_mut()
            .find(|assignment| assignment.id == assignment_id)
            .ok_or_else(|| not_found(format!("output assignment {assignment_id}")))?;
        assignment.aspect_ratio = aspect_ratio;
        Ok(())
    }

    /// Set fullscreen policy for an assignment.
    ///
    /// # Errors
    ///
    /// Returns a not-found error.
    pub fn set_assignment_fullscreen(
        &mut self,
        assignment_id: &str,
        fullscreen: bool,
    ) -> Result<(), ContentError> {
        let assignment = self
            .assignments
            .iter_mut()
            .find(|assignment| assignment.id == assignment_id)
            .ok_or_else(|| not_found(format!("output assignment {assignment_id}")))?;
        assignment.fullscreen = fullscreen;
        Ok(())
    }

    /// Enabled assignments whose displays are currently connected.
    #[must_use]
    pub fn active_assignments(&self) -> Vec<&OutputAssignment> {
        self.assignments
            .iter()
            .filter(|assignment| {
                assignment.enabled
                    && self
                        .displays
                        .iter()
                        .any(|display| display.id == assignment.display_id && display.connected)
            })
            .collect()
    }

    /// Resolve the physical dimensions and canvas fit of an assignment.
    #[must_use]
    pub fn surface_for(&self, assignment: &OutputAssignment) -> Option<OutputSurface> {
        let display = self
            .displays
            .iter()
            .find(|display| display.id == assignment.display_id && display.connected)?;
        let resolution = assignment.resolution.unwrap_or(OutputResolution {
            width: display.width,
            height: display.height,
        });
        let fit = assignment
            .aspect_ratio
            .fit_into(resolution.width, resolution.height);
        Some(OutputSurface {
            assignment_id: assignment.id.clone(),
            display_id: display.id.clone(),
            role: assignment.role,
            fullscreen: assignment.fullscreen,
            resolution,
            aspect_ratio: assignment.aspect_ratio,
            fit,
        })
    }

    /// Build a window plan for every active assignment. Program revision is
    /// embedded so an output window can detect stale frames.
    #[must_use]
    pub fn output_plans(&self, runtime: &PreviewProgram) -> Vec<OutputPlan> {
        let mut plans = Vec::new();
        for assignment in self.active_assignments() {
            let Some(surface) = self.surface_for(assignment) else {
                continue;
            };
            let content = match assignment.role {
                OutputRole::Audience => OutputContent::Audience {
                    slide: runtime.program_slide().cloned(),
                    theme: runtime.program_theme().clone(),
                    black: runtime.program_state().black,
                    cleared: runtime.program_state().cleared,
                    transition: runtime.program_state().last_transition.clone(),
                },
                OutputRole::Stage => OutputContent::Stage {
                    current: runtime.program_slide().cloned(),
                    next: runtime.program_next_slide().cloned(),
                    theme: runtime.program_theme().clone(),
                    audience_black: runtime.program_state().black,
                    audience_cleared: runtime.program_state().cleared,
                    revision: runtime.program_state().revision,
                },
            };
            plans.push(OutputPlan {
                surface,
                content,
                program_revision: runtime.program_state().revision,
            });
        }
        plans
    }
}

/// Resolved output surface.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OutputSurface {
    /// Assignment identifier.
    pub assignment_id: String,
    /// Display identifier.
    pub display_id: String,
    /// Output role.
    pub role: OutputRole,
    /// Fullscreen policy.
    pub fullscreen: bool,
    /// Physical resolution.
    pub resolution: OutputResolution,
    /// Aspect-ratio policy applied to the canvas.
    pub aspect_ratio: AspectRatio,
    /// Content canvas within the physical surface.
    pub fit: CanvasFit,
}

/// Renderable content for one output window.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum OutputContent {
    /// Fullscreen audience slide or black/clear state.
    Audience {
        /// PresentationSlide on air.
        slide: Option<PresentationSlide>,
        /// Theme on air.
        theme: Theme,
        /// Audience black state.
        black: bool,
        /// Audience clear state.
        cleared: bool,
        /// Transition for the current slide.
        transition: Option<Transition>,
    },
    /// Stage monitor content with current and next slides.
    Stage {
        /// Current Program slide.
        current: Option<PresentationSlide>,
        /// Next visible Program slide.
        next: Option<PresentationSlide>,
        /// Deck theme.
        theme: Theme,
        /// Whether the audience output is black.
        audience_black: bool,
        /// Whether the audience output is cleared.
        audience_cleared: bool,
        /// Program revision.
        revision: u64,
    },
}

/// Complete plan for one output window.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct OutputPlan {
    /// Surface and assignment.
    pub surface: OutputSurface,
    /// Program content.
    pub content: OutputContent,
    /// Program revision this plan was built from.
    pub program_revision: u64,
}

impl OutputPlan {
    /// Whether this plan belongs to the supplied role.
    #[must_use]
    pub const fn is_role(&self, role: OutputRole) -> bool {
        matches!(
            (&self.surface.role, role),
            (OutputRole::Audience, OutputRole::Audience) | (OutputRole::Stage, OutputRole::Stage)
        )
    }
}

/// Build a stage/audience frame from a Program state without requiring an
/// assigned output. Useful for a preview of an output window.
#[must_use]
pub fn audience_content(runtime: &PreviewProgram) -> OutputContent {
    OutputContent::Audience {
        slide: runtime.program_slide().cloned(),
        theme: runtime.program_theme().clone(),
        black: runtime.program_state().black,
        cleared: runtime.program_state().cleared,
        transition: runtime.program_state().last_transition.clone(),
    }
}

/// Helper to describe a transition in operator language.
#[must_use]
pub fn transition_label(transition: &Transition) -> String {
    match transition.kind {
        TransitionKind::None => "Cut".to_owned(),
        kind => format!("{} · {} ms", kind.label(), transition.duration_ms),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::presentation::{Bounds, Element, PresentationSlide, TextStyle};

    fn presentation() -> Presentation {
        let mut presentation = Presentation::new("Deck");
        let mut second = PresentationSlide::new("Two");
        second.elements.push(Element::text(
            "Second",
            Bounds::new(100.0, 100.0, 800.0, 300.0),
            TextStyle::default(),
        ));
        let mut third = PresentationSlide::new("Hidden");
        third.hidden = true;
        let mut fourth = PresentationSlide::new("Four");
        fourth.transition = Transition {
            kind: TransitionKind::SlideLeft,
            duration_ms: 250,
        };
        presentation.slides.extend([second, third, fourth]);
        presentation
    }

    fn runtime() -> PreviewProgram {
        let mut runtime = PreviewProgram::default();
        let presentation = presentation();
        runtime
            .load_preview(&presentation, &builtin_themes()[0])
            .expect("load");
        runtime
    }

    #[test]
    fn preview_and_program_are_independent() {
        let mut runtime = runtime();
        runtime.send_preview_to_program().expect("send");
        assert_eq!(runtime.program_slide().expect("live").name, "Slide 1");
        runtime.select_preview_index(1).expect("preview");
        assert_eq!(runtime.preview_slide().expect("preview").name, "Two");
        // Preview changed, Program did not.
        assert_eq!(runtime.program_slide().expect("live").name, "Slide 1");
        runtime.program_next().expect("next");
        assert_eq!(runtime.program_slide().expect("live").name, "Two");
        // Program changed, Preview did not.
        assert_eq!(runtime.preview_slide().expect("preview").name, "Two");
        runtime.select_preview_index(0).expect("preview");
        runtime.send_preview_to_program().expect("send");
        assert_eq!(runtime.program_slide().expect("live").name, "Slide 1");
        runtime.program_next().expect("next");
        assert_eq!(runtime.program_slide().expect("live").name, "Two");
        // Hidden slide is skipped.
        runtime.program_next().expect("next");
        assert_eq!(runtime.program_slide().expect("live").name, "Four");
        assert_eq!(
            runtime.program_state().last_transition,
            Some(Transition {
                kind: TransitionKind::SlideLeft,
                duration_ms: 250
            })
        );
        runtime.program_previous().expect("previous");
        assert_eq!(runtime.program_slide().expect("live").name, "Two");
    }

    #[test]
    fn black_clear_restore_and_revision_tracking() {
        let mut runtime = runtime();
        runtime.send_preview_to_program().expect("send");
        let revision = runtime.program_state().revision;
        runtime.set_black(true);
        assert!(runtime.program_state().black);
        assert_eq!(runtime.program_state().revision, revision + 1);
        runtime.clear_output(true);
        assert!(runtime.program_state().cleared);
        runtime.restore_output();
        assert!(!runtime.program_state().black);
        assert!(!runtime.program_state().cleared);
        runtime.set_black(true);
        runtime.set_black(true);
        assert_eq!(runtime.program_state().revision, revision + 4);
    }

    #[test]
    fn refresh_preview_keeps_selection_and_survives_edits() {
        let mut runtime = runtime();
        runtime.select_preview_index(1).expect("select");
        runtime.send_preview_to_program().expect("send");
        let mut edited = presentation();
        edited.slides[1].name = "Edited".to_owned();
        runtime
            .refresh_preview(&edited, &builtin_themes()[0])
            .expect("refresh");
        assert_eq!(runtime.preview_slide().expect("preview").name, "Edited");
        // Program still has the sent snapshot.
        assert_eq!(runtime.program_slide().expect("live").name, "Two");
    }

    #[test]
    fn display_disconnect_and_recovery_preserve_assignments() {
        let mut manager = OutputManager::default();
        let display = Display {
            id: "display-1".to_owned(),
            name: "Projector".to_owned(),
            width: 1920,
            height: 1080,
            x: 0,
            y: 0,
            scale_factor: Some(1.0),
            primary: false,
            connected: false,
        };
        let connected = manager.refresh_displays(std::slice::from_ref(&display));
        assert!(matches!(connected[0], OutputEvent::DisplayConnected { .. }));
        let assignment = manager
            .assign(
                "display-1",
                OutputRole::Audience,
                Some(OutputResolution::HD),
                AspectRatio::Ratio16x9,
                true,
            )
            .expect("assign");
        assert_eq!(manager.active_assignments().len(), 1);
        let disconnected = manager.refresh_displays(&[]);
        assert!(matches!(
            disconnected[0],
            OutputEvent::DisplayDisconnected { .. }
        ));
        assert_eq!(manager.active_assignments().len(), 0);
        assert_eq!(manager.assignments.len(), 1);
        let recovered = manager.refresh_displays(&[display]);
        assert!(matches!(recovered[0], OutputEvent::DisplayRecovered { .. }));
        assert_eq!(manager.active_assignments().len(), 1);
        assert_eq!(manager.active_assignments()[0].id, assignment);
    }

    #[test]
    fn output_plans_cover_audience_and_stage_with_same_revision() {
        let mut runtime = runtime();
        runtime.select_preview_index(1).expect("select");
        runtime.send_preview_to_program().expect("send");
        let mut manager = OutputManager::default();
        let mut display = Display {
            id: "display-1".to_owned(),
            name: "Projector".to_owned(),
            width: 1920,
            height: 1080,
            x: 0,
            y: 0,
            scale_factor: None,
            primary: true,
            connected: false,
        };
        manager.refresh_displays(std::slice::from_ref(&display));
        manager
            .assign(
                "display-1",
                OutputRole::Audience,
                None,
                AspectRatio::Ratio16x9,
                true,
            )
            .expect("assign audience");
        display.id = "display-2".to_owned();
        display.name = "Stage".to_owned();
        manager.refresh_displays(&[
            Display {
                id: "display-1".to_owned(),
                name: "Projector".to_owned(),
                width: 1920,
                height: 1080,
                x: 0,
                y: 0,
                scale_factor: None,
                primary: true,
                connected: true,
            },
            display,
        ]);
        manager
            .assign(
                "display-2",
                OutputRole::Stage,
                None,
                AspectRatio::Native,
                false,
            )
            .expect("assign stage");
        let plans = manager.output_plans(&runtime);
        assert_eq!(plans.len(), 2);
        assert!(
            plans
                .iter()
                .all(|plan| plan.program_revision == runtime.program_state().revision)
        );
        let stage = plans
            .iter()
            .find(|plan| plan.is_role(OutputRole::Stage))
            .expect("stage");
        match &stage.content {
            OutputContent::Stage { current, next, .. } => {
                assert_eq!(current.as_ref().expect("current").name, "Two");
                assert_eq!(next.as_ref().expect("next").name, "Four");
            }
            _ => panic!("expected stage content"),
        }
    }

    #[test]
    fn aspect_ratio_fit_letterboxes() {
        let fit = AspectRatio::Ratio4x3.fit_into(1920, 1080);
        assert_eq!(fit.canvas_height, 1080);
        assert_eq!(fit.canvas_width, 1440);
        assert_eq!(fit.canvas_x, 240);
        let native = AspectRatio::Native.fit_into(1280, 800);
        assert_eq!(native.canvas_width, 1280);
        assert_eq!(native.canvas_height, 800);
    }
}
