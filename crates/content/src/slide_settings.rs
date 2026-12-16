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

use serde::{Deserialize, Serialize};

use crate::error::{ContentError, invalid};
use crate::presentation::{
    Color, HorizontalAlign, TextOutline, TextShadow, TextStyle, Theme, VerticalAlign,
};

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
    }
}

/// Stored Slide Settings state.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct SlideSettings {
    /// Active base theme id.
    pub active_theme_id: String,
    /// All-content overrides.
    pub global: SlideStyleOverrides,
    /// Bible-only overrides layered on top of global.
    pub bible: SlideStyleOverrides,
    /// Song-only overrides layered on top of global.
    pub songs: SlideStyleOverrides,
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
        Ok(())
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
        if let Some(value) = &patch.font_family {
            next.font_family = Some(value.clone());
        }
        if let Some(value) = patch.main_size {
            next.main_size = Some(value);
        }
        if let Some(value) = patch.bold {
            next.bold = Some(value);
        }
        if let Some(value) = patch.text_color {
            next.text_color = Some(value);
        }
        if let Some(value) = patch.accent_color {
            next.accent_color = Some(value);
        }
        if let Some(value) = patch.align {
            next.align = Some(value);
        }
        if let Some(value) = patch.vertical_align {
            next.vertical_align = Some(value);
        }
        if let Some(value) = patch.show_top_band {
            next.show_top_band = Some(value);
        }
        if let Some(value) = patch.show_bottom_band {
            next.show_bottom_band = Some(value);
        }
        if let Some(value) = patch.top_band_size {
            next.top_band_size = Some(value);
        }
        if let Some(value) = patch.bottom_band_size {
            next.bottom_band_size = Some(value);
        }
        if let Some(value) = patch.text_transform {
            next.text_transform = Some(value);
        }
        if let Some(value) = patch.line_height {
            next.line_height = Some(value);
        }
        if let Some(value) = patch.letter_spacing {
            next.letter_spacing = Some(value);
        }
        if let Some(value) = patch.text_shadow {
            next.text_shadow = Some(value);
        }
        *target = next;
        Ok(())
    }

    /// Reset a scope to the base theme.
    pub fn reset(&mut self, scope: SlideSettingsScope) {
        match scope {
            SlideSettingsScope::Global => self.global = SlideStyleOverrides::default(),
            SlideSettingsScope::Bible => self.bible = SlideStyleOverrides::default(),
            SlideSettingsScope::Songs => self.songs = SlideStyleOverrides::default(),
        }
    }

    /// Resolve the effective style for one scope.
    #[must_use]
    pub fn resolve(&self, theme: &Theme, scope: SlideSettingsScope) -> SlideStyle {
        let mut style = SlideStyle::for_theme(theme, scope);
        self.global.apply_to(&mut style);
        match scope {
            SlideSettingsScope::Global => {}
            SlideSettingsScope::Bible => self.bible.apply_to(&mut style),
            SlideSettingsScope::Songs => self.songs.apply_to(&mut style),
        }
        style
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
}

impl SlideStyle {
    /// Defaults for a theme and content scope.
    #[must_use]
    pub fn for_theme(theme: &Theme, scope: SlideSettingsScope) -> Self {
        let main_size = match scope {
            SlideSettingsScope::Global => theme.body_size,
            SlideSettingsScope::Bible => 120.0,
            SlideSettingsScope::Songs => 100.0,
        };
        Self {
            font_family: theme.font_family.clone(),
            main_size,
            bold: true,
            text_color: theme.foreground,
            accent_color: theme.accent,
            align: HorizontalAlign::Center,
            vertical_align: VerticalAlign::Middle,
            show_top_band: true,
            show_bottom_band: true,
            top_band_size: 50.0,
            bottom_band_size: 35.0,
            text_transform: TextTransform::None,
            line_height: 1.18,
            letter_spacing: 0.0,
            text_shadow: true,
        }
    }

    fn shadow(&self) -> Option<TextShadow> {
        self.text_shadow.then_some(TextShadow {
            color: Color::rgba(0, 0, 0, 215),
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
            bold: self.bold,
            italic: false,
            underline: false,
            align: self.align,
            vertical_align: self.vertical_align,
            line_height: self.line_height,
            letter_spacing: self.letter_spacing,
            outline: None,
            shadow: self.shadow(),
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
            120.0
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
            120.0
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
