//! Slide Settings: the global and per-content-kind presentation style sheet.
//!
//! This is deliberately a different concept from [`crate::PresentationSlide`]
//! (a slide inside a presentation document). Slide Settings controls how
//! projected service content is styled:
//!
//! * `global` overrides apply to all projected content;
//! * `bible` and `songs` overrides layer independently on top of the global
//!   values, matching the original app's independent slide-settings scopes;
//! * the original app's main-zone defaults are Bible 120 px and Songs 100 px
//!   until the operator customises that scope.
//!
//! Overrides live in workspace metadata, not in the theme library, so editing
//! one scope never restyles another scope or creates a theme preset.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::error::{ContentError, invalid};
use crate::lyric_motion::LyricMotionSettings;
use crate::presentation::{
    Background, BandPlacement, Color, HorizontalAlign, TextOutline, TextShadow, TextStyle, Theme,
    VerticalAlign,
};
use crate::safe_area::SafeAreaMargins;

/// The content kind whose Slide Settings are being edited.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum SlideSettingsScope {
    /// All projected content.
    #[default]
    Global,
    /// Bible/scripture slides.
    Bible,
    /// Song slides.
    Songs,
}

impl SlideSettingsScope {
    /// All scopes in selector order.
    pub const ALL: [Self; 3] = [Self::Global, Self::Bible, Self::Songs];

    /// Stable identifier.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Global => "global",
            Self::Bible => "bible",
            Self::Songs => "songs",
        }
    }

    /// Operator-facing label matching the original Slide settings sheet.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Global => "All content",
            Self::Bible => "Bible slides",
            Self::Songs => "Song slides",
        }
    }

    /// Short label used in compact segmented controls.
    #[must_use]
    pub const fn short_label(self) -> &'static str {
        match self {
            Self::Global => "All",
            Self::Bible => "Bible",
            Self::Songs => "Songs",
        }
    }

    /// Parse a stable identifier.
    #[must_use]
    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "global" | "all" => Some(Self::Global),
            "bible" => Some(Self::Bible),
            "songs" | "song" => Some(Self::Songs),
            _ => None,
        }
    }
}

/// Text case applied to projected text.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum TextTransform {
    /// Render exactly as typed.
    #[default]
    None,
    /// Render in uppercase.
    Uppercase,
    /// Render in lowercase.
    Lowercase,
    /// Capitalise the first letter of each word.
    Capitalize,
}

impl TextTransform {
    /// Stable identifier.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::None => "none",
            Self::Uppercase => "uppercase",
            Self::Lowercase => "lowercase",
            Self::Capitalize => "capitalize",
        }
    }

    /// Operator-facing label.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::None => "As typed",
            Self::Uppercase => "UPPERCASE",
            Self::Lowercase => "lowercase",
            Self::Capitalize => "Capitalise",
        }
    }

    /// Parse a stable identifier.
    #[must_use]
    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "none" => Some(Self::None),
            "uppercase" => Some(Self::Uppercase),
            "lowercase" => Some(Self::Lowercase),
            "capitalize" => Some(Self::Capitalize),
            _ => None,
        }
    }

    /// Apply the transform to text for rendering.
    #[must_use]
    pub fn apply(self, text: &str) -> String {
        match self {
            Self::None => text.to_owned(),
            Self::Uppercase => text.to_uppercase(),
            Self::Lowercase => text.to_lowercase(),
            Self::Capitalize => text
                .split_whitespace()
                .map(|word| {
                    let mut characters = word.chars();
                    match characters.next() {
                        Some(first) => {
                            first.to_uppercase().collect::<String>() + characters.as_str()
                        }
                        None => String::new(),
                    }
                })
                .collect::<Vec<_>>()
                .join(" "),
        }
    }
}

/// Partial Slide Settings overrides. Every field is optional so unedited
/// properties continue to follow the active base theme.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct SlideStyleOverrides {
    /// Main font family.
    pub font_family: Option<String>,
    /// Main text size in canonical logical pixels.
    pub main_size: Option<f32>,
    /// Bold projected text.
    pub bold: Option<bool>,
    /// Main text colour.
    pub text_color: Option<Color>,
    /// Top-band accent colour.
    pub accent_color: Option<Color>,
    /// Main text horizontal alignment.
    pub align: Option<HorizontalAlign>,
    /// Main text vertical alignment.
    pub vertical_align: Option<VerticalAlign>,
    /// Show the top title band.
    pub show_top_band: Option<bool>,
    /// Show the bottom footer band.
    pub show_bottom_band: Option<bool>,
    /// Top-band text size.
    pub top_band_size: Option<f32>,
    /// Bottom-band text size.
    pub bottom_band_size: Option<f32>,
    /// Main text case transform.
    pub text_transform: Option<TextTransform>,
    /// Main line-height multiplier.
    pub line_height: Option<f32>,
    /// Main letter spacing in canonical logical pixels.
    pub letter_spacing: Option<f32>,
    /// Enable the projected text shadow.
    pub text_shadow: Option<bool>,
    /// Font weight (400/600/700/800/900).
    pub font_weight: Option<u16>,
    /// Italic main text.
    pub italic: Option<bool>,
    /// Shadow colour for projected text.
    pub shadow_color: Option<Color>,
    /// Top/bottom band placement (`edges` or `grouped`).
    pub band_placement: Option<BandPlacement>,
    /// Dark overlay opacity over the background (0..=1).
    pub scrim_opacity: Option<f32>,
    /// Background blur amount in design pixels (0..=40).
    pub blur_amount: Option<f32>,
    /// Optional background override.
    pub background: Option<Background>,
    /// Clear the background override and fall back to the theme default.
    #[serde(default)]
    pub clear_background: bool,
    /// Clear a safe-area override so the theme/default margins return.
    #[serde(default)]
    pub reset_safe_margins: bool,
    /// Optional safe-area margins override.
    pub safe_margins: Option<SafeAreaMargins>,
    /// Optional lyric motion override.
    pub lyric_motion: Option<LyricMotionSettings>,
    /// Optional lower-third layout flag.
    pub lower_third_style: Option<bool>,
}

impl SlideStyleOverrides {
    /// Whether no property is overridden.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        *self == Self::default()
    }

    /// Validate every supplied override.
    ///
    /// # Errors
    ///
    /// Returns [`ContentError::Invalid`] for sizes or spacing outside the
    /// original sheet's supported ranges.
    pub fn validate(&self) -> Result<(), ContentError> {
        if let Some(family) = &self.font_family
            && family.trim().is_empty()
        {
            return Err(invalid("slide settings font family must not be empty"));
        }
        if let Some(size) = self.main_size
            && (!size.is_finite() || !(8.0..=200.0).contains(&size))
        {
            return Err(invalid("main text size must be between 8 and 200"));
        }
        for (label, size) in [
            ("top band", self.top_band_size),
            ("bottom band", self.bottom_band_size),
        ] {
            if let Some(size) = size
                && (!size.is_finite() || !(8.0..=70.0).contains(&size))
            {
                return Err(invalid(format!("{label} size must be between 8 and 70")));
            }
        }
        if let Some(line_height) = self.line_height
            && (!line_height.is_finite() || !(0.5..=4.0).contains(&line_height))
        {
            return Err(invalid("line height must be between 0.5 and 4.0"));
        }
        if let Some(spacing) = self.letter_spacing
            && (!spacing.is_finite() || spacing.abs() > 200.0)
        {
            return Err(invalid("letter spacing is out of range"));
        }
        if let Some(weight) = self.font_weight
            && !(100..=900).contains(&weight)
        {
            return Err(invalid("font weight is out of range"));
        }
        if let Some(scrim) = self.scrim_opacity
            && (!scrim.is_finite() || !(0.0..=1.0).contains(&scrim))
        {
            return Err(invalid("dark overlay opacity must be between 0 and 1"));
        }
        if let Some(blur) = self.blur_amount
            && (!blur.is_finite() || !(0.0..=40.0).contains(&blur))
        {
            return Err(invalid("background blur must be between 0 and 40"));
        }
        if let Some(margins) = self.safe_margins {
            margins.validate().map_err(|message| invalid(message))?;
        }
        if let Some(motion) = &self.lyric_motion {
            motion.validate().map_err(|message| invalid(message))?;
        }
        Ok(())
    }

    fn apply_to(&self, style: &mut SlideStyle) {
        if let Some(value) = &self.font_family {
            style.font_family = value.clone();
        }
        if let Some(value) = self.main_size {
            style.main_size = value;
        }
        if let Some(value) = self.bold {
            style.bold = value;
        }
        if let Some(value) = self.text_color {
            style.text_color = value;
        }
        if let Some(value) = self.accent_color {
            style.accent_color = value;
        }
        if let Some(value) = self.align {
            style.align = value;
        }
        if let Some(value) = self.vertical_align {
            style.vertical_align = value;
        }
        if let Some(value) = self.show_top_band {
            style.show_top_band = value;
        }
        if let Some(value) = self.show_bottom_band {
            style.show_bottom_band = value;
        }
        if let Some(value) = self.top_band_size {
            style.top_band_size = value;
        }
        if let Some(value) = self.bottom_band_size {
            style.bottom_band_size = value;
        }
        if let Some(value) = self.text_transform {
            style.text_transform = value;
        }
        if let Some(value) = self.line_height {
            style.line_height = value;
        }
        if let Some(value) = self.letter_spacing {
            style.letter_spacing = value;
        }
        if let Some(value) = self.text_shadow {
            style.text_shadow = value;
        }
        if let Some(value) = self.font_weight {
            style.font_weight = value;
            style.bold = value >= 600;
        }
        if let Some(value) = self.italic {
            style.italic = value;
        }
        if let Some(value) = self.shadow_color {
            style.shadow_color = value;
        }
        if let Some(value) = self.band_placement {
            style.band_placement = value;
        }
        if let Some(value) = self.scrim_opacity {
            style.scrim_opacity = value;
        }
        if let Some(value) = self.blur_amount {
            style.blur_amount = value;
        }
        if self.clear_background {
            style.background = None;
        } else if let Some(value) = &self.background {
            style.background = Some(value.clone());
        }
        if self.reset_safe_margins {
            style.safe_margins = SafeAreaMargins::default();
        } else if let Some(value) = self.safe_margins {
            style.safe_margins = value.normalized();
        }
        if let Some(value) = &self.lyric_motion {
            style.lyric_motion = value.clone().normalized();
        }
        if let Some(value) = self.lower_third_style {
            style.lower_third_style = value;
        }
    }
}

impl SlideStyleOverrides {
    fn merge_patch(&mut self, patch: &SlideStyleOverrides) {
        if let Some(value) = &patch.font_family { self.font_family = Some(value.clone()); }
        if let Some(value) = patch.main_size { self.main_size = Some(value); }
        if let Some(value) = patch.bold { self.bold = Some(value); }
        if let Some(value) = patch.text_color { self.text_color = Some(value); }
        if let Some(value) = patch.accent_color { self.accent_color = Some(value); }
        if let Some(value) = patch.align { self.align = Some(value); }
        if let Some(value) = patch.vertical_align { self.vertical_align = Some(value); }
        if let Some(value) = patch.show_top_band { self.show_top_band = Some(value); }
        if let Some(value) = patch.show_bottom_band { self.show_bottom_band = Some(value); }
        if let Some(value) = patch.top_band_size { self.top_band_size = Some(value); }
        if let Some(value) = patch.bottom_band_size { self.bottom_band_size = Some(value); }
        if let Some(value) = patch.text_transform { self.text_transform = Some(value); }
        if let Some(value) = patch.line_height { self.line_height = Some(value); }
        if let Some(value) = patch.letter_spacing { self.letter_spacing = Some(value); }
        if let Some(value) = patch.text_shadow { self.text_shadow = Some(value); }
        if let Some(value) = patch.font_weight { self.font_weight = Some(value); }
        if let Some(value) = patch.italic { self.italic = Some(value); }
        if let Some(value) = patch.shadow_color { self.shadow_color = Some(value); }
        if let Some(value) = patch.band_placement { self.band_placement = Some(value); }
        if let Some(value) = patch.scrim_opacity { self.scrim_opacity = Some(value); }
        if let Some(value) = patch.blur_amount { self.blur_amount = Some(value); }
        if patch.clear_background {
            self.background = None;
            self.clear_background = false;
        } else if let Some(value) = &patch.background {
            self.background = Some(value.clone());
        }
        if patch.reset_safe_margins {
            self.safe_margins = None;
            self.reset_safe_margins = false;
        } else if let Some(value) = patch.safe_margins {
            self.safe_margins = Some(value.normalized());
        }
        if let Some(value) = &patch.lyric_motion { self.lyric_motion = Some(value.clone().normalized()); }
        if let Some(value) = patch.lower_third_style { self.lower_third_style = Some(value); }
    }
}

/// Per-theme Bible/song partial overrides, matching Electron's
/// `themeSlideOverrides[themeId]` map. Each theme owns its section settings
/// independently so switching themes restores that theme's customisations.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase", default)]
pub struct ThemeScopeOverrides {
    pub bible: SlideStyleOverrides,
    pub songs: SlideStyleOverrides,
}

impl ThemeScopeOverrides {
    pub fn is_empty(&self) -> bool {
        self.bible.is_empty() && self.songs.is_empty()
    }
    pub fn scope(&self, scope: SlideSettingsScope) -> Option<&SlideStyleOverrides> {
        match scope {
            SlideSettingsScope::Bible if !self.bible.is_empty() => Some(&self.bible),
            SlideSettingsScope::Songs if !self.songs.is_empty() => Some(&self.songs),
            _ => None,
        }
    }
    fn scope_mut(&mut self, scope: SlideSettingsScope) -> Option<&mut SlideStyleOverrides> {
        match scope {
            SlideSettingsScope::Bible => Some(&mut self.bible),
            SlideSettingsScope::Songs => Some(&mut self.songs),
            SlideSettingsScope::Global => None,
        }
    }
}

/// Stored Slide Settings state.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct SlideSettings {
    /// Active base theme id.
    pub active_theme_id: String,
    /// Legacy all-content overrides (new global edits mutate the theme itself).
    #[serde(default)]
    pub global: SlideStyleOverrides,
    /// Legacy global Bible overrides (migrated into `theme_overrides`).
    #[serde(default)]
    pub bible: SlideStyleOverrides,
    /// Legacy global song overrides (migrated into `theme_overrides`).
    #[serde(default)]
    pub songs: SlideStyleOverrides,
    /// Per-theme Bible/song overrides keyed by theme id.
    #[serde(default)]
    pub theme_overrides: BTreeMap<String, ThemeScopeOverrides>,
}

impl SlideSettings {
    /// Create default settings for a theme.
    #[must_use]
    pub fn for_theme(theme_id: impl Into<String>) -> Self {
        Self {
            active_theme_id: theme_id.into(),
            ..Self::default()
        }
    }

    /// Validate all stored overrides.
    ///
    /// # Errors
    ///
    /// Returns a validation error from any scope.
    pub fn validate(&self) -> Result<(), ContentError> {
        if self.active_theme_id.trim().is_empty() {
            return Err(invalid("slide settings require an active theme"));
        }
        self.global.validate()?;
        self.bible.validate()?;
        self.songs.validate()?;
        for overrides in self.theme_overrides.values() {
            overrides.bible.validate()?;
            overrides.songs.validate()?;
        }
        Ok(())
    }

    /// Migrate legacy global Bible/song overrides onto the active theme.
    pub fn migrate_legacy_overrides(&mut self) {
        if self.theme_overrides.is_empty() && (!self.bible.is_empty() || !self.songs.is_empty()) {
            let entry = self.theme_overrides.entry(self.active_theme_id.clone()).or_default();
            entry.bible = std::mem::take(&mut self.bible);
            entry.songs = std::mem::take(&mut self.songs);
        }
    }

    pub fn overrides_for_theme(
        &self,
        theme_id: &str,
        scope: SlideSettingsScope,
    ) -> Option<&SlideStyleOverrides> {
        self.theme_overrides.get(theme_id).and_then(|entry| entry.scope(scope))
    }

    pub fn has_override(&self, theme_id: &str, scope: SlideSettingsScope) -> bool {
        match scope {
            SlideSettingsScope::Global => false,
            _ => self
                .theme_overrides
                .get(theme_id)
                .is_some_and(|entry| entry.scope(scope).is_some()),
        }
    }

    /// Update a scoped override for one specific theme.
    pub fn update_for_theme(
        &mut self,
        theme_id: &str,
        scope: SlideSettingsScope,
        patch: &SlideStyleOverrides,
    ) -> Result<(), ContentError> {
        if scope == SlideSettingsScope::Global {
            return self.update(scope, patch);
        }
        patch.validate()?;
        let entry = self.theme_overrides.entry(theme_id.to_owned()).or_default();
        let target = entry.scope_mut(scope).expect("non-global scope");
        let mut next = target.clone();
        next.merge_patch(patch);
        *target = next;
        if entry.is_empty() {
            self.theme_overrides.remove(theme_id);
        }
        Ok(())
    }

    /// Reset one theme's Bible or song overrides only.
    pub fn reset_for_theme(&mut self, theme_id: &str, scope: SlideSettingsScope) {
        if scope == SlideSettingsScope::Global {
            return;
        }
        if let Some(entry) = self.theme_overrides.get_mut(theme_id) {
            match scope {
                SlideSettingsScope::Bible => entry.bible = SlideStyleOverrides::default(),
                SlideSettingsScope::Songs => entry.songs = SlideStyleOverrides::default(),
                SlideSettingsScope::Global => {}
            }
            if entry.is_empty() {
                self.theme_overrides.remove(theme_id);
            }
        }
    }

    /// Overrides for a scope.
    #[must_use]
    pub fn overrides(&self, scope: SlideSettingsScope) -> &SlideStyleOverrides {
        match scope {
            SlideSettingsScope::Global => &self.global,
            SlideSettingsScope::Bible => &self.bible,
            SlideSettingsScope::Songs => &self.songs,
        }
    }

    /// Mutate a scope's overrides.
    ///
    /// # Errors
    ///
    /// Returns [`ContentError::Invalid`] if the resulting overrides are
    /// invalid.
    pub fn update(
        &mut self,
        scope: SlideSettingsScope,
        patch: &SlideStyleOverrides,
    ) -> Result<(), ContentError> {
        patch.validate()?;
        let target = match scope {
            SlideSettingsScope::Global => &mut self.global,
            SlideSettingsScope::Bible => &mut self.bible,
            SlideSettingsScope::Songs => &mut self.songs,
        };
        let mut next = target.clone();
        next.merge_patch(patch);
        *target = next;
        Ok(())
    }

    /// Reset a scope to the base theme.
    pub fn reset(&mut self, scope: SlideSettingsScope) {
        let theme_id = self.active_theme_id.clone();
        self.reset_for_theme(&theme_id, scope);
        match scope {
            SlideSettingsScope::Global => self.global = SlideStyleOverrides::default(),
            SlideSettingsScope::Bible => self.bible = SlideStyleOverrides::default(),
            SlideSettingsScope::Songs => self.songs = SlideStyleOverrides::default(),
        }
    }

    /// Build the effective Theme for a scope: the applied theme's own settings
    /// plus its per-theme Bible/song overrides. Global uses the theme itself.
    pub fn resolve_theme(&self, theme: &Theme, scope: SlideSettingsScope) -> Theme {
        let mut effective = theme.clone();
        let legacy_global = self.global.clone();
        let legacy_scope = match scope {
            SlideSettingsScope::Bible => self.bible.clone(),
            SlideSettingsScope::Songs => self.songs.clone(),
            SlideSettingsScope::Global => SlideStyleOverrides::default(),
        };
        let scoped = self.overrides_for_theme(&theme.id, scope).cloned();
        let style = effective_style_from_theme(&effective, scope);
        let mut style = style;
        legacy_global.apply_to(&mut style);
        if scope != SlideSettingsScope::Global {
            legacy_scope.apply_to(&mut style);
            if let Some(scoped) = scoped {
                scoped.apply_to(&mut style);
            }
        }
        apply_style_to_theme(&mut effective, &style);
        effective.safe_margins = style.safe_margins;
        effective.lyric_motion = style.lyric_motion;
        effective
    }

    /// Resolve the effective style for one scope.
    #[must_use]
    pub fn resolve(&self, theme: &Theme, scope: SlideSettingsScope) -> SlideStyle {
        let effective = self.resolve_theme(theme, scope);
        SlideStyle::from_resolved_theme(&effective)
    }
}

/// Resolved styles for every Slide Settings scope. UI projections use this to
/// show the values of the scope currently selected in the sheet.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SlideStyleSet {
    /// All-content style.
    pub global: SlideStyle,
    /// Bible-scoped style.
    pub bible: SlideStyle,
    /// Song-scoped style.
    pub songs: SlideStyle,
}

impl SlideStyleSet {
    /// Resolve all scopes from stored settings and a base theme.
    #[must_use]
    pub fn resolve(settings: &SlideSettings, theme: &Theme) -> Self {
        Self {
            global: settings.resolve(theme, SlideSettingsScope::Global),
            bible: settings.resolve(theme, SlideSettingsScope::Bible),
            songs: settings.resolve(theme, SlideSettingsScope::Songs),
        }
    }

    /// Style for one scope.
    #[must_use]
    pub const fn for_scope(&self, scope: SlideSettingsScope) -> &SlideStyle {
        match scope {
            SlideSettingsScope::Global => &self.global,
            SlideSettingsScope::Bible => &self.bible,
            SlideSettingsScope::Songs => &self.songs,
        }
    }
}

/// Fully resolved style for projected service content.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SlideStyle {
    /// Main font family.
    pub font_family: String,
    /// Main text size in canonical logical pixels.
    pub main_size: f32,
    /// Bold projected text.
    pub bold: bool,
    /// Numeric font weight (400/600/700/800/900).
    #[serde(default = "default_weight")]
    pub font_weight: u16,
    /// Italic main text.
    #[serde(default)]
    pub italic: bool,
    /// Main text colour.
    pub text_color: Color,
    /// Top-band accent colour.
    pub accent_color: Color,
    /// Main horizontal alignment.
    pub align: HorizontalAlign,
    /// Main vertical alignment.
    pub vertical_align: VerticalAlign,
    /// Show the top title band.
    pub show_top_band: bool,
    /// Show the bottom footer band.
    pub show_bottom_band: bool,
    /// Top-band text size.
    pub top_band_size: f32,
    /// Bottom-band text size.
    pub bottom_band_size: f32,
    /// Main text case transform.
    pub text_transform: TextTransform,
    /// Main line-height multiplier.
    pub line_height: f32,
    /// Main letter spacing.
    pub letter_spacing: f32,
    /// Enable projected text shadow.
    pub text_shadow: bool,
    /// Shadow colour.
    #[serde(default = "default_shadow")]
    pub shadow_color: Color,
    /// Top/bottom band placement.
    #[serde(default)]
    pub band_placement: BandPlacement,
    /// Background dark overlay opacity.
    #[serde(default = "default_scrim")]
    pub scrim_opacity: f32,
    /// Background blur amount in design pixels.
    #[serde(default)]
    pub blur_amount: f32,
    /// Optional background override for this scope.
    #[serde(default)]
    pub background: Option<Background>,
    /// Broadcast-safe margins.
    #[serde(default)]
    pub safe_margins: SafeAreaMargins,
    /// Lyric/scripture entrance motion.
    #[serde(default)]
    pub lyric_motion: LyricMotionSettings,
    /// Lower-third layout flag.
    #[serde(default)]
    pub lower_third_style: bool,
}

fn default_weight() -> u16 { 700 }
fn default_shadow() -> Color { Color::rgba(0, 0, 0, 204) }
fn default_scrim() -> f32 { 0.45 }

impl SlideStyle {
    /// Defaults for a theme and content scope.
    #[must_use]
    pub fn for_theme(theme: &Theme, scope: SlideSettingsScope) -> Self {
        let mut theme = theme.clone();
        if scope != SlideSettingsScope::Global {
            theme.body_size = match scope {
                SlideSettingsScope::Bible => 108.0,
                SlideSettingsScope::Songs => 100.0,
                SlideSettingsScope::Global => theme.body_size,
            };
        }
        Self::from_resolved_theme(&theme)
    }

    /// Build a style from an already scope-resolved theme (including per-theme
    /// overrides and global theme edits).
    #[must_use]
    pub fn from_resolved_theme(theme: &Theme) -> Self {
        let main_size = theme.body_size;
        let background = match &theme.background_url {
            Some(url) => Some(Background::Image {
                source: url.clone(),
                fit: crate::presentation::ImageFit::Cover,
                overlay: None,
            }),
            None => Some(theme.background.clone()),
        };
        Self {
            font_family: theme.font_family.clone(),
            main_size,
            bold: theme.font_weight >= 600,
            font_weight: theme.font_weight,
            italic: theme.italic,
            text_color: theme.foreground,
            accent_color: theme.accent,
            align: theme.align,
            vertical_align: theme.main_vertical_align,
            show_top_band: theme.show_top_zone,
            show_bottom_band: theme.show_bottom_zone,
            top_band_size: theme.top_font_size,
            bottom_band_size: theme.bottom_font_size,
            text_transform: theme.text_transform,
            line_height: theme.line_height.unwrap_or(1.25),
            letter_spacing: theme.letter_spacing_em * main_size,
            text_shadow: theme.shadow_color.a > 0,
            shadow_color: theme.shadow_color,
            band_placement: theme.band_placement,
            scrim_opacity: theme.scrim_opacity,
            blur_amount: theme.blur_amount,
            background,
            safe_margins: theme.safe_margins.normalized(),
            lyric_motion: theme.lyric_motion.clone().normalized(),
            lower_third_style: theme.lower_third_style,
        }
    }

    fn shadow(&self) -> Option<TextShadow> {
        self.text_shadow.then_some(TextShadow {
            color: self.shadow_color,
            offset_x: 0.0,
            offset_y: 4.0,
            blur: 14.0,
        })
    }

    /// Style for the main projected text band.
    #[must_use]
    pub fn main_text_style(&self) -> TextStyle {
        TextStyle {
            font_family: self.font_family.clone(),
            font_size: self.main_size,
            color: self.text_color,
            bold: self.bold || self.font_weight >= 600,
            italic: self.italic,
            underline: false,
            align: self.align,
            vertical_align: self.vertical_align,
            line_height: self.line_height,
            letter_spacing: self.letter_spacing,
            outline: None,
            shadow: self.shadow(),
            strikethrough: false,
            text_transform: self.text_transform,
            background_color: None,
            background_opacity: 0.0,
            padding: 0.0,
            wrap: true,
            auto_fit: true,
            radius: 0.0,
        }
    }

    /// Style for the top title/reference band.
    #[must_use]
    pub fn top_band_style(&self) -> TextStyle {
        TextStyle {
            font_family: self.font_family.clone(),
            font_size: self.top_band_size,
            color: self.accent_color,
            bold: true,
            italic: false,
            underline: false,
            align: HorizontalAlign::Center,
            vertical_align: VerticalAlign::Middle,
            line_height: 1.05,
            letter_spacing: self.top_band_size * 0.18,
            outline: None,
            shadow: self.shadow(),
            strikethrough: false,
            text_transform: TextTransform::Uppercase,
            background_color: None,
            background_opacity: 0.0,
            padding: 0.0,
            wrap: true,
            auto_fit: true,
            radius: 0.0,
        }
    }

    /// Style for the bottom footer band.
    #[must_use]
    pub fn bottom_band_style(&self) -> TextStyle {
        TextStyle {
            font_family: self.font_family.clone(),
            font_size: self.bottom_band_size,
            color: Color::rgba(255, 255, 255, 190),
            bold: true,
            italic: false,
            underline: false,
            align: HorizontalAlign::Center,
            vertical_align: VerticalAlign::Middle,
            line_height: 1.05,
            letter_spacing: self.bottom_band_size * 0.14,
            outline: None,
            shadow: self.shadow(),
            strikethrough: false,
            text_transform: TextTransform::Uppercase,
            background_color: None,
            background_opacity: 0.0,
            padding: 0.0,
            wrap: true,
            auto_fit: true,
            radius: 0.0,
        }
    }

    /// Transform the main text content according to the configured case.
    #[must_use]
    pub fn transform_main(&self, text: &str) -> String {
        self.text_transform.apply(text)
    }
}

impl TextStyle {
    /// Clone this style with an explicit outline decoration. Convenience for
    /// generated projected slides.
    #[must_use]
    pub fn with_outline(mut self, outline: Option<TextOutline>) -> Self {
        self.outline = outline;
        self
    }
}

/// Apply one Global-scope patch directly to a theme (Electron edits themes in
/// place for the "All content" scope).
pub fn apply_override_to_theme(theme: &Theme, patch: &SlideStyleOverrides) -> Result<Theme, ContentError> {
    patch.validate()?;
    let mut style = SlideStyle::for_theme(theme, SlideSettingsScope::Global);
    patch.apply_to(&mut style);
    let mut updated = theme.clone();
    apply_style_to_theme(&mut updated, &style);
    updated.validate()?;
    Ok(updated)
}

fn effective_style_from_theme(theme: &Theme, scope: SlideSettingsScope) -> SlideStyle {
    SlideStyle::for_theme(theme, scope)
}

fn apply_style_to_theme(theme: &mut Theme, style: &SlideStyle) {
    theme.body_size = style.main_size;
    theme.font_family = style.font_family.clone();
    theme.foreground = style.text_color;
    theme.accent = style.accent_color;
    theme.font_weight = if style.bold {
        if style.font_weight >= 600 { style.font_weight } else { 700 }
    } else if style.font_weight >= 600 {
        400
    } else {
        style.font_weight
    };
    theme.align = style.align;
    theme.main_vertical_align = style.vertical_align;
    theme.show_top_zone = style.show_top_band;
    theme.show_bottom_zone = style.show_bottom_band;
    theme.top_font_size = style.top_band_size;
    theme.bottom_font_size = style.bottom_band_size;
    theme.text_transform = style.text_transform;
    theme.line_height = Some(style.line_height);
    theme.letter_spacing_em = if style.main_size > 0.0 {
        style.letter_spacing / style.main_size
    } else {
        0.0
    };
    theme.italic = style.italic;
    theme.shadow_color = if style.text_shadow {
        style.shadow_color
    } else {
        let mut color = style.shadow_color;
        color.a = 0;
        color
    };
    theme.band_placement = style.band_placement;
    theme.scrim_opacity = style.scrim_opacity;
    theme.blur_amount = style.blur_amount;
    if let Some(background) = &style.background {
        match background {
            crate::presentation::Background::Image { source, .. } => {
                theme.background_url = Some(source.clone());
                let looks_like_video = {
                    let lower = source.to_ascii_lowercase();
                    [".mp4", ".webm", ".mov", ".mkv", ".m4v", ".avi"]
                        .iter()
                        .any(|suffix| lower.contains(suffix))
                        || lower.starts_with("data:video")
                };
                theme.background_type = Some(if looks_like_video {
                    "video".to_owned()
                } else {
                    "image".to_owned()
                });
                // Keep the theme's scene/gradient fallback for offline media;
                // only replace it when the theme had no fallback of its own.
                if matches!(theme.background, crate::presentation::Background::Theme) {
                    theme.background = background.clone();
                }
            }
            other => {
                theme.background = other.clone();
                theme.background_url = None;
                theme.background_type = None;
            }
        }
    } else {
        theme.background_url = None;
        theme.background_type = None;
    }
    theme.safe_margins = style.safe_margins;
    theme.lyric_motion = style.lyric_motion.clone();
    theme.lower_third_style = style.lower_third_style;
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::presentation::builtin_themes;

    #[test]
    fn scopes_resolve_independently_on_top_of_the_global_style() {
        let theme = &builtin_themes()[0];
        let mut settings = SlideSettings::for_theme(theme.id.clone());
        settings
            .update(
                SlideSettingsScope::Global,
                &SlideStyleOverrides {
                    text_color: Some(Color::rgb(250, 240, 200)),
                    align: Some(HorizontalAlign::Left),
                    ..SlideStyleOverrides::default()
                },
            )
            .expect("global");
        settings
            .update(
                SlideSettingsScope::Bible,
                &SlideStyleOverrides {
                    main_size: Some(150.0),
                    ..SlideStyleOverrides::default()
                },
            )
            .expect("bible");
        settings
            .update(
                SlideSettingsScope::Songs,
                &SlideStyleOverrides {
                    bold: Some(false),
                    ..SlideStyleOverrides::default()
                },
            )
            .expect("songs");
        let global = settings.resolve(theme, SlideSettingsScope::Global);
        assert_eq!(global.text_color, Color::rgb(250, 240, 200));
        assert_eq!(global.align, HorizontalAlign::Left);
        let bible = settings.resolve(theme, SlideSettingsScope::Bible);
        assert_eq!(bible.main_size, 150.0);
        assert_eq!(bible.text_color, Color::rgb(250, 240, 200));
        assert_eq!(bible.align, HorizontalAlign::Left);
        let songs = settings.resolve(theme, SlideSettingsScope::Songs);
        assert_eq!(songs.main_size, 100.0);
        assert!(!songs.bold);
        // A song-only override must not leak into the Bible scope.
        assert!(bible.bold);
        assert_eq!(songs.text_color, Color::rgb(250, 240, 200));
    }

    #[test]
    fn defaults_use_original_section_sizes_and_can_reset() {
        let theme = &builtin_themes()[0];
        let mut settings = SlideSettings::for_theme(theme.id.clone());
        assert_eq!(
            settings.resolve(theme, SlideSettingsScope::Bible).main_size,
            108.0
        );
        assert_eq!(
            settings.resolve(theme, SlideSettingsScope::Songs).main_size,
            100.0
        );
        settings
            .update(
                SlideSettingsScope::Bible,
                &SlideStyleOverrides {
                    main_size: Some(48.0),
                    ..SlideStyleOverrides::default()
                },
            )
            .expect("update");
        assert_eq!(
            settings.resolve(theme, SlideSettingsScope::Bible).main_size,
            48.0
        );
        settings.reset(SlideSettingsScope::Bible);
        assert_eq!(
            settings.resolve(theme, SlideSettingsScope::Bible).main_size,
            108.0
        );
    }

    #[test]
    fn invalid_values_are_rejected() {
        let theme = &builtin_themes()[0];
        let mut settings = SlideSettings::for_theme(theme.id.clone());
        assert!(
            settings
                .update(
                    SlideSettingsScope::Bible,
                    &SlideStyleOverrides {
                        main_size: Some(500.0),
                        ..SlideStyleOverrides::default()
                    },
                )
                .is_err()
        );
        assert!(
            settings
                .update(
                    SlideSettingsScope::Songs,
                    &SlideStyleOverrides {
                        top_band_size: Some(2.0),
                        ..SlideStyleOverrides::default()
                    },
                )
                .is_err()
        );
    }

    #[test]
    fn text_transform_applies_case() {
        assert_eq!(TextTransform::Uppercase.apply("Holy, holy"), "HOLY, HOLY");
        assert_eq!(TextTransform::Lowercase.apply("HOLY"), "holy");
        assert_eq!(
            TextTransform::Capitalize.apply("holy is the lord"),
            "Holy Is The Lord"
        );
        assert_eq!(TextTransform::None.apply("As typed"), "As typed");
    }

    #[test]
    fn generated_styles_keep_shadow_and_theme_colours() {
        let theme = &builtin_themes()[0];
        let settings = SlideSettings::for_theme(theme.id.clone());
        let style = settings.resolve(theme, SlideSettingsScope::Songs);
        let main = style.main_text_style();
        assert!(main.bold);
        assert!(main.shadow.is_some());
        assert_eq!(main.color, theme.foreground);
        let top = style.top_band_style();
        assert_eq!(top.color, theme.accent);
        assert!(top.letter_spacing > 0.0);
    }
}
