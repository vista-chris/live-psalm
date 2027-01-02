//! Operator media library, media-backed backgrounds and Electron-compatible
//! background resolution.
//!
//! A media asset is a durable local file entry in the operator's media vault.
//! Background layers can be attached to a single slide, a service item, the
//! whole service or a theme. Resolution follows the original app's precedence:
//! slide -> item -> global -> theme, with explicit media kind taking priority
//! over the file extension fallback.

use serde::{Deserialize, Serialize};

use crate::error::{ContentError, invalid};
use crate::presentation::{Background, PresentationSlide, Theme};

/// Kind of a library media asset.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum MediaAssetKind {
    /// Still image.
    #[default]
    Image,
    /// Video / motion loop.
    Video,
}

impl MediaAssetKind {
    /// Operator-facing label.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Image => "Image",
            Self::Video => "Video",
        }
    }

    /// Stable identifier.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Image => "image",
            Self::Video => "video",
        }
    }

    /// Parse an identifier.
    #[must_use]
    pub fn parse(value: &str) -> Option<Self> {
        match value.trim().to_ascii_lowercase().as_str() {
            "image" | "still" | "photo" => Some(Self::Image),
            "video" | "motion" | "loop" => Some(Self::Video),
            _ => None,
        }
    }
}

/// Media library shelf matching the original app's category labels.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
pub enum MediaCategory {
    /// Background images and motion loops.
    #[default]
    Backgrounds,
    /// Playable video clips.
    Videos,
    /// Still images.
    Images,
}

impl MediaCategory {
    /// Operator-facing label.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Backgrounds => "Backgrounds",
            Self::Videos => "Videos",
            Self::Images => "Images",
        }
    }

    /// Stable identifier (also the persisted label for legacy compatibility).
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        self.label()
    }

    /// Parse a category label.
    #[must_use]
    pub fn parse(value: &str) -> Option<Self> {
        match value.trim() {
            "Backgrounds" | "backgrounds" => Some(Self::Backgrounds),
            "Videos" | "videos" => Some(Self::Videos),
            "Images" | "images" => Some(Self::Images),
            _ => None,
        }
    }

    /// Shelf derived from upload intent and media kind.
    #[must_use]
    pub const fn from_usage(kind: MediaAssetKind, usage_mode_background: bool) -> Self {
        if usage_mode_background {
            Self::Backgrounds
        } else {
            match kind {
                MediaAssetKind::Video => Self::Videos,
                MediaAssetKind::Image => Self::Images,
            }
        }
    }
}

/// A durable media library asset stored by the workspace.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MediaAsset {
    /// Stable asset identifier.
    pub id: String,
    /// Display name.
    pub name: String,
    /// Media kind.
    pub kind: MediaAssetKind,
    /// Local file path (or URL for imported legacy entries).
    pub source: String,
    /// Library shelf.
    #[serde(default)]
    pub category: MediaCategory,
    /// Optional thumbnail/poster path for video tiles.
    #[serde(default)]
    pub thumbnail: Option<String>,
    /// Optional probed duration in milliseconds.
    #[serde(default)]
    pub duration_ms: Option<u64>,
}

impl MediaAsset {
    /// Build a new asset.
    #[must_use]
    pub fn new(
        id: impl Into<String>,
        name: impl Into<String>,
        kind: MediaAssetKind,
        source: impl Into<String>,
        category: MediaCategory,
    ) -> Self {
        Self {
            id: id.into(),
            name: name.into(),
            kind,
            source: source.into(),
            category,
            thumbnail: None,
            duration_ms: None,
        }
    }

    /// Validate identifiers and source.
    ///
    /// # Errors
    ///
    /// Returns [`ContentError::Invalid`] when required fields are empty.
    pub fn validate(&self) -> Result<(), ContentError> {
        if self.id.trim().is_empty() {
            return Err(invalid("media asset id must not be empty"));
        }
        if self.name.trim().is_empty() {
            return Err(invalid("media asset name must not be empty"));
        }
        if self.source.trim().is_empty() {
            return Err(invalid("media asset source must not be empty"));
        }
        Ok(())
    }
}

/// One media background layer.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MediaBackground {
    /// Local path or URL of the media.
    pub source: String,
    /// Explicit image/video kind.
    #[serde(default)]
    pub kind: MediaAssetKind,
    /// Backing library asset identifier, when known.
    #[serde(default)]
    pub asset_id: Option<String>,
}

impl MediaBackground {
    /// Build a background binding from a library asset.
    #[must_use]
    pub fn from_asset(asset: &MediaAsset) -> Self {
        Self {
            source: asset.source.clone(),
            kind: asset.kind,
            asset_id: Some(asset.id.clone()),
        }
    }

    /// Build a background binding from a raw path, inferring the kind.
    #[must_use]
    pub fn from_source(source: impl Into<String>, kind: Option<MediaAssetKind>) -> Self {
        let source = source.into();
        let kind = kind.unwrap_or_else(|| infer_media_kind(&source));
        Self {
            source,
            kind,
            asset_id: None,
        }
    }

    /// Validate the binding.
    ///
    /// # Errors
    ///
    /// Returns [`ContentError::Invalid`] for an empty source.
    pub fn validate(&self) -> Result<(), ContentError> {
        if self.source.trim().is_empty() {
            return Err(invalid("media background source must not be empty"));
        }
        Ok(())
    }

    /// Whether this layer is a video.
    #[must_use]
    pub const fn is_video(&self) -> bool {
        matches!(self.kind, MediaAssetKind::Video)
    }
}

/// Infer whether a source path looks like a video.
///
/// Untyped paths without a video extension are treated as images so they
/// never create a video that can never decode.
#[must_use]
pub fn infer_media_kind(source: &str) -> MediaAssetKind {
    let lower = source.trim().to_ascii_lowercase();
    if lower.starts_with("data:video") {
        return MediaAssetKind::Video;
    }
    let without_query = lower
        .split(['?', '#'])
        .next()
        .unwrap_or(lower.as_str());
    if [".mp4", ".webm", ".mov", ".mkv", ".m4v", ".avi"]
        .iter()
        .any(|suffix| without_query.ends_with(suffix))
    {
        MediaAssetKind::Video
    } else {
        MediaAssetKind::Image
    }
}

/// Provenance of the effective background layer.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BackgroundOrigin {
    /// Background applied to the selected slide.
    Slide,
    /// Background applied to the service item.
    Item,
    /// Background applied to every slide in the service.
    Global,
    /// Theme / Slide settings background.
    Theme,
}

impl BackgroundOrigin {
    /// Operator-facing label.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Slide => "Selected slide",
            Self::Item => "This item",
            Self::Global => "Whole service",
            Self::Theme => "Theme",
        }
    }
}

/// Resolved media background behind slide text.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EffectiveBackground {
    /// Media source path.
    pub source: String,
    /// Image/video kind.
    pub kind: MediaAssetKind,
    /// Where the background came from.
    pub origin: BackgroundOrigin,
    /// True when a media slide with no text is presenting the media itself.
    pub is_pure_media: bool,
}

impl EffectiveBackground {
    /// Whether this is a video background.
    #[must_use]
    pub const fn is_video(&self) -> bool {
        matches!(self.kind, MediaAssetKind::Video)
    }
}

/// Whether a slide carries visible non-empty text.
#[must_use]
pub fn slide_has_visible_text(slide: &PresentationSlide) -> bool {
    slide.elements.iter().any(|element| {
        element.visible
            && element.is_text()
            && matches!(&element.kind, crate::presentation::ElementKind::Text(text) if !text.content.trim().is_empty())
    })
}

/// Whether a slide is a textless foreground media slide.
#[must_use]
pub fn slide_is_pure_media(slide: &PresentationSlide) -> bool {
    !slide_has_visible_text(slide)
        && matches!(slide.background, Background::Image { .. })
}

/// Resolve the effective media background using the original app's precedence:
/// selected slide, then item layer, then service-wide layer, then theme.
#[must_use]
pub fn resolve_effective_background(
    slide: Option<&PresentationSlide>,
    theme: &Theme,
    item: Option<&MediaBackground>,
    global: Option<&MediaBackground>,
) -> Option<EffectiveBackground> {
    if let Some(slide) = slide {
        match &slide.background {
            Background::Image { source, .. } if !source.trim().is_empty() => {
                let kind = slide
                    .background_media
                    .as_ref()
                    .map(|media| media.kind)
                    .unwrap_or_else(|| infer_media_kind(source));
                return Some(EffectiveBackground {
                    source: source.clone(),
                    kind,
                    origin: BackgroundOrigin::Slide,
                    is_pure_media: !slide_has_visible_text(slide),
                });
            }
            Background::Image { .. } => {}
            Background::Solid { .. } | Background::Gradient { .. } => {
                // Explicit slide colour/gradient is a slide-level background.
                return None;
            }
            Background::Theme => {}
        }
    }
    if let Some(item) = item.filter(|layer| !layer.source.trim().is_empty()) {
        return Some(EffectiveBackground {
            source: item.source.clone(),
            kind: item.kind,
            origin: BackgroundOrigin::Item,
            is_pure_media: false,
        });
    }
    if let Some(global) = global.filter(|layer| !layer.source.trim().is_empty()) {
        return Some(EffectiveBackground {
            source: global.source.clone(),
            kind: global.kind,
            origin: BackgroundOrigin::Global,
            is_pure_media: false,
        });
    }
    if let Some(source) = theme
        .background_url
        .as_deref()
        .map(str::trim)
        .filter(|source| !source.is_empty())
    {
        let kind = theme
            .background_type
            .as_deref()
            .and_then(MediaAssetKind::parse)
            .unwrap_or_else(|| infer_media_kind(source));
        return Some(EffectiveBackground {
            source: source.to_owned(),
            kind,
            origin: BackgroundOrigin::Theme,
            is_pure_media: false,
        });
    }
    None
}

/// Theme background blur, suppressed for textless foreground media slides.
#[must_use]
pub fn theme_background_blur(
    theme: &Theme,
    background: Option<&EffectiveBackground>,
) -> f32 {
    if background.is_some_and(|background| background.is_pure_media) {
        return 0.0;
    }
    if theme.blur_amount.is_finite() {
        theme.blur_amount.clamp(0.0, 40.0)
    } else {
        0.0
    }
}

/// Return the slide background as a media background binding, if any.
#[must_use]
pub fn slide_media_background(slide: &PresentationSlide) -> Option<MediaBackground> {
    if let Background::Image { source, .. } = &slide.background
        && !source.trim().is_empty()
    {
        let kind = slide
            .background_media
            .as_ref()
            .map(|media| media.kind)
            .unwrap_or_else(|| infer_media_kind(source));
        let asset_id = slide.background_media.as_ref().and_then(|media| media.asset_id.clone());
        return Some(MediaBackground {
            source: source.clone(),
            kind,
            asset_id,
        });
    }
    None
}
