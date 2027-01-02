//! Live Psalm 2.0 Phase 3 content domain.
//!
//! This crate owns durable presentation documents, presentation editing
//! state, songs, an offline Bible library, service plans, Preview/Program and
//! output state, the portable project format and the aggregate
//! [`ContentWorkspace`]. It performs no UI rendering and no SQLite work; the
//! renderer and application core consume these types.

pub mod bible;
pub mod bible_language;
pub mod editor;
pub mod error;
pub mod lyric_motion;
pub mod media;
pub mod presentation;
pub mod presentation_layouts;
pub mod project;
pub mod runtime;
pub mod safe_area;
pub mod service;
pub mod slide_settings;
pub mod song;
pub mod workspace;

pub use bible::{
    BibleCatalogEntry, BibleCatalogStatus, BibleChapter, BibleFormatOptions, BibleLibrary,
    BiblePassage, BibleSearchHit, BibleSearchScope, BibleTranslation, BibleVerse, PassageContent,
    TranslationLicense, bible_catalog, bible_catalog_entry, bundled_translation_by_id,
    is_bundled_translation_id,
};
pub use editor::{Clipboard, PresentationEditor};
pub use error::ContentError;
pub use presentation::{
    Background, BandPlacement, BorderStyle, Bounds, Color, Element, ElementAlignment, ElementKind,
    HorizontalAlign, ImageCrop, ImageEffectsPatch, ImageFit, Presentation, PresentationMetadata,
    PresentationSettings, PresentationSlide, ShadowStyle, ShapeElement, ShapeGradient, ShapeKind,
    ShapePatch, TextElement, TextShadow, TextStyle, TextStylePatch, Theme, Transition,
    TransitionKind, VideoEffectsPatch, VerticalAlign, builtin_themes,
};
pub use presentation_layouts::{
    PRESENTATION_LAYOUTS, PresentationLayoutPreset, apply_layout_to_slide,
    build_presentation_layout, presentation_layout,
};
pub use media::{
    BackgroundOrigin, EffectiveBackground, MediaAsset, MediaAssetKind, MediaBackground,
    MediaCategory, infer_media_kind, resolve_effective_background, slide_has_visible_text,
    slide_is_pure_media, slide_media_background, theme_background_blur,
};
pub use project::{ImportPolicy, ImportReport, MediaReference, ProjectFile, ProjectPackage};
pub use lyric_motion::{
    LYRIC_MOTION_DRIFT_MS, LYRIC_MOTION_MAX_MS, LYRIC_MOTION_MIN_MS, LYRIC_MOTION_MOODS,
    LyricAfterMotion, LyricMotionAmount, LyricMotionCarouselFrame, LyricMotionDrift,
    LyricMotionEffect, LyricMotionFrame, LyricMotionGroup, LyricMotionLine, LyricMotionMood,
    LyricMotionPlan, LyricMotionSettings, LyricMotionToken, LyricMotionUnitState,
    LyricRevealDirection, build_lyric_motion_plan, build_lyric_motion_plan_from_lines,
    evaluate_lyric_motion, lyric_motion_final_frame, lyric_motion_order_delay,
};
pub use safe_area::{
    SAFE_AREA_DEFAULT_PERCENT, SAFE_AREA_MAX_PERCENT, SAFE_AREA_MIN_PERCENT, SafeAreaMargins,
};
pub use runtime::{
    AspectRatio, Display, OutputAssignment, OutputContent, OutputEvent, OutputManager, OutputPlan,
    OutputResolution, OutputRole, OutputSurface, PreviewProgram,
};
pub use service::{Service, ServiceItem, ServiceItemKind, ServiceItemSource, ServiceTemplate};
pub use slide_settings::{
    SlideSettings, SlideSettingsScope, SlideStyle, SlideStyleOverrides, SlideStyleSet,
    TextTransform,
};
pub use song::{SectionKind, Song, SongArrangement, SongFilter, SongSection, SongUsageAction};
pub use workspace::{
    BibleTranslationSummary, ContentBibleReadModel, ContentChanges, ContentReadModel,
    ContentRecord, ContentWorkspace, EditorReadModel, LaunchOutcome,
};
