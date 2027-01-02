//! Structured presentation document model.
//!
//! A presentation owns immutable identifiers for itself, each slide and each
//! slide element. Geometry is expressed in the canonical 1920 × 1080 logical
//! slide coordinate space and scaled by the renderer, so documents are
//! resolution-independent. Timestamps are UTC RFC 3339 strings.
//!
//! The legacy Phase 2 preview types are intentionally not reused here: this
//! module is the durable Phase 3 document format.

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::error::{ContentError, invalid};
use crate::lyric_motion::LyricMotionSettings;
use crate::media::MediaBackground;
use crate::safe_area::SafeAreaMargins;
use crate::slide_settings::TextTransform;

/// Canonical logical slide width.
pub const SLIDE_WIDTH: f32 = 1920.0;
/// Canonical logical slide height.
pub const SLIDE_HEIGHT: f32 = 1080.0;
/// Highest presentation document format version understood by this build.
pub const PRESENTATION_FORMAT_VERSION: u32 = 1;
/// Maximum transition duration in milliseconds.
pub const MAX_TRANSITION_MS: u16 = 10_000;

/// Generate a stable, prefixed identifier.
///
/// Identifiers are persisted and are never regenerated when a document is
/// loaded, saved, duplicated or reordered.
#[must_use]
pub fn new_id(prefix: &str) -> String {
    format!("{prefix}-{}", Uuid::new_v4().simple())
}

/// Current UTC timestamp in RFC 3339 form.
#[must_use]
pub fn now_utc() -> String {
    Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true)
}

/// Parse a stored timestamp, returning the epoch when older content used an
/// opaque activity label instead of a timestamp.
#[must_use]
pub fn parse_timestamp(value: &str) -> DateTime<Utc> {
    DateTime::parse_from_rfc3339(value)
        .map(|timestamp| timestamp.with_timezone(&Utc))
        .unwrap_or_else(|_| DateTime::<Utc>::from_timestamp(0, 0).unwrap_or_default())
}

/// Human-readable relative activity label used by the restored studio UI.
#[must_use]
pub fn updated_label(timestamp: &str) -> String {
    let parsed = parse_timestamp(timestamp);
    let elapsed = Utc::now().signed_duration_since(parsed);
    if elapsed.num_minutes() < 1 {
        "Just now".to_owned()
    } else if elapsed.num_hours() < 1 {
        format!("{} min ago", elapsed.num_minutes())
    } else if elapsed.num_days() < 1 {
        format!("{} hr ago", elapsed.num_hours())
    } else if elapsed.num_days() < 30 {
        format!("{} days ago", elapsed.num_days())
    } else {
        parsed.format("%Y-%m-%d").to_string()
    }
}

/// Straight-alpha 8-bit colour.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Color {
    /// Red channel.
    pub r: u8,
    /// Green channel.
    pub g: u8,
    /// Blue channel.
    pub b: u8,
    /// Alpha channel; 255 is opaque.
    pub a: u8,
}

impl Color {
    /// Opaque colour.
    #[must_use]
    pub const fn rgb(r: u8, g: u8, b: u8) -> Self {
        Self { r, g, b, a: 255 }
    }

    /// Colour with alpha.
    #[must_use]
    pub const fn rgba(r: u8, g: u8, b: u8, a: u8) -> Self {
        Self { r, g, b, a }
    }

    /// Parse `#RRGGBB` or `#RRGGBBAA`.
    ///
    /// # Errors
    ///
    /// Returns [`ContentError::Invalid`] for malformed colours.
    pub fn from_hex(value: &str) -> Result<Self, ContentError> {
        let hex = value.trim().trim_start_matches('#');
        if hex.len() != 6 && hex.len() != 8 {
            return Err(invalid(format!(
                "colour {value:?} must be #RRGGBB or #RRGGBBAA"
            )));
        }
        let channel = |start: usize| -> Result<u8, ContentError> {
            u8::from_str_radix(&hex[start..start + 2], 16)
                .map_err(|_| invalid(format!("colour {value:?} has invalid hexadecimal digits")))
        };
        Ok(Self {
            r: channel(0)?,
            g: channel(2)?,
            b: channel(4)?,
            a: if hex.len() == 8 { channel(6)? } else { 255 },
        })
    }

    /// Upper-case `#RRGGBBAA` string.
    #[must_use]
    pub fn to_hex(self) -> String {
        format!("#{:02X}{:02X}{:02X}{:02X}", self.r, self.g, self.b, self.a)
    }
}

impl Default for Color {
    fn default() -> Self {
        Self::WHITE
    }
}

impl Color {
    /// Opaque white.
    pub const WHITE: Self = Self::rgb(255, 255, 255);
    /// Opaque black.
    pub const BLACK: Self = Self::rgb(0, 0, 0);
    /// Transparent.
    pub const TRANSPARENT: Self = Self::rgba(0, 0, 0, 0);
}

/// Rectangle in canonical logical slide coordinates.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Bounds {
    /// Left edge.
    pub x: f32,
    /// Top edge.
    pub y: f32,
    /// Width; must be finite and greater than zero.
    pub width: f32,
    /// Height; must be finite and greater than zero.
    pub height: f32,
}

impl Bounds {
    /// Construct bounds.
    #[must_use]
    pub const fn new(x: f32, y: f32, width: f32, height: f32) -> Self {
        Self {
            x,
            y,
            width,
            height,
        }
    }

    /// Validate finite, positive geometry.
    ///
    /// # Errors
    ///
    /// Returns [`ContentError::Invalid`] when a value is not finite or the size
    /// is not positive.
    pub fn validate(&self, label: &str) -> Result<(), ContentError> {
        if !self.x.is_finite()
            || !self.y.is_finite()
            || !self.width.is_finite()
            || !self.height.is_finite()
        {
            return Err(invalid(format!("{label} bounds must be finite")));
        }
        if self.width <= 0.0 || self.height <= 0.0 {
            return Err(invalid(format!(
                "{label} width and height must be positive"
            )));
        }
        if self.width > 20_000.0 || self.height > 20_000.0 {
            return Err(invalid(format!("{label} bounds are unreasonably large")));
        }
        Ok(())
    }
}

/// Horizontal text alignment.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum HorizontalAlign {
    /// Left edge.
    Left,
    /// Centre.
    #[default]
    Center,
    /// Right edge.
    Right,
    /// Justified.
    Justify,
}

impl HorizontalAlign {
    /// Stable identifier.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Left => "left",
            Self::Center => "center",
            Self::Right => "right",
            Self::Justify => "justify",
        }
    }

    /// Parse a stable identifier.
    #[must_use]
    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "left" => Some(Self::Left),
            "center" => Some(Self::Center),
            "right" => Some(Self::Right),
            "justify" => Some(Self::Justify),
            _ => None,
        }
    }
}

/// Vertical text alignment inside its element bounds.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum VerticalAlign {
    /// Top edge.
    Top,
    /// Middle.
    #[default]
    Middle,
    /// Bottom edge.
    Bottom,
}

/// Text outline decoration.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TextOutline {
    /// Outline colour.
    pub color: Color,
    /// Outline width in logical pixels.
    pub width: f32,
}

/// Text shadow decoration.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TextShadow {
    /// Shadow colour.
    pub color: Color,
    /// Horizontal offset in logical pixels.
    pub offset_x: f32,
    /// Vertical offset in logical pixels.
    pub offset_y: f32,
    /// Blur radius in logical pixels.
    pub blur: f32,
}

/// Corner/border stroke style.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum BorderStyle {
    /// Continuous stroke.
    #[default]
    Solid,
    /// Dashed stroke.
    Dashed,
    /// Dotted stroke.
    Dotted,
}

impl BorderStyle {
    /// Stable identifier.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Solid => "solid",
            Self::Dashed => "dashed",
            Self::Dotted => "dotted",
        }
    }

    /// Parse a stable identifier.
    #[must_use]
    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "solid" => Some(Self::Solid),
            "dashed" => Some(Self::Dashed),
            "dotted" => Some(Self::Dotted),
            _ => None,
        }
    }
}

/// Shape primitive supported by presentation slides.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum ShapeKind {
    /// Rectangle (optionally rounded).
    #[default]
    Rect,
    /// Ellipse.
    Ellipse,
    /// Triangle.
    Triangle,
    /// Straight line.
    Line,
    /// Arrow.
    Arrow,
    /// Five-point star.
    Star,
}

impl ShapeKind {
    /// Stable identifier.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Rect => "rect",
            Self::Ellipse => "ellipse",
            Self::Triangle => "triangle",
            Self::Line => "line",
            Self::Arrow => "arrow",
            Self::Star => "star",
        }
    }

    /// Parse a stable identifier.
    #[must_use]
    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "rect" => Some(Self::Rect),
            "ellipse" => Some(Self::Ellipse),
            "triangle" => Some(Self::Triangle),
            "line" => Some(Self::Line),
            "arrow" => Some(Self::Arrow),
            "star" => Some(Self::Star),
            _ => None,
        }
    }

    /// All shapes in picker order.
    pub const ALL: [Self; 6] = [
        Self::Rect,
        Self::Ellipse,
        Self::Triangle,
        Self::Line,
        Self::Arrow,
        Self::Star,
    ];
}

/// Optional two-stop gradient fill for a shape.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ShapeGradient {
    /// Whether the gradient is active.
    pub enabled: bool,
    /// Start colour.
    pub from: Color,
    /// End colour.
    pub to: Color,
    /// Clockwise angle in degrees.
    pub angle_degrees: f32,
}

impl Default for ShapeGradient {
    fn default() -> Self {
        Self {
            enabled: false,
            from: Color::WHITE,
            to: Color::BLACK,
            angle_degrees: 90.0,
        }
    }
}

/// Drop shadow applied to media/shape elements.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ShadowStyle {
    /// Whether the shadow is enabled.
    pub enabled: bool,
    /// Shadow colour.
    pub color: Color,
    /// Blur radius in logical pixels.
    pub blur: f32,
    /// Horizontal offset in logical pixels.
    pub offset_x: f32,
    /// Vertical offset in logical pixels.
    pub offset_y: f32,
}

impl Default for ShadowStyle {
    fn default() -> Self {
        Self {
            enabled: false,
            color: Color::rgba(0, 0, 0, 160),
            blur: 18.0,
            offset_x: 0.0,
            offset_y: 10.0,
        }
    }
}

impl ShadowStyle {
    /// Validate shadow ranges.
    ///
    /// # Errors
    ///
    /// Returns [`ContentError::Invalid`] for non-finite values.
    pub fn validate(&self) -> Result<(), ContentError> {
        if !self.blur.is_finite()
            || !self.offset_x.is_finite()
            || !self.offset_y.is_finite()
            || !(0.0..=500.0).contains(&self.blur)
        {
            return Err(invalid("shadow values are out of range"));
        }
        Ok(())
    }
}

/// Percentage crop applied to each edge of an image.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, Default)]
pub struct ImageCrop {
    /// Top crop percentage (0..=45).
    pub top: f32,
    /// Right crop percentage (0..=45).
    pub right: f32,
    /// Bottom crop percentage (0..=45).
    pub bottom: f32,
    /// Left crop percentage (0..=45).
    pub left: f32,
}

impl ImageCrop {
    /// Validate crop percentages.
    ///
    /// # Errors
    ///
    /// Returns [`ContentError::Invalid`] when a crop edge is out of range or
    /// the crops leave no visible image.
    pub fn validate(&self) -> Result<(), ContentError> {
        for value in [self.top, self.right, self.bottom, self.left] {
            if !value.is_finite() || !(0.0..=45.0).contains(&value) {
                return Err(invalid("image crop must be between 0 and 45 percent"));
            }
        }
        if self.left + self.right >= 95.0 || self.top + self.bottom >= 95.0 {
            return Err(invalid("image crop leaves no visible area"));
        }
        Ok(())
    }
}

const fn default_true() -> bool {
    true
}

const fn default_volume() -> f32 {
    1.0
}

/// Formatting applied to a text element as a whole.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TextStyle {
    /// Font family name, for example `Inter`.
    pub font_family: String,
    /// Font size in canonical logical pixels.
    pub font_size: f32,
    /// Fill colour.
    pub color: Color,
    /// Bold weight.
    pub bold: bool,
    /// Italic style.
    pub italic: bool,
    /// Underline decoration.
    pub underline: bool,
    /// Horizontal alignment.
    pub align: HorizontalAlign,
    /// Vertical alignment.
    pub vertical_align: VerticalAlign,
    /// Line height multiplier.
    pub line_height: f32,
    /// Extra spacing between glyphs in logical pixels.
    pub letter_spacing: f32,
    /// Optional outline.
    pub outline: Option<TextOutline>,
    /// Optional shadow.
    pub shadow: Option<TextShadow>,
    /// Strikethrough decoration.
    #[serde(default)]
    pub strikethrough: bool,
    /// Case transform applied before layout.
    #[serde(default)]
    pub text_transform: TextTransform,
    /// Optional text-box background colour.
    #[serde(default)]
    pub background_color: Option<Color>,
    /// Alpha of the text-box background (0..=1).
    #[serde(default)]
    pub background_opacity: f32,
    /// Internal padding in logical pixels.
    #[serde(default)]
    pub padding: f32,
    /// Whether text wraps to the element width.
    #[serde(default = "default_true")]
    pub wrap: bool,
    /// Shrink text until it fits the box.
    #[serde(default)]
    pub auto_fit: bool,
    /// Corner radius of the text-box background.
    #[serde(default)]
    pub radius: f32,
}

impl TextStyle {
    /// Default style for a theme.
    #[must_use]
    pub fn for_theme(font_family: &str, font_size: f32, color: Color) -> Self {
        Self {
            font_family: font_family.to_owned(),
            font_size,
            color,
            bold: false,
            italic: false,
            underline: false,
            align: HorizontalAlign::Center,
            vertical_align: VerticalAlign::Middle,
            line_height: 1.18,
            letter_spacing: 0.0,
            outline: None,
            shadow: None,
            strikethrough: false,
            text_transform: TextTransform::None,
            background_color: None,
            background_opacity: 0.0,
            padding: 0.0,
            wrap: true,
            auto_fit: false,
            radius: 0.0,
        }
    }

    /// Validate formatting ranges.
    ///
    /// # Errors
    ///
    /// Returns [`ContentError::Invalid`] for empty families, non-positive or
    /// unreasonable sizes, non-finite spacing and invalid line height.
    pub fn validate(&self) -> Result<(), ContentError> {
        if self.font_family.trim().is_empty() {
            return Err(invalid("font family must not be empty"));
        }
        if !self.font_size.is_finite() || !(4.0..=1000.0).contains(&self.font_size) {
            return Err(invalid(
                "font size must be between 4 and 1000 logical pixels",
            ));
        }
        if !self.line_height.is_finite() || !(0.5..=4.0).contains(&self.line_height) {
            return Err(invalid("line height must be between 0.5 and 4.0"));
        }
        if !self.letter_spacing.is_finite() || self.letter_spacing.abs() > 200.0 {
            return Err(invalid("letter spacing is out of range"));
        }
        if let Some(outline) = &self.outline
            && (!outline.width.is_finite() || !(0.0..=100.0).contains(&outline.width))
        {
            return Err(invalid("outline width must be between 0 and 100"));
        }
        if let Some(shadow) = &self.shadow
            && (!shadow.offset_x.is_finite()
                || !shadow.offset_y.is_finite()
                || !shadow.blur.is_finite()
                || !(0.0..=500.0).contains(&shadow.blur))
        {
            return Err(invalid("text shadow values are out of range"));
        }
        if !self.background_opacity.is_finite() || !(0.0..=1.0).contains(&self.background_opacity)
        {
            return Err(invalid("text background opacity must be between 0 and 1"));
        }
        if !self.padding.is_finite() || !(0.0..=500.0).contains(&self.padding) {
            return Err(invalid("text padding must be between 0 and 500"));
        }
        if !self.radius.is_finite() || !(0.0..=1000.0).contains(&self.radius) {
            return Err(invalid("text radius must be between 0 and 1000"));
        }
        Ok(())
    }
}

impl Default for TextStyle {
    fn default() -> Self {
        Self::for_theme("Inter", 64.0, Color::WHITE)
    }
}

/// Partial text style update. Every field is optional.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct TextStylePatch {
    /// Font family.
    pub font_family: Option<String>,
    /// Font size.
    pub font_size: Option<f32>,
    /// Fill colour.
    pub color: Option<Color>,
    /// Bold toggle.
    pub bold: Option<bool>,
    /// Italic toggle.
    pub italic: Option<bool>,
    /// Underline toggle.
    pub underline: Option<bool>,
    /// Horizontal alignment.
    pub align: Option<HorizontalAlign>,
    /// Vertical alignment.
    pub vertical_align: Option<VerticalAlign>,
    /// Line height multiplier.
    pub line_height: Option<f32>,
    /// Letter spacing.
    pub letter_spacing: Option<f32>,
    /// Replace or clear the outline.
    pub outline: Option<Option<TextOutline>>,
    /// Replace or clear the shadow.
    pub shadow: Option<Option<TextShadow>>,
    /// Strikethrough toggle.
    pub strikethrough: Option<bool>,
    /// Text case transform.
    pub text_transform: Option<TextTransform>,
    /// Replace or clear the text-box background colour.
    pub background_color: Option<Option<Color>>,
    /// Text-box background opacity.
    pub background_opacity: Option<f32>,
    /// Internal padding.
    pub padding: Option<f32>,
    /// Wrap toggle.
    pub wrap: Option<bool>,
    /// Auto-fit toggle.
    pub auto_fit: Option<bool>,
    /// Text-box corner radius.
    pub radius: Option<f32>,
}

impl TextStyle {
    /// Apply a partial update and validate the result.
    ///
    /// # Errors
    ///
    /// Returns [`ContentError::Invalid`] if the resulting style is invalid.
    pub fn apply(&mut self, patch: &TextStylePatch) -> Result<(), ContentError> {
        let mut next = self.clone();
        if let Some(value) = &patch.font_family {
            next.font_family = value.clone();
        }
        if let Some(value) = patch.font_size {
            next.font_size = value;
        }
        if let Some(value) = patch.color {
            next.color = value;
        }
        if let Some(value) = patch.bold {
            next.bold = value;
        }
        if let Some(value) = patch.italic {
            next.italic = value;
        }
        if let Some(value) = patch.underline {
            next.underline = value;
        }
        if let Some(value) = patch.align {
            next.align = value;
        }
        if let Some(value) = patch.vertical_align {
            next.vertical_align = value;
        }
        if let Some(value) = patch.line_height {
            next.line_height = value;
        }
        if let Some(value) = patch.letter_spacing {
            next.letter_spacing = value;
        }
        if let Some(value) = &patch.outline {
            next.outline = value.clone();
        }
        if let Some(value) = &patch.shadow {
            next.shadow = value.clone();
        }
        if let Some(value) = patch.strikethrough {
            next.strikethrough = value;
        }
        if let Some(value) = patch.text_transform {
            next.text_transform = value;
        }
        if let Some(value) = &patch.background_color {
            next.background_color = *value;
        }
        if let Some(value) = patch.background_opacity {
            next.background_opacity = value;
        }
        if let Some(value) = patch.padding {
            next.padding = value;
        }
        if let Some(value) = patch.wrap {
            next.wrap = value;
        }
        if let Some(value) = patch.auto_fit {
            next.auto_fit = value;
        }
        if let Some(value) = patch.radius {
            next.radius = value;
        }
        next.validate()?;
        *self = next;
        Ok(())
    }
}

/// Image scaling mode.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ImageFit {
    /// Preserve aspect ratio and fit inside the bounds.
    Contain,
    /// Preserve aspect ratio and fill the bounds, cropping overflow.
    Cover,
    /// Fill the bounds, ignoring aspect ratio.
    Stretch,
}

/// PresentationSlide background.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Background {
    /// Solid colour fill.
    Solid {
        /// Fill colour.
        color: Color,
    },
    /// Two-stop linear gradient.
    Gradient {
        /// Starting colour.
        start: Color,
        /// Ending colour.
        end: Color,
        /// Clockwise angle in degrees, 0 being left-to-right.
        angle_degrees: f32,
    },
    /// Image background.
    Image {
        /// Absolute or application-relative media path.
        source: String,
        /// Scaling mode.
        fit: ImageFit,
        /// Optional dimming overlay.
        overlay: Option<Color>,
    },
    /// Inherit the presentation theme's background.
    #[default]
    Theme,
}

impl Background {
    /// Validate a background.
    ///
    /// # Errors
    ///
    /// Returns [`ContentError::Invalid`] when an image path is empty or a
    /// gradient angle is not finite.
    pub fn validate(&self) -> Result<(), ContentError> {
        match self {
            Self::Image { source, .. } if source.trim().is_empty() => {
                Err(invalid("image background requires a source path"))
            }
            Self::Gradient { angle_degrees, .. } if !angle_degrees.is_finite() => {
                Err(invalid("gradient angle must be finite"))
            }
            _ => Ok(()),
        }
    }
}

/// Element content carried by `ElementKind`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TextElement {
    /// Text content, including newlines.
    pub content: String,
    /// Whole-element formatting.
    pub style: TextStyle,
}

/// Image element content.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ImageElement {
    /// Media path or URL-like reference retained as plain data. The renderer
    /// only loads local files; no network access is performed.
    pub source: String,
    /// Scaling mode.
    pub fit: ImageFit,
    /// Alternative text.
    pub alt_text: String,
    /// Edge crop percentages.
    #[serde(default)]
    pub crop: ImageCrop,
    /// Corner radius in logical pixels.
    #[serde(default)]
    pub radius: f32,
    /// Border colour.
    #[serde(default = "default_white")]
    pub border_color: Color,
    /// Border width in logical pixels.
    #[serde(default)]
    pub border_width: f32,
    /// Border stroke style.
    #[serde(default)]
    pub border_style: BorderStyle,
    /// Drop shadow.
    #[serde(default)]
    pub shadow: ShadowStyle,
    /// Lock intrinsic aspect ratio while resizing in the editor.
    #[serde(default = "default_true")]
    pub lock_aspect: bool,
}

const fn default_white() -> Color {
    Color::WHITE
}

/// Video reference. Phase 3 stores and composes video references (poster and
/// metadata) with the native media engine providing playback.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct VideoElement {
    /// Video media path.
    pub source: String,
    /// Optional poster image path.
    pub poster: Option<String>,
    /// Start offset in milliseconds.
    pub start_ms: u64,
    /// Autoplay hint.
    pub autoplay: bool,
    /// Loop hint.
    pub loop_playback: bool,
    /// Muted hint.
    pub muted: bool,
    /// Scaling mode for poster/placeholder.
    #[serde(default = "default_contain")]
    pub fit: ImageFit,
    /// Corner radius in logical pixels.
    #[serde(default)]
    pub radius: f32,
    /// Border colour.
    #[serde(default = "default_white")]
    pub border_color: Color,
    /// Border width in logical pixels.
    #[serde(default)]
    pub border_width: f32,
    /// Border stroke style.
    #[serde(default)]
    pub border_style: BorderStyle,
    /// Drop shadow.
    #[serde(default)]
    pub shadow: ShadowStyle,
    /// Lock intrinsic aspect ratio while resizing in the editor.
    #[serde(default = "default_true")]
    pub lock_aspect: bool,
    /// Playback volume 0..=1 (ignored while muted).
    #[serde(default = "default_volume")]
    pub volume: f32,
}

const fn default_contain() -> ImageFit {
    ImageFit::Cover
}

/// Shape element content.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ShapeElement {
    /// Shape primitive.
    pub shape: ShapeKind,
    /// Fill colour.
    pub fill: Color,
    /// Optional gradient fill.
    #[serde(default)]
    pub gradient: ShapeGradient,
    /// Border colour.
    #[serde(default = "default_white")]
    pub border_color: Color,
    /// Border width.
    #[serde(default)]
    pub border_width: f32,
    /// Border stroke style.
    #[serde(default)]
    pub border_style: BorderStyle,
    /// Corner radius (rectangles).
    #[serde(default)]
    pub radius: f32,
    /// Drop shadow.
    #[serde(default)]
    pub shadow: ShadowStyle,
}

/// Element payload.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", content = "data", rename_all = "snake_case")]
pub enum ElementKind {
    /// Formatted text.
    Text(TextElement),
    /// Still image.
    Image(ImageElement),
    /// Video reference.
    Video(VideoElement),
    /// Vector shape.
    Shape(ShapeElement),
}

/// One positioned element on a slide. The identifier is stable for the
/// lifetime of the element, including across saves and reordering.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Element {
    /// Stable element identifier.
    pub id: String,
    /// Layer name shown in editors.
    pub name: String,
    /// Bounds in canonical slide coordinates.
    pub bounds: Bounds,
    /// Clockwise rotation in degrees.
    pub rotation_degrees: f32,
    /// Opacity in the range 0..=1.
    pub opacity: f32,
    /// Whether the element is visible.
    pub visible: bool,
    /// Whether editing is locked.
    pub locked: bool,
    /// Optional group identifier shared with other elements.
    #[serde(default)]
    pub group_id: Option<String>,
    /// Element payload.
    pub kind: ElementKind,
}

impl Element {
    /// Create a text element with the given style.
    #[must_use]
    pub fn text(content: impl Into<String>, bounds: Bounds, style: TextStyle) -> Self {
        Self {
            id: new_id("el"),
            name: "Text".to_owned(),
            bounds,
            rotation_degrees: 0.0,
            opacity: 1.0,
            visible: true,
            locked: false,
            group_id: None,
            kind: ElementKind::Text(TextElement {
                content: content.into(),
                style,
            }),
        }
    }

    /// Create an image element.
    #[must_use]
    pub fn image(source: impl Into<String>, bounds: Bounds, fit: ImageFit) -> Self {
        Self {
            id: new_id("el"),
            name: "Image".to_owned(),
            bounds,
            rotation_degrees: 0.0,
            opacity: 1.0,
            visible: true,
            locked: false,
            group_id: None,
            kind: ElementKind::Image(ImageElement {
                source: source.into(),
                fit,
                alt_text: String::new(),
                crop: ImageCrop::default(),
                radius: 0.0,
                border_color: Color::WHITE,
                border_width: 0.0,
                border_style: BorderStyle::Solid,
                shadow: ShadowStyle::default(),
                lock_aspect: true,
            }),
        }
    }

    /// Create a video reference element.
    #[must_use]
    pub fn video(source: impl Into<String>, bounds: Bounds) -> Self {
        Self {
            id: new_id("el"),
            name: "Video".to_owned(),
            bounds,
            rotation_degrees: 0.0,
            opacity: 1.0,
            visible: true,
            locked: false,
            group_id: None,
            kind: ElementKind::Video(VideoElement {
                source: source.into(),
                poster: None,
                start_ms: 0,
                autoplay: false,
                loop_playback: false,
                muted: false,
                fit: ImageFit::Cover,
                radius: 0.0,
                border_color: Color::WHITE,
                border_width: 0.0,
                border_style: BorderStyle::Solid,
                shadow: ShadowStyle::default(),
                lock_aspect: true,
                volume: 1.0,
            }),
        }
    }

    /// Create a shape element.
    #[must_use]
    pub fn shape(shape: ShapeKind, bounds: Bounds, fill: Color) -> Self {
        Self {
            id: new_id("el"),
            name: "Shape".to_owned(),
            bounds,
            rotation_degrees: 0.0,
            opacity: 1.0,
            visible: true,
            locked: false,
            group_id: None,
            kind: ElementKind::Shape(ShapeElement {
                shape,
                fill,
                gradient: ShapeGradient::default(),
                border_color: Color::WHITE,
                border_width: 0.0,
                border_style: BorderStyle::Solid,
                radius: 0.0,
                shadow: ShadowStyle::default(),
            }),
        }
    }

    /// Whether this element carries text.
    #[must_use]
    pub const fn is_text(&self) -> bool {
        matches!(self.kind, ElementKind::Text(_))
    }

    /// Validated unique id and geometry.
    ///
    /// # Errors
    ///
    /// Returns [`ContentError::Invalid`] for invalid identifiers, geometry,
    /// opacity, rotation or empty media sources.
    pub fn validate(&self) -> Result<(), ContentError> {
        if self.id.trim().is_empty() {
            return Err(invalid("element id must not be empty"));
        }
        self.bounds.validate("element")?;
        if !self.opacity.is_finite() || !(0.0..=1.0).contains(&self.opacity) {
            return Err(invalid(format!(
                "element {} opacity is out of range",
                self.id
            )));
        }
        if !self.rotation_degrees.is_finite() {
            return Err(invalid(format!(
                "element {} rotation is not finite",
                self.id
            )));
        }
        if self
            .group_id
            .as_ref()
            .is_some_and(|group| group.trim().is_empty())
        {
            return Err(invalid("element group id must not be blank"));
        }
        match &self.kind {
            ElementKind::Text(text) => text.style.validate(),
            ElementKind::Image(image) => {
                image.crop.validate()?;
                image.shadow.validate()?;
                if !image.radius.is_finite() || !(0.0..=2000.0).contains(&image.radius) {
                    return Err(invalid("image radius is out of range"));
                }
                if !image.border_width.is_finite()
                    || !(0.0..=500.0).contains(&image.border_width)
                {
                    return Err(invalid("image border width is out of range"));
                }
                Ok(())
            }
            ElementKind::Video(video) => {
                video.shadow.validate()?;
                if video.source.trim().is_empty() {
                    return Err(invalid(format!(
                        "video element {} has an empty source",
                        self.id
                    )));
                }
                if !video.radius.is_finite() || !(0.0..=2000.0).contains(&video.radius) {
                    return Err(invalid("video radius is out of range"));
                }
                if !video.border_width.is_finite()
                    || !(0.0..=500.0).contains(&video.border_width)
                {
                    return Err(invalid("video border width is out of range"));
                }
                if !video.volume.is_finite() || !(0.0..=1.0).contains(&video.volume) {
                    return Err(invalid("video volume must be between 0 and 1"));
                }
                Ok(())
            }
            ElementKind::Shape(shape) => {
                shape.shadow.validate()?;
                if !shape.gradient.angle_degrees.is_finite() {
                    return Err(invalid("shape gradient angle must be finite"));
                }
                if !shape.radius.is_finite() || !(0.0..=2000.0).contains(&shape.radius) {
                    return Err(invalid("shape radius is out of range"));
                }
                if !shape.border_width.is_finite()
                    || !(0.0..=500.0).contains(&shape.border_width)
                {
                    return Err(invalid("shape border width is out of range"));
                }
                Ok(())
            }
        }
    }
}

/// Partial update for a shape element.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct ShapePatch {
    /// Shape kind.
    pub shape: Option<ShapeKind>,
    /// Fill colour.
    pub fill: Option<Color>,
    /// Replace the gradient fill.
    pub gradient: Option<ShapeGradient>,
    /// Border colour.
    pub border_color: Option<Color>,
    /// Border width.
    pub border_width: Option<f32>,
    /// Border style.
    pub border_style: Option<BorderStyle>,
    /// Corner radius.
    pub radius: Option<f32>,
    /// Shadow style.
    pub shadow: Option<ShadowStyle>,
}

/// Partial update for image effects and framing.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct ImageEffectsPatch {
    /// Edge crop percentages.
    pub crop: Option<ImageCrop>,
    /// Corner radius.
    pub radius: Option<f32>,
    /// Border colour.
    pub border_color: Option<Color>,
    /// Border width.
    pub border_width: Option<f32>,
    /// Border style.
    pub border_style: Option<BorderStyle>,
    /// Shadow style.
    pub shadow: Option<ShadowStyle>,
    /// Lock aspect ratio in the editor.
    pub lock_aspect: Option<bool>,
}

/// Partial update for video references, framing and effects.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct VideoEffectsPatch {
    /// Scaling mode.
    pub fit: Option<ImageFit>,
    /// Corner radius.
    pub radius: Option<f32>,
    /// Border colour.
    pub border_color: Option<Color>,
    /// Border width.
    pub border_width: Option<f32>,
    /// Border style.
    pub border_style: Option<BorderStyle>,
    /// Shadow style.
    pub shadow: Option<ShadowStyle>,
    /// Lock aspect ratio in the editor.
    pub lock_aspect: Option<bool>,
    /// Playback volume 0..=1.
    pub volume: Option<f32>,
    /// Start offset in milliseconds.
    pub start_ms: Option<u64>,
}

/// Element alignment operation applied to the selection.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ElementAlignment {
    /// Align left edges.
    Left,
    /// Align horizontal centres.
    CenterHorizontal,
    /// Align right edges.
    Right,
    /// Align top edges.
    Top,
    /// Align vertical middles.
    Middle,
    /// Align bottom edges.
    Bottom,
}

/// PresentationSlide transition kind.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TransitionKind {
    /// Instant cut.
    None,
    /// Cross-fade.
    Fade,
    /// Push from the right.
    SlideLeft,
    /// Push from the left.
    SlideRight,
    /// Push upward.
    SlideUp,
    /// Push downward.
    SlideDown,
    /// Dither/dissolve style.
    Dissolve,
}

impl TransitionKind {
    /// All kinds in selector order.
    pub const ALL: [Self; 7] = [
        Self::None,
        Self::Fade,
        Self::SlideLeft,
        Self::SlideRight,
        Self::SlideUp,
        Self::SlideDown,
        Self::Dissolve,
    ];

    /// Stable identifier.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::None => "none",
            Self::Fade => "fade",
            Self::SlideLeft => "slide_left",
            Self::SlideRight => "slide_right",
            Self::SlideUp => "slide_up",
            Self::SlideDown => "slide_down",
            Self::Dissolve => "dissolve",
        }
    }

    /// Operator-facing label.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::None => "None",
            Self::Fade => "Fade",
            Self::SlideLeft => "Slide left",
            Self::SlideRight => "Slide right",
            Self::SlideUp => "Slide up",
            Self::SlideDown => "Slide down",
            Self::Dissolve => "Dissolve",
        }
    }

    /// Parse a stable identifier.
    #[must_use]
    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "none" => Some(Self::None),
            "fade" => Some(Self::Fade),
            "slide_left" => Some(Self::SlideLeft),
            "slide_right" => Some(Self::SlideRight),
            "slide_up" => Some(Self::SlideUp),
            "slide_down" => Some(Self::SlideDown),
            "dissolve" => Some(Self::Dissolve),
            _ => None,
        }
    }
}

/// Transition configuration on a slide.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Transition {
    /// Visual transition kind.
    pub kind: TransitionKind,
    /// Duration in milliseconds.
    pub duration_ms: u16,
}

impl Default for Transition {
    fn default() -> Self {
        Self {
            kind: TransitionKind::Fade,
            duration_ms: 400,
        }
    }
}

impl Transition {
    /// Validate duration.
    ///
    /// # Errors
    ///
    /// Returns [`ContentError::Invalid`] when duration exceeds the supported
    /// maximum.
    pub fn validate(&self) -> Result<(), ContentError> {
        if self.duration_ms > MAX_TRANSITION_MS {
            return Err(invalid(format!(
                "transition duration must not exceed {MAX_TRANSITION_MS} ms"
            )));
        }
        Ok(())
    }
}

/// One slide in a presentation.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PresentationSlide {
    /// Stable slide identifier.
    pub id: String,
    /// Short name for the navigator.
    pub name: String,
    /// Background configuration.
    pub background: Background,
    /// Ordered elements; later elements render above earlier elements.
    pub elements: Vec<Element>,
    /// Transition used when this slide becomes active.
    pub transition: Transition,
    /// Presenter notes; never rendered into the audience output.
    pub notes: String,
    /// Whether the slide is skipped by program navigation.
    pub hidden: bool,
    /// Seconds before auto-advance when presenting this slide; zero means
    /// manual. This is document metadata; Phase 3.5 does not run a scheduler.
    #[serde(default)]
    pub auto_advance_seconds: u16,
    /// Optional media binding for the slide background (path, kind, asset id).
    #[serde(default)]
    pub background_media: Option<MediaBackground>,
}

impl PresentationSlide {
    /// Create an empty slide with a theme background and default transition.
    #[must_use]
    pub fn new(name: impl Into<String>) -> Self {
        Self {
            id: new_id("slide"),
            name: name.into(),
            background: Background::Theme,
            elements: Vec::new(),
            transition: Transition::default(),
            notes: String::new(),
            hidden: false,
            auto_advance_seconds: 0,
            background_media: None,
        }
    }

    /// First text element, when present.
    #[must_use]
    pub fn first_text(&self) -> Option<&TextElement> {
        self.elements
            .iter()
            .find_map(|element| match &element.kind {
                ElementKind::Text(text) => Some(text),
                _ => None,
            })
    }

    /// First text element, mutably.
    #[must_use]
    pub fn first_text_mut(&mut self) -> Option<&mut TextElement> {
        self.elements
            .iter_mut()
            .find_map(|element| match &mut element.kind {
                ElementKind::Text(text) => Some(text),
                _ => None,
            })
    }

    /// Validate identifiers, geometry, backgrounds and transitions.
    ///
    /// # Errors
    ///
    /// Returns [`ContentError::Invalid`] with the first violation.
    pub fn validate(&self) -> Result<(), ContentError> {
        if self.id.trim().is_empty() {
            return Err(invalid("slide id must not be empty"));
        }
        self.background.validate()?;
        if let Some(media) = &self.background_media {
            media.validate()?;
        }
        self.transition.validate()?;
        if self.auto_advance_seconds > 3_600 {
            return Err(invalid(
                "slide auto-advance interval must not exceed 3600 seconds",
            ));
        }
        let mut ids = std::collections::HashSet::new();
        for element in &self.elements {
            element.validate()?;
            if !ids.insert(element.id.as_str()) {
                return Err(invalid(format!(
                    "slide {} contains duplicate element id {}",
                    self.id, element.id
                )));
            }
        }
        Ok(())
    }
}

/// Presentation metadata.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PresentationMetadata {
    /// Presentation title.
    pub title: String,
    /// One-line subtitle.
    pub subtitle: String,
    /// Author or organisation.
    pub author: String,
    /// Longer description.
    pub description: String,
    /// BCP 47 language tag.
    pub language: String,
    /// Free-form tags.
    pub tags: Vec<String>,
}

impl Default for PresentationMetadata {
    fn default() -> Self {
        Self {
            title: "Untitled presentation".to_owned(),
            subtitle: String::new(),
            author: String::new(),
            description: String::new(),
            language: "en".to_owned(),
            tags: Vec::new(),
        }
    }
}

/// Where the top/down bands sit relative to the main text.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum BandPlacement {
    /// Bands hug the frame edges (historical layout).
    #[default]
    Edges,
    /// Top and bottom bands sit close to the main text as one stack.
    Grouped,
}

impl BandPlacement {
    pub const ALL: [Self; 2] = [Self::Edges, Self::Grouped];
    pub const fn id(self) -> &'static str {
        match self { Self::Edges => "edges", Self::Grouped => "grouped" }
    }
    pub const fn label(self) -> &'static str {
        match self { Self::Edges => "Screen edges", Self::Grouped => "Close to main" }
    }
}

const fn default_scrim_opacity() -> f32 { 0.45 }
const fn default_top_font_size() -> f32 { 50.0 }
const fn default_bottom_font_size() -> f32 { 35.0 }
const fn default_font_weight() -> u16 { 700 }
fn default_shadow_color() -> Color { Color::rgba(0, 0, 0, 204) }

/// Presentation/projection theme: a reusable visual system for slides.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Theme {
    /// Stable theme identifier.
    pub id: String,
    /// Display name.
    pub name: String,
    /// Background used by renderers (solid/gradient/image fallback).
    pub background: Background,
    /// Primary text colour.
    pub foreground: Color,
    /// Accent colour (top band / accents).
    pub accent: Color,
    /// Body/main font family.
    pub font_family: String,
    /// Heading font family.
    pub heading_font_family: String,
    /// Main (centre) lyric/verse size in 1920×1080 design pixels.
    pub body_size: f32,
    /// Title/heading size in logical pixels.
    pub title_size: f32,
    /// Built-in theme marker; built-in themes may still be duplicated.
    pub builtin: bool,
    #[serde(default = "default_font_weight")]
    pub font_weight: u16,
    #[serde(default)]
    pub line_height: Option<f32>,
    #[serde(default)]
    pub align: HorizontalAlign,
    #[serde(default = "default_scrim_opacity")]
    pub scrim_opacity: f32,
    #[serde(default)]
    pub blur_amount: f32,
    #[serde(default = "default_shadow_color")]
    pub shadow_color: Color,
    #[serde(default)]
    pub lower_third_style: bool,
    #[serde(default)]
    pub italic: bool,
    #[serde(default)]
    pub text_transform: TextTransform,
    #[serde(default)]
    pub letter_spacing_em: f32,
    #[serde(default = "default_top_font_size")]
    pub top_font_size: f32,
    #[serde(default = "default_bottom_font_size")]
    pub bottom_font_size: f32,
    #[serde(default = "default_true")]
    pub show_top_zone: bool,
    #[serde(default = "default_true")]
    pub show_bottom_zone: bool,
    #[serde(default)]
    pub band_placement: BandPlacement,
    #[serde(default)]
    pub main_vertical_align: VerticalAlign,
    #[serde(default)]
    pub safe_margins: SafeAreaMargins,
    #[serde(default)]
    pub lyric_motion: LyricMotionSettings,
    /// Electron-compatible media URL metadata for theme cards/imports.
    #[serde(default)]
    pub background_url: Option<String>,
    /// `image` or `video` when `background_url` is supplied.
    #[serde(default)]
    pub background_type: Option<String>,
    /// Vault asset backing the theme background, when known.
    #[serde(default)]
    pub background_asset_id: Option<String>,
}

impl Default for Theme {
    fn default() -> Self {
        Self {
            id: "theme-default".to_owned(),
            name: "Default".to_owned(),
            background: Background::Solid { color: Color::rgb(18, 22, 28) },
            foreground: Color::WHITE,
            accent: Color::rgb(99, 102, 241),
            font_family: "Inter".to_owned(),
            heading_font_family: "Inter".to_owned(),
            body_size: 120.0,
            title_size: 96.0,
            builtin: false,
            font_weight: 700,
            line_height: None,
            align: HorizontalAlign::Center,
            scrim_opacity: 0.45,
            blur_amount: 0.0,
            shadow_color: Color::rgba(0, 0, 0, 204),
            lower_third_style: false,
            italic: false,
            text_transform: TextTransform::None,
            letter_spacing_em: 0.0,
            top_font_size: 50.0,
            bottom_font_size: 35.0,
            show_top_zone: true,
            show_bottom_zone: true,
            band_placement: BandPlacement::Edges,
            main_vertical_align: VerticalAlign::Middle,
            safe_margins: SafeAreaMargins::default(),
            lyric_motion: LyricMotionSettings::default(),
            background_url: None,
            background_type: None,
            background_asset_id: None,
        }
    }
}

impl Theme {
    /// Validate theme values.
    ///
    /// # Errors
    ///
    /// Returns [`ContentError::Invalid`] for empty identifiers/fonts or invalid
    /// sizes and ranges.
    pub fn validate(&self) -> Result<(), ContentError> {
        if self.id.trim().is_empty() || self.name.trim().is_empty() {
            return Err(invalid("theme id and name must not be empty"));
        }
        if self.font_family.trim().is_empty() || self.heading_font_family.trim().is_empty() {
            return Err(invalid("theme font families must not be empty"));
        }
        if !self.body_size.is_finite()
            || !(4.0..=1000.0).contains(&self.body_size)
            || !self.title_size.is_finite()
            || !(4.0..=1000.0).contains(&self.title_size)
        {
            return Err(invalid("theme font sizes are out of range"));
        }
        if !(100..=900).contains(&self.font_weight) {
            return Err(invalid("theme font weight is out of range"));
        }
        if let Some(line_height) = self.line_height
            && (!line_height.is_finite() || !(0.5..=4.0).contains(&line_height))
        {
            return Err(invalid("theme line height must be between 0.5 and 4.0"));
        }
        if !self.scrim_opacity.is_finite() || !(0.0..=1.0).contains(&self.scrim_opacity) {
            return Err(invalid("theme scrim opacity must be between 0 and 1"));
        }
        if !self.blur_amount.is_finite() || !(0.0..=40.0).contains(&self.blur_amount) {
            return Err(invalid("theme blur amount must be between 0 and 40"));
        }
        if !self.top_font_size.is_finite() || !(8.0..=70.0).contains(&self.top_font_size)
            || !self.bottom_font_size.is_finite() || !(8.0..=70.0).contains(&self.bottom_font_size)
        {
            return Err(invalid("theme top/bottom band sizes must be between 8 and 70"));
        }
        if !self.letter_spacing_em.is_finite() || self.letter_spacing_em.abs() > 1.0 {
            return Err(invalid("theme letter spacing is out of range"));
        }
        self.safe_margins
            .validate()
            .map_err(|message| invalid(message))?;
        self.lyric_motion.validate().map_err(|message| invalid(message))?;
        self.background.validate()
    }

    /// Style for a body text element.
    #[must_use]
    pub fn body_style(&self) -> TextStyle {
        let mut style = TextStyle::for_theme(&self.font_family, self.body_size, self.foreground);
        style.align = self.align;
        style.line_height = self.line_height.unwrap_or(1.25);
        style.bold = self.font_weight >= 600;
        style.italic = self.italic;
        style.text_transform = self.text_transform;
        style
    }

    /// Style for a title text element.
    #[must_use]
    pub fn title_style(&self) -> TextStyle {
        let mut style =
            TextStyle::for_theme(&self.heading_font_family, self.title_size, self.foreground);
        style.bold = true;
        style.align = self.align;
        style
    }

    /// Main size used unless the scope has been customised.
    pub const fn default_main_size(&self) -> f32 {
        self.body_size
    }
}

fn preset(
    id: &str,
    name: &str,
    font: &str,
    weight: u16,
    foreground: Color,
    accent: Color,
    align: HorizontalAlign,
    background: Background,
    background_url: Option<&str>,
    scrim: f32,
    blur: f32,
    shadow: Color,
    transform: TextTransform,
    letter_spacing_em: f32,
    lower_third: bool,
) -> Theme {
    Theme {
        id: id.to_owned(),
        name: name.to_owned(),
        background,
        foreground,
        accent,
        font_family: font.to_owned(),
        heading_font_family: font.to_owned(),
        body_size: 120.0,
        title_size: 96.0,
        builtin: true,
        font_weight: weight,
        line_height: None,
        align,
        scrim_opacity: scrim,
        blur_amount: blur,
        shadow_color: shadow,
        lower_third_style: lower_third,
        italic: false,
        text_transform: transform,
        letter_spacing_em,
        top_font_size: 50.0,
        bottom_font_size: 35.0,
        show_top_zone: true,
        show_bottom_zone: true,
        band_placement: BandPlacement::Edges,
        main_vertical_align: VerticalAlign::Middle,
        safe_margins: SafeAreaMargins::default(),
        lyric_motion: LyricMotionSettings::default(),
        background_url: background_url.map(str::to_owned),
        background_type: background_url.map(|_| "image".to_owned()),
        background_asset_id: None,
    }
}

fn gradient(start: (u8, u8, u8), end: (u8, u8, u8), angle: f32) -> Background {
    Background::Gradient {
        start: Color::rgb(start.0, start.1, start.2),
        end: Color::rgb(end.0, end.1, end.2),
        angle_degrees: angle,
    }
}

/// Built-in theme catalogue matching the 18 original Electron presets.
#[must_use]
pub fn builtin_themes() -> Vec<Theme> {
    vec![
        preset("theme-modern-worship", "Modern Worship", "Inter", 700, Color::WHITE, Color::rgb(99, 102, 241), HorizontalAlign::Center, gradient((15, 23, 42), (2, 6, 23), 160.0), Some("https://images.unsplash.com/photo-1519681393784-d120267933ba?auto=format&fit=crop&w=1920&q=80"), 0.45, 0.0, Color::rgba(0, 0, 0, 204), TextTransform::None, 0.02, false),
        preset("theme-classic-church", "Classic Church", "Cinzel", 700, Color::rgb(254, 243, 199), Color::rgb(217, 119, 6), HorizontalAlign::Center, gradient((31, 41, 55), (11, 18, 32), 155.0), Some("https://images.unsplash.com/photo-1518837695005-2083093ee35b?auto=format&fit=crop&w=1920&q=80"), 0.6, 2.0, Color::rgba(0, 0, 0, 230), TextTransform::Uppercase, 0.05, false),
        preset("theme-minimal", "Minimal Dark", "Outfit", 600, Color::rgb(248, 250, 252), Color::rgb(56, 189, 248), HorizontalAlign::Center, gradient((24, 24, 27), (9, 9, 11), 150.0), Some("https://images.unsplash.com/photo-1509198397868-475647b2a1e5?auto=format&fit=crop&w=1920&q=80"), 0.8, 8.0, Color::rgba(0, 0, 0, 128), TextTransform::None, 0.0, false),
        preset("theme-youth", "Youth Electric", "Montserrat", 800, Color::WHITE, Color::rgb(236, 72, 153), HorizontalAlign::Center, gradient((76, 29, 149), (14, 116, 144), 140.0), Some("https://images.unsplash.com/photo-1514525253161-7a46d19cd819?auto=format&fit=crop&w=1920&q=80"), 0.35, 0.0, Color::rgba(0, 0, 0, 217), TextTransform::Uppercase, 0.0, false),
        preset("theme-gold-accent", "Gold Royalty", "Playfair Display", 800, Color::rgb(255, 251, 235), Color::rgb(245, 158, 11), HorizontalAlign::Center, gradient((180, 83, 9), (120, 53, 15), 145.0), Some("https://images.unsplash.com/photo-1507525428034-b723cf961d3e?auto=format&fit=crop&w=1920&q=80"), 0.5, 0.0, Color::rgba(0, 0, 0, 230), TextTransform::None, 0.0, false),
        preset("theme-lower-third", "Lower Third Badge", "Inter", 700, Color::WHITE, Color::rgb(16, 185, 129), HorizontalAlign::Left, Background::Solid { color: Color::rgb(11, 18, 32) }, None, 0.85, 12.0, Color::rgba(0, 0, 0, 128), TextTransform::None, 0.0, true),
        preset("theme-bold-auditorium", "Bold Auditorium", "Montserrat", 800, Color::WHITE, Color::rgb(99, 102, 241), HorizontalAlign::Center, gradient((49, 46, 129), (9, 9, 11), 145.0), Some("https://images.unsplash.com/photo-1470225620780-dba8ba36b745?auto=format&fit=crop&w=1920&q=80"), 0.55, 0.0, Color::rgba(0, 0, 0, 242), TextTransform::Uppercase, 0.04, false),
        preset("theme-upper-room", "Upper Room Warmth", "Playfair Display", 700, Color::rgb(254, 243, 199), Color::rgb(245, 158, 11), HorizontalAlign::Center, gradient((67, 20, 7), (28, 25, 23), 150.0), Some("https://images.unsplash.com/photo-1519681393784-d120267933ba?auto=format&fit=crop&w=1920&q=80"), 0.65, 4.0, Color::rgba(0, 0, 0, 217), TextTransform::None, 0.0, false),
        preset("theme-scripture-editorial", "Scripture Editorial", "Playfair Display", 600, Color::rgb(248, 250, 252), Color::rgb(16, 185, 129), HorizontalAlign::Left, gradient((15, 118, 110), (5, 46, 22), 160.0), Some("https://images.unsplash.com/photo-1504052434569-70ad5836ab65?auto=format&fit=crop&w=1920&q=80"), 0.72, 6.0, Color::rgba(0, 0, 0, 204), TextTransform::None, 0.0, false),
        preset("theme-broadcast-lower-clean", "Broadcast Lower 3rd (Sky)", "Inter", 700, Color::WHITE, Color::rgb(56, 189, 248), HorizontalAlign::Left, gradient((12, 74, 110), (8, 47, 73), 150.0), None, 0.88, 10.0, Color::rgba(0, 0, 0, 191), TextTransform::None, 0.0, true),
        preset("theme-broadcast-lower-gold", "Broadcast Lower 3rd (Gold)", "Outfit", 700, Color::rgb(255, 251, 235), Color::rgb(245, 158, 11), HorizontalAlign::Left, gradient((120, 53, 15), (69, 26, 3), 150.0), None, 0.88, 10.0, Color::rgba(0, 0, 0, 204), TextTransform::None, 0.0, true),
        preset("theme-led-neon", "LED Wall Neon", "Montserrat", 800, Color::WHITE, Color::rgb(6, 182, 212), HorizontalAlign::Center, gradient((14, 116, 144), (76, 29, 149), 135.0), Some("https://images.unsplash.com/photo-1550684848-fac1c5b4e853?auto=format&fit=crop&w=1920&q=80"), 0.4, 0.0, Color::rgba(0, 0, 0, 230), TextTransform::Uppercase, 0.06, false),
        preset("theme-sermon-slate", "Sermon Teaching Slate", "Inter", 700, Color::rgb(241, 245, 249), Color::rgb(139, 92, 246), HorizontalAlign::Left, gradient((30, 27, 75), (2, 6, 23), 145.0), Some("https://images.unsplash.com/photo-1451187580459-43490279c0fa?auto=format&fit=crop&w=1920&q=80"), 0.78, 8.0, Color::rgba(0, 0, 0, 178), TextTransform::None, 0.0, false),
        preset("theme-cathedral-glass", "Cathedral Hymn", "Cinzel", 700, Color::rgb(254, 249, 195), Color::rgb(234, 179, 8), HorizontalAlign::Center, gradient((113, 63, 18), (28, 25, 23), 150.0), Some("https://images.unsplash.com/photo-1438232992991-995b7058bbb3?auto=format&fit=crop&w=1920&q=80"), 0.62, 3.0, Color::rgba(0, 0, 0, 235), TextTransform::None, 0.04, false),
        preset("theme-sunrise-grace", "Sunrise Grace", "Outfit", 700, Color::rgb(255, 241, 242), Color::rgb(251, 113, 133), HorizontalAlign::Center, gradient((190, 24, 93), (245, 158, 11), 150.0), Some("https://images.unsplash.com/photo-1470252649378-9c29740c9fa8?auto=format&fit=crop&w=1920&q=80"), 0.48, 2.0, Color::rgba(0, 0, 0, 217), TextTransform::None, 0.0, false),
        preset("theme-acoustic-night", "Acoustic Night", "Outfit", 600, Color::rgb(253, 230, 138), Color::rgb(217, 119, 6), HorizontalAlign::Center, gradient((63, 29, 11), (12, 10, 9), 150.0), Some("https://images.unsplash.com/photo-1511671782779-c97d3d27a1d4?auto=format&fit=crop&w=1920&q=80"), 0.7, 4.0, Color::rgba(0, 0, 0, 230), TextTransform::None, 0.0, false),
        preset("theme-midnight-prayer", "Midnight Prayer", "Cinzel", 700, Color::rgb(224, 231, 255), Color::rgb(129, 140, 248), HorizontalAlign::Center, gradient((30, 27, 75), (2, 6, 23), 145.0), Some("https://images.unsplash.com/photo-1419242902214-272b3f66ee7a?auto=format&fit=crop&w=1920&q=80"), 0.68, 4.0, Color::rgba(0, 0, 0, 235), TextTransform::None, 0.0, false),
        preset("theme-pure-black", "Pure Black (Clean Key)", "Inter", 800, Color::WHITE, Color::WHITE, HorizontalAlign::Center, Background::Solid { color: Color::BLACK }, None, 1.0, 0.0, Color::rgba(0, 0, 0, 242), TextTransform::None, 0.0, false),
    ]
}

/// Presentation-level configuration. Per-slide properties stay on
/// [`PresentationSlide`]; presentation-wide defaults live here so "slide
/// settings" (the global style sheet) never leak into document structure.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PresentationSettings {
    /// Transition used by new slides and as a fallback default.
    pub default_transition: Transition,
    /// Default auto-advance interval in seconds; zero disables it.
    pub default_auto_advance_seconds: u16,
    /// Whether hidden slides are skipped during normal navigation.
    pub skip_hidden_slides: bool,
}

impl Default for PresentationSettings {
    fn default() -> Self {
        Self {
            default_transition: Transition::default(),
            default_auto_advance_seconds: 0,
            skip_hidden_slides: true,
        }
    }
}

impl PresentationSettings {
    /// Validate presentation-level settings.
    ///
    /// # Errors
    ///
    /// Returns [`ContentError::Invalid`] for an unsupported transition or
    /// auto-advance interval.
    pub fn validate(&self) -> Result<(), ContentError> {
        self.default_transition.validate()?;
        if self.default_auto_advance_seconds > 3_600 {
            return Err(invalid(
                "auto-advance interval must not exceed 3600 seconds",
            ));
        }
        Ok(())
    }
}

/// Complete presentation document.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Presentation {
    /// Document format version.
    pub format_version: u32,
    /// Stable presentation identifier.
    pub id: String,
    /// Descriptive metadata.
    pub metadata: PresentationMetadata,
    /// Theme identifier.
    pub theme_id: String,
    /// Presentation-level settings.
    #[serde(default)]
    pub settings: PresentationSettings,
    /// Ordered slides.
    pub slides: Vec<PresentationSlide>,
    /// Creation timestamp.
    pub created_at: String,
    /// Last modification timestamp.
    pub updated_at: String,
}

impl Presentation {
    /// Create a presentation with one blank title slide.
    #[must_use]
    pub fn new(title: impl Into<String>) -> Self {
        let now = now_utc();
        let metadata = PresentationMetadata {
            title: title.into(),
            ..PresentationMetadata::default()
        };
        let mut slide = PresentationSlide::new("Slide 1");
        let style = TextStyle {
            font_size: 72.0,
            bold: true,
            ..TextStyle::default()
        };
        slide.elements.push(Element::text(
            metadata.title.clone(),
            Bounds::new(160.0, 360.0, 1600.0, 360.0),
            style,
        ));
        Self {
            format_version: PRESENTATION_FORMAT_VERSION,
            id: new_id("pres"),
            metadata,
            theme_id: "theme-modern-worship".to_owned(),
            settings: PresentationSettings::default(),
            slides: vec![slide],
            created_at: now.clone(),
            updated_at: now,
        }
    }

    /// Find a slide by identifier.
    #[must_use]
    pub fn slide(&self, id: &str) -> Option<&PresentationSlide> {
        self.slides.iter().find(|slide| slide.id == id)
    }

    /// Find a slide mutably.
    #[must_use]
    pub fn slide_mut(&mut self, id: &str) -> Option<&mut PresentationSlide> {
        self.slides.iter_mut().find(|slide| slide.id == id)
    }

    /// Index of a slide by identifier.
    #[must_use]
    pub fn slide_index(&self, id: &str) -> Option<usize> {
        self.slides.iter().position(|slide| slide.id == id)
    }

    /// Update the modification timestamp.
    pub fn touch(&mut self) {
        self.updated_at = now_utc();
    }

    /// Validate the complete document.
    ///
    /// # Errors
    ///
    /// Returns [`ContentError::Unsupported`] for a newer format version and
    /// [`ContentError::Invalid`] for invariant violations.
    pub fn validate(&self) -> Result<(), ContentError> {
        if self.format_version > PRESENTATION_FORMAT_VERSION {
            return Err(ContentError::Unsupported(format!(
                "presentation format version {} is newer than supported version {PRESENTATION_FORMAT_VERSION}",
                self.format_version
            )));
        }
        if self.format_version == 0 {
            return Err(invalid("presentation format version must be at least 1"));
        }
        if self.id.trim().is_empty() {
            return Err(invalid("presentation id must not be empty"));
        }
        if self.metadata.title.trim().is_empty() {
            return Err(invalid("presentation title must not be empty"));
        }
        if self.theme_id.trim().is_empty() {
            return Err(invalid("presentation must reference a theme"));
        }
        self.settings.validate()?;
        if self.slides.is_empty() {
            return Err(invalid("presentation must contain at least one slide"));
        }
        let mut slide_ids = std::collections::HashSet::new();
        for slide in &self.slides {
            slide.validate()?;
            if !slide_ids.insert(slide.id.as_str()) {
                return Err(invalid(format!(
                    "presentation contains duplicate slide id {}",
                    slide.id
                )));
            }
        }
        Ok(())
    }

    /// Duplicate a slide, giving the copy and all its elements new stable ids.
    ///
    /// # Errors
    ///
    /// Returns [`ContentError::NotFound`] when the slide does not exist.
    pub fn duplicate_slide(&mut self, slide_id: &str) -> Result<String, ContentError> {
        let index = self
            .slide_index(slide_id)
            .ok_or_else(|| ContentError::NotFound(format!("slide {slide_id}")))?;
        let mut copy = self.slides[index].clone();
        copy.id = new_id("slide");
        copy.name = format!("{} copy", copy.name);
        for element in &mut copy.elements {
            element.id = new_id("el");
        }
        let new_id = copy.id.clone();
        self.slides.insert(index + 1, copy);
        self.touch();
        Ok(new_id)
    }
}
