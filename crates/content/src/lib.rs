//! Live Psalm 2.0 Phase 3 content domain.
//!
//! This crate owns durable presentation documents, presentation editing
//! state, songs, an offline Bible library, service plans, Preview/Program and
//! output state, the portable project format and the aggregate
//! [`ContentWorkspace`]. It performs no UI rendering and no SQLite work; the
//! renderer and application core consume these types.

pub mod bible;
pub mod editor;
pub mod error;
pub mod presentation;
pub mod project;
pub mod runtime;
pub mod service;
pub mod slide_settings;
pub mod song;
pub mod workspace;

pub use bible::{
    BibleChapter, BibleFormatOptions, BibleLibrary, BiblePassage, BibleSearchHit, BibleSearchScope,
    BibleTranslation, BibleVerse, PassageContent,
};
pub use editor::{Clipboard, PresentationEditor};
pub use error::ContentError;
pub use presentation::{
    Background, Bounds, Color, Element, ElementKind, HorizontalAlign, ImageFit, Presentation,
    PresentationMetadata, PresentationSettings, PresentationSlide, TextElement, TextStyle,
    TextStylePatch, Theme, Transition, TransitionKind, VerticalAlign, builtin_themes,
};
pub use project::{ImportPolicy, ImportReport, MediaReference, ProjectFile, ProjectPackage};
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
    ContentBibleReadModel, ContentChanges, ContentReadModel, ContentRecord, ContentWorkspace,
    EditorReadModel, LaunchOutcome,
};
