//! In-memory Phase 2 preview workspace.
//!
//! The UI is real and driven by the core, but the product engines that will
//! eventually persist and render these documents do not exist yet. This module
//! therefore owns a clearly labelled *starter preview workspace*: starter
//! presentations, scenes and library records that can be selected and edited
//! in memory for the current session. Nothing here is written to SQLite, and
//! every preview screen labels the content accordingly.

use serde::{Deserialize, Serialize};

use crate::StateError;

/// Logical width of a scene canvas.
pub const SCENE_WIDTH: i32 = 1920;
/// Logical height of a scene canvas.
pub const SCENE_HEIGHT: i32 = 1080;

fn invalid(message: impl Into<String>) -> StateError {
    StateError::InvalidWorkspaceOperation(message.into())
}

/// Horizontal text alignment for a slide.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SlideTextAlign {
    /// Align text to the left edge.
    Left,
    /// Centre text horizontally.
    Center,
    /// Align text to the right edge.
    Right,
}

impl SlideTextAlign {
    /// All alignment choices in toolbar order.
    pub const ALL: [Self; 3] = [Self::Left, Self::Center, Self::Right];

    /// Operator-facing label.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Left => "Left",
            Self::Center => "Centre",
            Self::Right => "Right",
        }
    }

    /// Stable identifier.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Left => "left",
            Self::Center => "center",
            Self::Right => "right",
        }
    }
}

/// Background preset available to preview slides.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SlideBackground {
    /// Near-black charcoal.
    Midnight,
    /// Blue-grey stage.
    Slate,
    /// Warm paper.
    Paper,
    /// Deep green.
    Forest,
}

impl SlideBackground {
    /// All background choices in selector order.
    pub const ALL: [Self; 4] = [Self::Midnight, Self::Slate, Self::Paper, Self::Forest];

    /// Operator-facing label.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Midnight => "Midnight",
            Self::Slate => "Slate",
            Self::Paper => "Paper",
            Self::Forest => "Forest",
        }
    }

    /// Stable identifier.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Midnight => "midnight",
            Self::Slate => "slate",
            Self::Paper => "paper",
            Self::Forest => "forest",
        }
    }
}

/// A preview presentation slide.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StudioSlide {
    /// Stable slide identifier.
    pub id: String,
    /// Short slide title.
    pub title: String,
    /// Main slide body.
    pub body: String,
    /// Background preset.
    pub background: SlideBackground,
    /// Font size in logical slide pixels.
    pub font_size: u16,
    /// Bold weight toggle.
    pub bold: bool,
    /// Italic style toggle.
    pub italic: bool,
    /// Text alignment.
    pub align: SlideTextAlign,
}

/// A preview presentation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StudioPresentation {
    /// Stable presentation identifier.
    pub id: String,
    /// StudioPresentation title.
    pub title: String,
    /// One-line descriptor.
    pub subtitle: String,
    /// Preview activity label.
    pub updated_label: String,
    /// Ordered slides.
    pub slides: Vec<StudioSlide>,
}

/// Optional slide fields updated by the preview editor.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SlidePatch {
    /// New title.
    pub title: Option<String>,
    /// New body.
    pub body: Option<String>,
    /// New font size (16..=140).
    pub font_size: Option<u16>,
    /// Bold style.
    pub bold: Option<bool>,
    /// Italic style.
    pub italic: Option<bool>,
    /// Text alignment.
    pub align: Option<SlideTextAlign>,
    /// Background preset.
    pub background: Option<SlideBackground>,
}

/// Layer kinds that can appear in the native scene model.
///
/// Browser sources are intentionally absent: the native-only product does not
/// embed a browser engine.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SceneLayerKind {
    /// Text layer.
    Text,
    /// Still image layer.
    Image,
    /// Video file layer.
    Video,
    /// Camera source layer.
    Camera,
    /// Screen or window capture layer.
    Capture,
    /// Solid shape layer.
    Shape,
    /// Image/logo layer.
    Logo,
    /// Live presentation layer.
    StudioSlide,
    /// NDI source layer.
    Ndi,
}

impl SceneLayerKind {
    /// Operator-facing label.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Text => "Text",
            Self::Image => "Image",
            Self::Video => "Video",
            Self::Camera => "Camera",
            Self::Capture => "Screen",
            Self::Shape => "Shape",
            Self::Logo => "Logo",
            Self::StudioSlide => "Slide",
            Self::Ndi => "NDI",
        }
    }

    /// Stable identifier.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Text => "text",
            Self::Image => "image",
            Self::Video => "video",
            Self::Camera => "camera",
            Self::Capture => "capture",
            Self::Shape => "shape",
            Self::Logo => "logo",
            Self::StudioSlide => "slide",
            Self::Ndi => "ndi",
        }
    }
}

/// One scene layer. Coordinates are in the 1920×1080 scene space.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SceneLayer {
    /// Stable layer identifier.
    pub id: String,
    /// Operator-facing name.
    pub name: String,
    /// Layer type.
    pub kind: SceneLayerKind,
    /// Left position in scene pixels.
    pub x: i32,
    /// Top position in scene pixels.
    pub y: i32,
    /// Width in scene pixels.
    pub width: i32,
    /// Height in scene pixels.
    pub height: i32,
    /// Clockwise rotation in degrees.
    pub rotation_deg: i32,
    /// Opacity percentage (0..=100).
    pub opacity: u8,
    /// Crop from the top in percent (0..=45).
    pub crop_top: u8,
    /// Crop from the right in percent (0..=45).
    pub crop_right: u8,
    /// Crop from the bottom in percent (0..=45).
    pub crop_bottom: u8,
    /// Crop from the left in percent (0..=45).
    pub crop_left: u8,
    /// Whether the layer is painted.
    pub visible: bool,
    /// Whether geometry edits are blocked.
    pub locked: bool,
    /// Schematic UI fill colour (`#RRGGBB`).
    pub fill: String,
    /// Text shown by text-like layer previews.
    pub text: String,
    /// Proportional text size for text layers (0 for non-text layers).
    pub text_size: u16,
}

/// A preview scene.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Scene {
    /// Stable scene identifier.
    pub id: String,
    /// Scene name.
    pub name: String,
    /// One-line descriptor.
    pub subtitle: String,
    /// Scene background colour (`#RRGGBB`).
    pub background: String,
    /// Layers in paint order (bottom to top).
    pub layers: Vec<SceneLayer>,
}

/// Optional layer fields updated by the scene inspector or canvas gestures.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct LayerPatch {
    /// Left position in scene pixels.
    pub x: Option<i32>,
    /// Top position in scene pixels.
    pub y: Option<i32>,
    /// Width in scene pixels.
    pub width: Option<i32>,
    /// Height in scene pixels.
    pub height: Option<i32>,
    /// Rotation in degrees.
    pub rotation_deg: Option<i32>,
    /// Opacity percentage.
    pub opacity: Option<u8>,
    /// Crop from the top in percent.
    pub crop_top: Option<u8>,
    /// Crop from the right in percent.
    pub crop_right: Option<u8>,
    /// Crop from the bottom in percent.
    pub crop_bottom: Option<u8>,
    /// Crop from the left in percent.
    pub crop_left: Option<u8>,
    /// Paint visibility.
    pub visible: Option<bool>,
    /// Geometry lock.
    pub locked: Option<bool>,
}

/// Alignment action applied to the selected scene layers.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AlignMode {
    /// Align left edges.
    Left,
    /// Centre horizontally.
    Center,
    /// Align right edges.
    Right,
    /// Align top edges.
    Top,
    /// Centre vertically.
    Middle,
    /// Align bottom edges.
    Bottom,
}

impl AlignMode {
    /// All alignments in tool order.
    pub const ALL: [Self; 6] = [
        Self::Left,
        Self::Center,
        Self::Right,
        Self::Top,
        Self::Middle,
        Self::Bottom,
    ];

    /// Operator-facing label.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Left => "Align left",
            Self::Center => "Align centre",
            Self::Right => "Align right",
            Self::Top => "Align top",
            Self::Middle => "Align middle",
            Self::Bottom => "Align bottom",
        }
    }

    /// Stable identifier.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Left => "left",
            Self::Center => "center",
            Self::Right => "right",
            Self::Top => "top",
            Self::Middle => "middle",
            Self::Bottom => "bottom",
        }
    }
}

/// Media type.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MediaKind {
    /// Still image.
    Image,
    /// Video clip.
    Video,
    /// Audio file.
    Audio,
    /// PDF/document.
    Pdf,
    /// Logo/graphic.
    Logo,
}

impl MediaKind {
    /// Operator-facing label.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Image => "Image",
            Self::Video => "Video",
            Self::Audio => "Audio",
            Self::Pdf => "PDF",
            Self::Logo => "Logo",
        }
    }

    /// Stable identifier.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Image => "image",
            Self::Video => "video",
            Self::Audio => "audio",
            Self::Pdf => "pdf",
            Self::Logo => "logo",
        }
    }
}

/// Media library folders.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MediaFolder {
    /// Every asset.
    All,
    /// Background images and loops.
    Backgrounds,
    /// Sermon series assets.
    Sermons,
    /// Announcements.
    Announcements,
    /// Audio library.
    Audio,
    /// Video library.
    Video,
    /// Image library.
    Images,
    /// Logos and marks.
    Logos,
}

impl MediaFolder {
    /// All folders in navigation order.
    pub const ALL: [Self; 8] = [
        Self::All,
        Self::Backgrounds,
        Self::Sermons,
        Self::Announcements,
        Self::Audio,
        Self::Video,
        Self::Images,
        Self::Logos,
    ];

    /// Operator-facing label.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::All => "All media",
            Self::Backgrounds => "Backgrounds",
            Self::Sermons => "Sermons",
            Self::Announcements => "Announcements",
            Self::Audio => "Audio",
            Self::Video => "Video",
            Self::Images => "Images",
            Self::Logos => "Logos",
        }
    }

    /// Stable identifier.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::All => "all",
            Self::Backgrounds => "backgrounds",
            Self::Sermons => "sermons",
            Self::Announcements => "announcements",
            Self::Audio => "audio",
            Self::Video => "video",
            Self::Images => "images",
            Self::Logos => "logos",
        }
    }
}

/// A preview media asset.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MediaItem {
    /// Stable asset identifier.
    pub id: String,
    /// Display name.
    pub name: String,
    /// Media kind.
    pub kind: MediaKind,
    /// Library folder.
    pub folder: MediaFolder,
    /// Human-readable size.
    pub size_label: String,
    /// Duration label, or `—` when not time-based.
    pub duration_label: String,
    /// Description or technical summary.
    pub detail: String,
    /// Search tags.
    pub tags: Vec<String>,
    /// Preview activity label.
    pub added_label: String,
    /// Schematic thumbnail colour A (`#RRGGBB`).
    pub color_a: String,
    /// Schematic thumbnail colour B (`#RRGGBB`).
    pub color_b: String,
}

/// A lyric section in a preview song.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SongSection {
    /// Section label, such as "Verse 1".
    pub label: String,
    /// Section lyrics.
    pub lyrics: String,
}

/// A preview song.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SongItem {
    /// Stable song identifier.
    pub id: String,
    /// Song title.
    pub title: String,
    /// Author or source.
    pub author: String,
    /// Musical key label.
    pub key: String,
    /// Tempo label.
    pub tempo: String,
    /// Search tags.
    pub tags: Vec<String>,
    /// Ordered lyric sections.
    pub sections: Vec<SongSection>,
}

/// One Bible verse in the preview corpus.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BibleVerse {
    /// Verse number.
    pub number: u16,
    /// Verse text.
    pub text: String,
}

/// A chapter in the preview corpus.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BibleChapter {
    /// Chapter number.
    pub number: u16,
    /// Verses in the preview chapter.
    pub verses: Vec<BibleVerse>,
}

/// A book in the preview corpus.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BibleBook {
    /// Canonical book name.
    pub name: String,
    /// Chapters with preview text.
    pub chapters: Vec<BibleChapter>,
}

/// A catalogue translation with optional preview passages.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BibleTranslation {
    /// Stable identifier.
    pub id: String,
    /// Abbreviation shown in chips and selectors.
    pub abbreviation: String,
    /// Display name.
    pub name: String,
    /// Language label.
    pub language: String,
    /// Whether preview text is loaded for this translation.
    pub preview_available: bool,
    /// Preview books, if any.
    pub books: Vec<BibleBook>,
}

/// Current Bible library selection.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BibleState {
    /// Catalogue entries.
    pub translations: Vec<BibleTranslation>,
    /// Selected translation id.
    pub selected_translation_id: String,
    /// Selected book name.
    pub selected_book: Option<String>,
    /// Selected chapter number.
    pub selected_chapter: Option<u16>,
    /// Selected verse number.
    pub selected_verse: Option<u16>,
}

impl BibleState {
    /// Selected translation.
    #[must_use]
    pub fn translation(&self) -> Option<&BibleTranslation> {
        self.translations
            .iter()
            .find(|translation| translation.id == self.selected_translation_id)
    }

    /// Selected book in the active translation, if it has preview text.
    #[must_use]
    pub fn book(&self) -> Option<&BibleBook> {
        let translation = self.translation()?;
        let book = self.selected_book.as_deref()?;
        translation.books.iter().find(|entry| entry.name == book)
    }

    /// Selected chapter.
    #[must_use]
    pub fn chapter(&self) -> Option<&BibleChapter> {
        let book = self.book()?;
        let chapter = self.selected_chapter?;
        book.chapters.iter().find(|entry| entry.number == chapter)
    }

    /// Selected verse.
    #[must_use]
    pub fn verse(&self) -> Option<&BibleVerse> {
        let chapter = self.chapter()?;
        let verse = self.selected_verse?;
        chapter.verses.iter().find(|entry| entry.number == verse)
    }

    /// Human-readable current reference.
    #[must_use]
    pub fn reference_label(&self) -> String {
        let Some(translation) = self.translation() else {
            return "No translation selected".to_owned();
        };
        match (
            &self.selected_book,
            self.selected_chapter,
            self.selected_verse,
        ) {
            (Some(book), Some(chapter), Some(verse)) if translation.preview_available => {
                format!("{book} {chapter}:{verse} · {}", translation.abbreviation)
            }
            _ => format!("{} · preview text not loaded", translation.abbreviation),
        }
    }

    fn apply_selection(
        &mut self,
        translation_id: Option<&str>,
        book: Option<&str>,
        chapter: Option<u16>,
        verse: Option<u16>,
    ) -> Result<(), StateError> {
        if let Some(id) = translation_id {
            let Some(translation) = self
                .translations
                .iter()
                .find(|translation| translation.id == id)
            else {
                return Err(invalid(format!("unknown Bible translation {id:?}")));
            };
            self.selected_translation_id = id.to_owned();
            if let Some(first_book) = translation.books.first() {
                let first_chapter = first_book.chapters.first();
                self.selected_book = Some(first_book.name.clone());
                self.selected_chapter = first_chapter.map(|entry| entry.number);
                self.selected_verse = first_chapter
                    .and_then(|entry| entry.verses.first())
                    .map(|entry| entry.number);
            } else {
                self.selected_book = None;
                self.selected_chapter = None;
                self.selected_verse = None;
            }
        }
        if let Some(book_name) = book {
            let (first_chapter, first_verse) = {
                let Some(translation) = self.translation() else {
                    return Err(invalid("no Bible translation is selected"));
                };
                let Some(selected_book) = translation
                    .books
                    .iter()
                    .find(|entry| entry.name == book_name)
                else {
                    return Err(invalid(format!(
                        "{} has no preview text for {book_name}",
                        translation.abbreviation
                    )));
                };
                let first_chapter = selected_book.chapters.first();
                (
                    first_chapter.map(|entry| entry.number),
                    first_chapter
                        .and_then(|entry| entry.verses.first())
                        .map(|entry| entry.number),
                )
            };
            self.selected_book = Some(book_name.to_owned());
            self.selected_chapter = first_chapter;
            self.selected_verse = first_verse;
        }
        if let Some(chapter_number) = chapter {
            let first_verse = {
                let Some(selected_book) = self.book() else {
                    return Err(invalid("choose a book with preview text first"));
                };
                let Some(selected_chapter) = selected_book
                    .chapters
                    .iter()
                    .find(|entry| entry.number == chapter_number)
                else {
                    return Err(invalid(format!(
                        "{} has no preview text for chapter {chapter_number}",
                        selected_book.name
                    )));
                };
                selected_chapter.verses.first().map(|entry| entry.number)
            };
            self.selected_chapter = Some(chapter_number);
            self.selected_verse = first_verse;
        }
        if let Some(verse_number) = verse {
            let Some(selected_chapter) = self.chapter() else {
                return Err(invalid("choose a chapter with preview text first"));
            };
            if !selected_chapter
                .verses
                .iter()
                .any(|entry| entry.number == verse_number)
            {
                return Err(invalid(format!(
                    "verse {verse_number} is not in the preview chapter"
                )));
            }
            self.selected_verse = Some(verse_number);
        }
        Ok(())
    }
}

/// A service plan item kind.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ServiceItemKind {
    /// Countdown opener.
    Countdown,
    /// Section heading.
    Header,
    /// Announcement or welcome.
    Announcement,
    /// Song item.
    Song,
    /// Scripture reading.
    Scripture,
    /// Sermon item.
    Sermon,
    /// Prayer item.
    Prayer,
    /// Closing/benediction.
    Benediction,
}

impl ServiceItemKind {
    /// Operator-facing label.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Countdown => "Countdown",
            Self::Header => "Section",
            Self::Announcement => "Announcement",
            Self::Song => "Song",
            Self::Scripture => "Scripture",
            Self::Sermon => "Sermon",
            Self::Prayer => "Prayer",
            Self::Benediction => "Benediction",
        }
    }

    /// Stable identifier.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Countdown => "countdown",
            Self::Header => "header",
            Self::Announcement => "announcement",
            Self::Song => "song",
            Self::Scripture => "scripture",
            Self::Sermon => "sermon",
            Self::Prayer => "prayer",
            Self::Benediction => "benediction",
        }
    }
}

/// One item in the preview service plan.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ServiceItem {
    /// Stable item identifier.
    pub id: String,
    /// Item kind.
    pub kind: ServiceItemKind,
    /// Item title.
    pub title: String,
    /// Supporting detail.
    pub detail: String,
    /// Planned duration.
    pub duration_label: String,
    /// Optional cue/owner label.
    pub cue_label: String,
}

/// A recent-project preview record.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProjectPreview {
    /// Stable project identifier.
    pub id: String,
    /// Project name.
    pub name: String,
    /// Project type label.
    pub kind_label: String,
    /// Preview activity label.
    pub updated_label: String,
    /// Completion percentage for the preview card.
    pub progress: u8,
}

/// What changed in the preview workspace.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum WorkspaceChange {
    /// Selected a different presentation.
    PresentationSelected {
        /// StudioPresentation identifier.
        presentation_id: String,
    },
    /// Selected a different slide.
    SlideSelected {
        /// StudioPresentation identifier.
        presentation_id: String,
        /// StudioSlide identifier.
        slide_id: String,
    },
    /// Updated slide content or styling.
    SlideUpdated {
        /// StudioSlide identifier.
        slide_id: String,
        /// StudioSlide title after the update.
        title: String,
    },
    /// Selected a different scene.
    SceneSelected {
        /// Scene identifier.
        scene_id: String,
    },
    /// Changed layer selection.
    LayerSelectionChanged {
        /// Scene identifier.
        scene_id: String,
        /// Number of selected layers.
        selected_count: usize,
    },
    /// Updated one layer.
    LayerUpdated {
        /// Scene identifier.
        scene_id: String,
        /// Layer identifier.
        layer_id: String,
        /// Layer name.
        layer_name: String,
    },
    /// Added a layer from a media asset.
    LayerAdded {
        /// Scene identifier.
        scene_id: String,
        /// New layer identifier.
        layer_id: String,
        /// New layer name.
        layer_name: String,
    },
    /// Aligned the current selection.
    SelectionAligned {
        /// Alignment mode.
        mode: AlignMode,
        /// Number of layers moved.
        moved: usize,
    },
    /// Toggled grid snapping.
    SnapChanged {
        /// Whether snapping is enabled.
        enabled: bool,
    },
    /// Changed the selected media asset.
    MediaSelectionChanged {
        /// Asset identifier, if any.
        media_id: Option<String>,
    },
    /// Changed media folder or search query.
    MediaBrowserChanged {
        /// Active folder.
        folder: MediaFolder,
        /// Active search query.
        query: String,
    },
    /// Selected a song.
    SongSelected {
        /// Song identifier.
        song_id: String,
    },
    /// Changed the song search query.
    SongQueryChanged {
        /// Active search query.
        query: String,
    },
    /// Changed Bible selection.
    BibleSelectionChanged {
        /// Translation identifier.
        translation_id: String,
        /// Reference label.
        reference: String,
    },
    /// Selected a service item.
    ServiceItemSelected {
        /// Item identifier.
        item_id: String,
    },
    /// Restored the starter preview workspace.
    WorkspaceReset,
    /// Durable Phase 3 content changed and was projected into the studio view.
    ContentChanged {
        /// Stable action summary.
        summary: String,
    },
}

impl WorkspaceChange {
    /// Stable identifier used in logs and diagnostics.
    #[must_use]
    pub const fn name(&self) -> &'static str {
        match self {
            Self::PresentationSelected { .. } => "presentation_selected",
            Self::SlideSelected { .. } => "slide_selected",
            Self::SlideUpdated { .. } => "slide_updated",
            Self::SceneSelected { .. } => "scene_selected",
            Self::LayerSelectionChanged { .. } => "layer_selection_changed",
            Self::LayerUpdated { .. } => "layer_updated",
            Self::LayerAdded { .. } => "layer_added",
            Self::SelectionAligned { .. } => "selection_aligned",
            Self::SnapChanged { .. } => "snap_changed",
            Self::MediaSelectionChanged { .. } => "media_selection_changed",
            Self::MediaBrowserChanged { .. } => "media_browser_changed",
            Self::SongSelected { .. } => "song_selected",
            Self::SongQueryChanged { .. } => "song_query_changed",
            Self::BibleSelectionChanged { .. } => "bible_selection_changed",
            Self::ServiceItemSelected { .. } => "service_item_selected",
            Self::WorkspaceReset => "workspace_reset",
            Self::ContentChanged { .. } => "content_changed",
        }
    }
}

/// Complete Phase 2 preview workspace owned by the core.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkspaceState {
    /// Selected presentation identifier.
    pub selected_presentation_id: Option<String>,
    /// Selected slide identifier.
    pub selected_slide_id: Option<String>,
    /// Program presentation identifier.
    pub program_presentation_id: Option<String>,
    /// Program slide identifier.
    pub program_slide_id: Option<String>,
    /// Preview presentations.
    pub presentations: Vec<StudioPresentation>,
    /// Selected scene identifier (shared by Live Studio and Scene Editor).
    pub selected_scene_id: Option<String>,
    /// Selected layer identifiers in the selected scene.
    pub selected_layer_ids: Vec<String>,
    /// Preview scenes.
    pub scenes: Vec<Scene>,
    /// Grid snap toggle for layer moves.
    pub snap_enabled: bool,
    /// Active media folder.
    pub media_folder: MediaFolder,
    /// Active media search query.
    pub media_query: String,
    /// Selected media asset.
    pub selected_media_id: Option<String>,
    /// Preview media assets.
    pub media: Vec<MediaItem>,
    /// Active song search query.
    pub song_query: String,
    /// Selected song.
    pub selected_song_id: Option<String>,
    /// Preview songs.
    pub songs: Vec<SongItem>,
    /// Bible library selection and preview corpus.
    pub bible: BibleState,
    /// Selected service item.
    pub selected_service_item_id: Option<String>,
    /// Preview service plan.
    pub service_plan: Vec<ServiceItem>,
    /// Preview projects for the dashboard.
    pub projects: Vec<ProjectPreview>,
}

impl WorkspaceState {
    /// Build the labelled starter preview workspace.
    #[must_use]
    pub fn starter() -> Self {
        let presentations = starter_presentations();
        let scenes = starter_scenes();
        let media = starter_media();
        let songs = starter_songs();
        let bible = starter_bible();
        let service_plan = starter_service_plan();
        let default_presentation = presentations
            .iter()
            .find(|presentation| presentation.id == "pres-welcome")
            .or_else(|| presentations.first());
        let selected_slide_id = default_presentation
            .and_then(|presentation| presentation.slides.first())
            .map(|slide| slide.id.clone());
        let default_service_item = service_plan
            .iter()
            .find(|item| item.id == "service-welcome")
            .or_else(|| service_plan.first());
        Self {
            selected_presentation_id: default_presentation.map(|entry| entry.id.clone()),
            selected_slide_id,
            program_presentation_id: None,
            program_slide_id: None,
            presentations,
            selected_scene_id: scenes.first().map(|entry| entry.id.clone()),
            selected_layer_ids: vec!["scene-main-text".to_owned()],
            scenes,
            snap_enabled: true,
            media_folder: MediaFolder::All,
            media_query: String::new(),
            selected_media_id: media.first().map(|entry| entry.id.clone()),
            media,
            song_query: String::new(),
            selected_song_id: songs.first().map(|entry| entry.id.clone()),
            songs,
            bible,
            selected_service_item_id: default_service_item.map(|entry| entry.id.clone()),
            service_plan,
            projects: starter_projects(),
        }
    }

    /// Selected presentation.
    #[must_use]
    pub fn selected_presentation(&self) -> Option<&StudioPresentation> {
        let id = self.selected_presentation_id.as_deref()?;
        self.presentations.iter().find(|entry| entry.id == id)
    }

    /// Selected slide and its owning presentation.
    #[must_use]
    pub fn selected_slide(&self) -> Option<(&StudioPresentation, &StudioSlide)> {
        let presentation = self.selected_presentation()?;
        let id = self.selected_slide_id.as_deref()?;
        let slide = presentation.slides.iter().find(|entry| entry.id == id)?;
        Some((presentation, slide))
    }

    /// Program presentation, if anything is on air.
    #[must_use]
    pub fn program_presentation(&self) -> Option<&StudioPresentation> {
        let id = self.program_presentation_id.as_deref()?;
        self.presentations.iter().find(|entry| entry.id == id)
    }

    /// Program slide and its owning presentation.
    #[must_use]
    pub fn program_slide(&self) -> Option<(&StudioPresentation, &StudioSlide)> {
        let presentation = self.program_presentation()?;
        let id = self.program_slide_id.as_deref()?;
        let slide = presentation.slides.iter().find(|entry| entry.id == id)?;
        Some((presentation, slide))
    }

    /// Selected scene.
    #[must_use]
    pub fn selected_scene(&self) -> Option<&Scene> {
        let id = self.selected_scene_id.as_deref()?;
        self.scenes.iter().find(|entry| entry.id == id)
    }

    /// Selected scene, mutably.
    fn selected_scene_mut(&mut self) -> Result<&mut Scene, StateError> {
        let id = self
            .selected_scene_id
            .clone()
            .ok_or_else(|| invalid("no scene is selected"))?;
        self.scenes
            .iter_mut()
            .find(|entry| entry.id == id)
            .ok_or_else(|| invalid(format!("unknown scene {id:?}")))
    }

    /// Selected layer in the selected scene, if exactly one is selected.
    #[must_use]
    pub fn selected_layer(&self) -> Option<&SceneLayer> {
        let scene = self.selected_scene()?;
        if self.selected_layer_ids.len() != 1 {
            return None;
        }
        let id = self.selected_layer_ids.first()?;
        scene.layers.iter().find(|entry| &entry.id == id)
    }

    /// Select a presentation and its first slide.
    ///
    /// # Errors
    ///
    /// Returns [`StateError::InvalidWorkspaceOperation`] for an unknown id.
    pub fn select_presentation(&mut self, id: &str) -> Result<WorkspaceChange, StateError> {
        let presentation = self
            .presentations
            .iter()
            .find(|entry| entry.id == id)
            .ok_or_else(|| invalid(format!("unknown presentation {id:?}")))?;
        self.selected_presentation_id = Some(id.to_owned());
        self.selected_slide_id = presentation.slides.first().map(|slide| slide.id.clone());
        Ok(WorkspaceChange::PresentationSelected {
            presentation_id: id.to_owned(),
        })
    }

    /// Select a slide inside a presentation.
    ///
    /// # Errors
    ///
    /// Returns [`StateError::InvalidWorkspaceOperation`] when the presentation
    /// or slide does not exist or the slide is not part of that presentation.
    pub fn select_slide(
        &mut self,
        presentation_id: &str,
        slide_id: &str,
    ) -> Result<WorkspaceChange, StateError> {
        let presentation = self
            .presentations
            .iter()
            .find(|entry| entry.id == presentation_id)
            .ok_or_else(|| invalid(format!("unknown presentation {presentation_id:?}")))?;
        if !presentation.slides.iter().any(|slide| slide.id == slide_id) {
            return Err(invalid(format!(
                "slide {slide_id:?} is not in presentation {presentation_id:?}"
            )));
        }
        self.selected_presentation_id = Some(presentation_id.to_owned());
        self.selected_slide_id = Some(slide_id.to_owned());
        Ok(WorkspaceChange::SlideSelected {
            presentation_id: presentation_id.to_owned(),
            slide_id: slide_id.to_owned(),
        })
    }

    /// Move the slide selection by `delta` positions within the selected
    /// presentation, clamping at the ends.
    ///
    /// # Errors
    ///
    /// Returns [`StateError::InvalidWorkspaceOperation`] if no slide is
    /// selected.
    pub fn step_slide(&mut self, delta: i32) -> Result<WorkspaceChange, StateError> {
        let (presentation_id, slides_len, current_index) = {
            let (presentation, slide) = self
                .selected_slide()
                .ok_or_else(|| invalid("no slide is selected"))?;
            let index = presentation
                .slides
                .iter()
                .position(|entry| entry.id == slide.id)
                .unwrap_or(0);
            (presentation.id.clone(), presentation.slides.len(), index)
        };
        if slides_len == 0 {
            return Err(invalid("the presentation has no slides"));
        }
        let next_index = (current_index as i64 + i64::from(delta))
            .clamp(0, slides_len.saturating_sub(1) as i64) as usize;
        let next_id = self
            .presentations
            .iter()
            .find(|entry| entry.id == presentation_id)
            .and_then(|entry| entry.slides.get(next_index))
            .map(|slide| slide.id.clone())
            .ok_or_else(|| invalid("slide index is out of range"))?;
        self.selected_slide_id = Some(next_id.clone());
        Ok(WorkspaceChange::SlideSelected {
            presentation_id,
            slide_id: next_id,
        })
    }

    /// Apply a validated patch to one slide.
    ///
    /// # Errors
    ///
    /// Returns [`StateError::InvalidWorkspaceOperation`] for unknown ids or
    /// out-of-range values. No partial mutation is performed on failure.
    pub fn update_slide(
        &mut self,
        presentation_id: &str,
        slide_id: &str,
        patch: SlidePatch,
    ) -> Result<WorkspaceChange, StateError> {
        if let Some(title) = &patch.title
            && title.chars().count() > 120
        {
            return Err(invalid("slide title must be 120 characters or fewer"));
        }
        if let Some(body) = &patch.body
            && body.chars().count() > 1200
        {
            return Err(invalid("slide body must be 1200 characters or fewer"));
        }
        if let Some(font_size) = patch.font_size
            && !(16..=140).contains(&font_size)
        {
            return Err(invalid("font size must be between 16 and 140"));
        }
        let presentation = self
            .presentations
            .iter_mut()
            .find(|entry| entry.id == presentation_id)
            .ok_or_else(|| invalid(format!("unknown presentation {presentation_id:?}")))?;
        let slide = presentation
            .slides
            .iter_mut()
            .find(|entry| entry.id == slide_id)
            .ok_or_else(|| invalid(format!("unknown slide {slide_id:?}")))?;
        if let Some(title) = patch.title {
            slide.title = title;
        }
        if let Some(body) = patch.body {
            slide.body = body;
        }
        if let Some(font_size) = patch.font_size {
            slide.font_size = font_size;
        }
        if let Some(bold) = patch.bold {
            slide.bold = bold;
        }
        if let Some(italic) = patch.italic {
            slide.italic = italic;
        }
        if let Some(align) = patch.align {
            slide.align = align;
        }
        if let Some(background) = patch.background {
            slide.background = background;
        }
        let title = slide.title.clone();
        Ok(WorkspaceChange::SlideUpdated {
            slide_id: slide_id.to_owned(),
            title,
        })
    }

    /// Select a scene and clear layer selection.
    ///
    /// # Errors
    ///
    /// Returns [`StateError::InvalidWorkspaceOperation`] for an unknown id.
    pub fn select_scene(&mut self, id: &str) -> Result<WorkspaceChange, StateError> {
        if !self.scenes.iter().any(|scene| scene.id == id) {
            return Err(invalid(format!("unknown scene {id:?}")));
        }
        self.selected_scene_id = Some(id.to_owned());
        self.selected_layer_ids.clear();
        Ok(WorkspaceChange::SceneSelected {
            scene_id: id.to_owned(),
        })
    }

    /// Select, toggle or clear layer selection.
    ///
    /// # Errors
    ///
    /// Returns [`StateError::InvalidWorkspaceOperation`] if the scene or layer
    /// does not exist.
    pub fn select_layer(
        &mut self,
        scene_id: &str,
        layer_id: Option<&str>,
        additive: bool,
    ) -> Result<WorkspaceChange, StateError> {
        let scene = self
            .scenes
            .iter()
            .find(|entry| entry.id == scene_id)
            .ok_or_else(|| invalid(format!("unknown scene {scene_id:?}")))?;
        if self.selected_scene_id.as_deref() != Some(scene_id) {
            self.selected_scene_id = Some(scene_id.to_owned());
            self.selected_layer_ids.clear();
        }
        match layer_id {
            None => self.selected_layer_ids.clear(),
            Some(layer_id) => {
                if !scene.layers.iter().any(|layer| layer.id == layer_id) {
                    return Err(invalid(format!("unknown layer {layer_id:?}")));
                }
                if additive {
                    if let Some(index) = self
                        .selected_layer_ids
                        .iter()
                        .position(|entry| entry == layer_id)
                    {
                        self.selected_layer_ids.remove(index);
                    } else {
                        self.selected_layer_ids.push(layer_id.to_owned());
                    }
                } else {
                    self.selected_layer_ids = vec![layer_id.to_owned()];
                }
            }
        }
        Ok(WorkspaceChange::LayerSelectionChanged {
            scene_id: scene_id.to_owned(),
            selected_count: self.selected_layer_ids.len(),
        })
    }

    /// Apply a validated patch to a layer.
    ///
    /// Visibility and lock changes are allowed on locked layers; geometry,
    /// opacity and crop changes are rejected while locked.
    ///
    /// # Errors
    ///
    /// Returns [`StateError::InvalidWorkspaceOperation`] for unknown ids,
    /// out-of-range values or geometry edits on a locked layer. Validation is
    /// complete before any field is written.
    pub fn update_layer(
        &mut self,
        scene_id: &str,
        layer_id: &str,
        patch: LayerPatch,
    ) -> Result<WorkspaceChange, StateError> {
        validate_layer_patch(&patch)?;
        let scene = self
            .scenes
            .iter_mut()
            .find(|entry| entry.id == scene_id)
            .ok_or_else(|| invalid(format!("unknown scene {scene_id:?}")))?;
        let layer = scene
            .layers
            .iter_mut()
            .find(|entry| entry.id == layer_id)
            .ok_or_else(|| invalid(format!("unknown layer {layer_id:?}")))?;
        let geometry_changed = patch.x.is_some()
            || patch.y.is_some()
            || patch.width.is_some()
            || patch.height.is_some()
            || patch.rotation_deg.is_some()
            || patch.opacity.is_some()
            || patch.crop_top.is_some()
            || patch.crop_right.is_some()
            || patch.crop_bottom.is_some()
            || patch.crop_left.is_some();
        if geometry_changed && layer.locked {
            return Err(invalid(format!(
                "layer {:?} is locked; unlock it before changing geometry",
                layer.name
            )));
        }
        apply_layer_patch(layer, &patch);
        Ok(WorkspaceChange::LayerUpdated {
            scene_id: scene_id.to_owned(),
            layer_id: layer_id.to_owned(),
            layer_name: layer.name.clone(),
        })
    }

    /// Move one layer by a scene-space delta, applying grid snapping when
    /// enabled. Locked layers reject the move.
    ///
    /// # Errors
    ///
    /// Returns [`StateError::InvalidWorkspaceOperation`] for unknown ids,
    /// locked layers or an excessive delta.
    pub fn nudge_layer(
        &mut self,
        scene_id: &str,
        layer_id: &str,
        dx: i32,
        dy: i32,
    ) -> Result<WorkspaceChange, StateError> {
        if dx.unsigned_abs() > 600 || dy.unsigned_abs() > 600 {
            return Err(invalid("layer move is too large"));
        }
        let snap = self.snap_enabled;
        let scene = self
            .scenes
            .iter_mut()
            .find(|entry| entry.id == scene_id)
            .ok_or_else(|| invalid(format!("unknown scene {scene_id:?}")))?;
        let layer = scene
            .layers
            .iter_mut()
            .find(|entry| entry.id == layer_id)
            .ok_or_else(|| invalid(format!("unknown layer {layer_id:?}")))?;
        if layer.locked {
            return Err(invalid(format!(
                "layer {:?} is locked; unlock it before moving",
                layer.name
            )));
        }
        let mut x = layer.x.saturating_add(dx);
        let mut y = layer.y.saturating_add(dy);
        if snap {
            x = snap_to_grid(x);
            y = snap_to_grid(y);
        }
        x = x.clamp(-SCENE_WIDTH, SCENE_WIDTH);
        y = y.clamp(-SCENE_HEIGHT, SCENE_HEIGHT);
        layer.x = x;
        layer.y = y;
        Ok(WorkspaceChange::LayerUpdated {
            scene_id: scene_id.to_owned(),
            layer_id: layer_id.to_owned(),
            layer_name: layer.name.clone(),
        })
    }

    /// Align selected unlocked layers to the canvas (single selection) or to
    /// their combined bounds (multi-selection).
    ///
    /// # Errors
    ///
    /// Returns [`StateError::InvalidWorkspaceOperation`] if no movable layer
    /// is selected.
    pub fn align_selection(&mut self, mode: AlignMode) -> Result<WorkspaceChange, StateError> {
        let selected_ids = self.selected_layer_ids.clone();
        let scene = self.selected_scene_mut()?;
        let selected: Vec<&SceneLayer> = scene
            .layers
            .iter()
            .filter(|layer| selected_ids.iter().any(|id| id == &layer.id))
            .collect();
        if selected.is_empty() {
            return Err(invalid("select at least one layer to align"));
        }
        let target = if selected.len() == 1 {
            (0, 0, SCENE_WIDTH, SCENE_HEIGHT)
        } else {
            let left = selected.iter().map(|layer| layer.x).min().unwrap_or(0);
            let top = selected.iter().map(|layer| layer.y).min().unwrap_or(0);
            let right = selected
                .iter()
                .map(|layer| layer.x + layer.width)
                .max()
                .unwrap_or(SCENE_WIDTH);
            let bottom = selected
                .iter()
                .map(|layer| layer.y + layer.height)
                .max()
                .unwrap_or(SCENE_HEIGHT);
            (left, top, right, bottom)
        };
        let moveable: Vec<usize> = scene
            .layers
            .iter()
            .enumerate()
            .filter(|(_, layer)| selected_ids.iter().any(|id| id == &layer.id) && !layer.locked)
            .map(|(index, _)| index)
            .collect();
        if moveable.is_empty() {
            return Err(invalid("every selected layer is locked"));
        }
        let mut moved = 0_usize;
        for index in moveable {
            let layer = &mut scene.layers[index];
            match mode {
                AlignMode::Left => layer.x = target.0,
                AlignMode::Center => layer.x = target.0 + (target.2 - target.0 - layer.width) / 2,
                AlignMode::Right => layer.x = target.2 - layer.width,
                AlignMode::Top => layer.y = target.1,
                AlignMode::Middle => layer.y = target.1 + (target.3 - target.1 - layer.height) / 2,
                AlignMode::Bottom => layer.y = target.3 - layer.height,
            }
            moved += 1;
        }
        Ok(WorkspaceChange::SelectionAligned { mode, moved })
    }

    /// Enable or disable grid snapping.
    #[must_use]
    pub fn set_snap_enabled(&mut self, enabled: bool) -> WorkspaceChange {
        self.snap_enabled = enabled;
        WorkspaceChange::SnapChanged { enabled }
    }

    /// Add a visual layer to a scene from a media asset. Audio and PDF assets
    /// are rejected because they are not visual layer sources.
    ///
    /// # Errors
    ///
    /// Returns [`StateError::InvalidWorkspaceOperation`] for unknown ids or
    /// non-visual asset kinds.
    pub fn add_media_layer(
        &mut self,
        scene_id: &str,
        media_id: &str,
    ) -> Result<WorkspaceChange, StateError> {
        let media = self
            .media
            .iter()
            .find(|entry| entry.id == media_id)
            .ok_or_else(|| invalid(format!("unknown media asset {media_id:?}")))?
            .clone();
        let (kind, width, height) = match media.kind {
            MediaKind::Image => (SceneLayerKind::Image, 1440, 810),
            MediaKind::Video => (SceneLayerKind::Video, 1440, 810),
            MediaKind::Logo => (SceneLayerKind::Logo, 320, 320),
            MediaKind::Audio | MediaKind::Pdf => {
                return Err(invalid(format!(
                    "{} assets cannot be added as visual scene layers",
                    media.kind.label()
                )));
            }
        };
        let scene = self
            .scenes
            .iter_mut()
            .find(|entry| entry.id == scene_id)
            .ok_or_else(|| invalid(format!("unknown scene {scene_id:?}")))?;
        let layer_id = next_unique_id(&scene.layers, "layer-media");
        let layer = SceneLayer {
            id: layer_id.clone(),
            name: media.name.clone(),
            kind,
            x: (SCENE_WIDTH - width) / 2,
            y: (SCENE_HEIGHT - height) / 2,
            width,
            height,
            rotation_deg: 0,
            opacity: 100,
            crop_top: 0,
            crop_right: 0,
            crop_bottom: 0,
            crop_left: 0,
            visible: true,
            locked: false,
            fill: media.color_a.clone(),
            text: String::new(),
            text_size: 0,
        };
        scene.layers.push(layer);
        self.selected_scene_id = Some(scene_id.to_owned());
        self.selected_layer_ids = vec![layer_id.clone()];
        Ok(WorkspaceChange::LayerAdded {
            scene_id: scene_id.to_owned(),
            layer_id,
            layer_name: media.name,
        })
    }

    /// Select or clear the active media asset.
    ///
    /// # Errors
    ///
    /// Returns [`StateError::InvalidWorkspaceOperation`] for an unknown id.
    pub fn select_media(&mut self, id: Option<&str>) -> Result<WorkspaceChange, StateError> {
        if let Some(id) = id
            && !self.media.iter().any(|item| item.id == id)
        {
            return Err(invalid(format!("unknown media asset {id:?}")));
        }
        self.selected_media_id = id.map(str::to_owned);
        Ok(WorkspaceChange::MediaSelectionChanged {
            media_id: self.selected_media_id.clone(),
        })
    }

    /// Change the media folder and keep selection only if the asset remains
    /// visible in the filtered list.
    ///
    /// # Errors
    ///
    /// Returns [`StateError::InvalidWorkspaceOperation`] when the query is too
    /// long.
    pub fn set_media_folder(&mut self, folder: MediaFolder) -> Result<WorkspaceChange, StateError> {
        self.media_folder = folder;
        self.ensure_media_selection_visible();
        Ok(WorkspaceChange::MediaBrowserChanged {
            folder: self.media_folder,
            query: self.media_query.clone(),
        })
    }

    /// Change the media search query.
    ///
    /// # Errors
    ///
    /// Returns [`StateError::InvalidWorkspaceOperation`] when the query is too
    /// long.
    pub fn set_media_query(&mut self, query: String) -> Result<WorkspaceChange, StateError> {
        if query.chars().count() > 80 {
            return Err(invalid("media search must be 80 characters or fewer"));
        }
        self.media_query = query;
        self.ensure_media_selection_visible();
        Ok(WorkspaceChange::MediaBrowserChanged {
            folder: self.media_folder,
            query: self.media_query.clone(),
        })
    }

    /// Media assets visible under the active folder and query.
    #[must_use]
    pub fn filtered_media(&self) -> Vec<&MediaItem> {
        let query = self.media_query.trim().to_lowercase();
        self.media
            .iter()
            .filter(|item| {
                self.media_folder == MediaFolder::All || item.folder == self.media_folder
            })
            .filter(|item| {
                query.is_empty()
                    || item.name.to_lowercase().contains(&query)
                    || item.detail.to_lowercase().contains(&query)
                    || item.kind.label().to_lowercase().contains(&query)
                    || item
                        .tags
                        .iter()
                        .any(|tag| tag.to_lowercase().contains(&query))
            })
            .collect()
    }

    fn ensure_media_selection_visible(&mut self) {
        if let Some(selected) = self.selected_media_id.as_deref()
            && !self.filtered_media().iter().any(|item| item.id == selected)
        {
            self.selected_media_id = None;
        }
    }

    /// Select a song.
    ///
    /// # Errors
    ///
    /// Returns [`StateError::InvalidWorkspaceOperation`] for an unknown id.
    pub fn select_song(&mut self, id: &str) -> Result<WorkspaceChange, StateError> {
        if !self.songs.iter().any(|song| song.id == id) {
            return Err(invalid(format!("unknown song {id:?}")));
        }
        self.selected_song_id = Some(id.to_owned());
        Ok(WorkspaceChange::SongSelected {
            song_id: id.to_owned(),
        })
    }

    /// Change the song search query.
    ///
    /// # Errors
    ///
    /// Returns [`StateError::InvalidWorkspaceOperation`] when the query is too
    /// long.
    pub fn set_song_query(&mut self, query: String) -> Result<WorkspaceChange, StateError> {
        if query.chars().count() > 80 {
            return Err(invalid("song search must be 80 characters or fewer"));
        }
        self.song_query = query;
        if let Some(selected) = self.selected_song_id.as_deref()
            && !self.filtered_songs().iter().any(|song| song.id == selected)
        {
            self.selected_song_id = None;
        }
        Ok(WorkspaceChange::SongQueryChanged {
            query: self.song_query.clone(),
        })
    }

    /// Songs visible under the active query.
    #[must_use]
    pub fn filtered_songs(&self) -> Vec<&SongItem> {
        let query = self.song_query.trim().to_lowercase();
        self.songs
            .iter()
            .filter(|song| {
                query.is_empty()
                    || song.title.to_lowercase().contains(&query)
                    || song.author.to_lowercase().contains(&query)
                    || song
                        .tags
                        .iter()
                        .any(|tag| tag.to_lowercase().contains(&query))
                    || song
                        .sections
                        .iter()
                        .any(|section| section.lyrics.to_lowercase().contains(&query))
            })
            .collect()
    }

    /// Update Bible translation, book, chapter or verse selection.
    ///
    /// # Errors
    ///
    /// Returns [`StateError::InvalidWorkspaceOperation`] for unknown ids or a
    /// chapter/verse not present in the preview corpus.
    pub fn update_bible_selection(
        &mut self,
        translation_id: Option<&str>,
        book: Option<&str>,
        chapter: Option<u16>,
        verse: Option<u16>,
    ) -> Result<WorkspaceChange, StateError> {
        self.bible
            .apply_selection(translation_id, book, chapter, verse)?;
        Ok(WorkspaceChange::BibleSelectionChanged {
            translation_id: self.bible.selected_translation_id.clone(),
            reference: self.bible.reference_label(),
        })
    }

    /// Select a service-plan item.
    ///
    /// # Errors
    ///
    /// Returns [`StateError::InvalidWorkspaceOperation`] for an unknown id.
    pub fn select_service_item(&mut self, id: &str) -> Result<WorkspaceChange, StateError> {
        if !self.service_plan.iter().any(|item| item.id == id) {
            return Err(invalid(format!("unknown service item {id:?}")));
        }
        self.selected_service_item_id = Some(id.to_owned());
        Ok(WorkspaceChange::ServiceItemSelected {
            item_id: id.to_owned(),
        })
    }

    /// Restore the starter preview workspace.
    #[must_use]
    pub fn reset(&mut self) -> WorkspaceChange {
        *self = Self::starter();
        WorkspaceChange::WorkspaceReset
    }
}

fn validate_layer_patch(patch: &LayerPatch) -> Result<(), StateError> {
    if let Some(x) = patch.x
        && !(-SCENE_WIDTH..=SCENE_WIDTH).contains(&x)
    {
        return Err(invalid(format!(
            "layer x must be between -{SCENE_WIDTH} and {SCENE_WIDTH}"
        )));
    }
    if let Some(y) = patch.y
        && !(-SCENE_HEIGHT..=SCENE_HEIGHT).contains(&y)
    {
        return Err(invalid(format!(
            "layer y must be between -{SCENE_HEIGHT} and {SCENE_HEIGHT}"
        )));
    }
    if let Some(width) = patch.width
        && !(24..=SCENE_WIDTH).contains(&width)
    {
        return Err(invalid(format!(
            "layer width must be between 24 and {SCENE_WIDTH}"
        )));
    }
    if let Some(height) = patch.height
        && !(24..=SCENE_HEIGHT).contains(&height)
    {
        return Err(invalid(format!(
            "layer height must be between 24 and {SCENE_HEIGHT}"
        )));
    }
    if let Some(rotation) = patch.rotation_deg
        && !(-180..=180).contains(&rotation)
    {
        return Err(invalid("rotation must be between -180 and 180 degrees"));
    }
    if let Some(opacity) = patch.opacity
        && opacity > 100
    {
        return Err(invalid("opacity must be between 0 and 100"));
    }
    for crop in [
        patch.crop_top,
        patch.crop_right,
        patch.crop_bottom,
        patch.crop_left,
    ]
    .into_iter()
    .flatten()
    {
        if crop > 45 {
            return Err(invalid("crop must be between 0 and 45 percent"));
        }
    }
    Ok(())
}

fn apply_layer_patch(layer: &mut SceneLayer, patch: &LayerPatch) {
    if let Some(x) = patch.x {
        layer.x = x;
    }
    if let Some(y) = patch.y {
        layer.y = y;
    }
    if let Some(width) = patch.width {
        layer.width = width;
    }
    if let Some(height) = patch.height {
        layer.height = height;
    }
    if let Some(rotation_deg) = patch.rotation_deg {
        layer.rotation_deg = rotation_deg;
    }
    if let Some(opacity) = patch.opacity {
        layer.opacity = opacity;
    }
    if let Some(crop_top) = patch.crop_top {
        layer.crop_top = crop_top;
    }
    if let Some(crop_right) = patch.crop_right {
        layer.crop_right = crop_right;
    }
    if let Some(crop_bottom) = patch.crop_bottom {
        layer.crop_bottom = crop_bottom;
    }
    if let Some(crop_left) = patch.crop_left {
        layer.crop_left = crop_left;
    }
    if let Some(visible) = patch.visible {
        layer.visible = visible;
    }
    if let Some(locked) = patch.locked {
        layer.locked = locked;
    }
}

fn snap_to_grid(value: i32) -> i32 {
    (value + 5).div_euclid(10) * 10
}

fn next_unique_id(layers: &[SceneLayer], prefix: &str) -> String {
    let mut index = layers.len() + 1;
    loop {
        let candidate = format!("{prefix}-{index}");
        if !layers.iter().any(|layer| layer.id == candidate) {
            return candidate;
        }
        index += 1;
    }
}

// ---- Starter preview data -------------------------------------------------

fn starter_presentations() -> Vec<StudioPresentation> {
    vec![
        StudioPresentation {
            id: "pres-sunday".to_owned(),
            title: "Sunday Morning Gathering".to_owned(),
            subtitle: "Starter presentation · 4 slides".to_owned(),
            updated_label: "Edited today".to_owned(),
            slides: vec![
                StudioSlide {
                    id: "slide-welcome".to_owned(),
                    title: "Welcome".to_owned(),
                    body: "Good morning, and welcome to worship.\nWe are glad you are here.".to_owned(),
                    background: SlideBackground::Midnight,
                    font_size: 120,
                    bold: true,
                    italic: false,
                    align: SlideTextAlign::Center,
                },
                StudioSlide {
                    id: "slide-worship".to_owned(),
                    title: "Worship in Song".to_owned(),
                    body: "Come, let us sing for joy to the Lord.\nPsalm 95:1".to_owned(),
                    background: SlideBackground::Slate,
                    font_size: 110,
                    bold: false,
                    italic: false,
                    align: SlideTextAlign::Center,
                },
                StudioSlide {
                    id: "slide-scripture".to_owned(),
                    title: "Scripture Reading".to_owned(),
                    body: "John 3:16\nFor God so loved the world, that he gave his only begotten Son."
                        .to_owned(),
                    background: SlideBackground::Paper,
                    font_size: 96,
                    bold: false,
                    italic: true,
                    align: SlideTextAlign::Left,
                },
                StudioSlide {
                    id: "slide-benediction".to_owned(),
                    title: "Benediction".to_owned(),
                    body: "Go in peace. Serve the Lord.\nThanks be to God.".to_owned(),
                    background: SlideBackground::Forest,
                    font_size: 110,
                    bold: true,
                    italic: false,
                    align: SlideTextAlign::Center,
                },
            ],
        },
        StudioPresentation {
            id: "pres-youth".to_owned(),
            title: "Youth Night — Living Hope".to_owned(),
            subtitle: "Starter presentation · 3 slides".to_owned(),
            updated_label: "Edited yesterday".to_owned(),
            slides: vec![
                StudioSlide {
                    id: "slide-youth-title".to_owned(),
                    title: "Living Hope".to_owned(),
                    body: "Youth Night\nFriday · 18:30".to_owned(),
                    background: SlideBackground::Slate,
                    font_size: 136,
                    bold: true,
                    italic: false,
                    align: SlideTextAlign::Center,
                },
                StudioSlide {
                    id: "slide-youth-hope".to_owned(),
                    title: "A Living Hope".to_owned(),
                    body: "Praise be to the God and Father of our Lord Jesus Christ!\n1 Peter 1:3"
                        .to_owned(),
                    background: SlideBackground::Midnight,
                    font_size: 108,
                    bold: false,
                    italic: false,
                    align: SlideTextAlign::Center,
                },
                StudioSlide {
                    id: "slide-youth-close".to_owned(),
                    title: "See You Next Week".to_owned(),
                    body: "Bring a friend.\nDoors open at 18:00.".to_owned(),
                    background: SlideBackground::Forest,
                    font_size: 112,
                    bold: true,
                    italic: false,
                    align: SlideTextAlign::Center,
                },
            ],
        },
        StudioPresentation {
            id: "pres-welcome".to_owned(),
            title: "Welcome & Announcements".to_owned(),
            subtitle: "Starter presentation · 3 slides".to_owned(),
            updated_label: "Edited 2 days ago".to_owned(),
            slides: vec![
                StudioSlide {
                    id: "slide-ann-title".to_owned(),
                    title: "This Week at Church".to_owned(),
                    body: "Announcements\nWeek of 14 December".to_owned(),
                    background: SlideBackground::Forest,
                    font_size: 120,
                    bold: true,
                    italic: false,
                    align: SlideTextAlign::Left,
                },
                StudioSlide {
                    id: "slide-ann-events".to_owned(),
                    title: "Upcoming".to_owned(),
                    body: "Wednesday · Prayer & Bible Study\nFriday · Youth Night\nSunday · Worship Gathering"
                        .to_owned(),
                    background: SlideBackground::Paper,
                    font_size: 96,
                    bold: false,
                    italic: false,
                    align: SlideTextAlign::Left,
                },
                StudioSlide {
                    id: "slide-ann-close".to_owned(),
                    title: "Thank You".to_owned(),
                    body: "Join us for tea and conversation after the service.".to_owned(),
                    background: SlideBackground::Slate,
                    font_size: 104,
                    bold: false,
                    italic: false,
                    align: SlideTextAlign::Center,
                },
            ],
        },
    ]
}

fn starter_scenes() -> Vec<Scene> {
    vec![
        Scene {
            id: "scene-main".to_owned(),
            name: "Main Camera".to_owned(),
            subtitle: "Camera · Lower third · 3 layers".to_owned(),
            background: "#16191e".to_owned(),
            layers: vec![
                SceneLayer {
                    id: "scene-main-camera".to_owned(),
                    name: "Camera 1".to_owned(),
                    kind: SceneLayerKind::Camera,
                    x: 0,
                    y: 0,
                    width: 1920,
                    height: 1080,
                    rotation_deg: 0,
                    opacity: 100,
                    crop_top: 0,
                    crop_right: 0,
                    crop_bottom: 0,
                    crop_left: 0,
                    visible: true,
                    locked: false,
                    fill: "#2b3a49".to_owned(),
                    text: String::new(),
                    text_size: 0,
                },
                SceneLayer {
                    id: "scene-main-bar".to_owned(),
                    name: "Lower third bar".to_owned(),
                    kind: SceneLayerKind::Shape,
                    x: 108,
                    y: 812,
                    width: 980,
                    height: 140,
                    rotation_deg: 0,
                    opacity: 92,
                    crop_top: 0,
                    crop_right: 0,
                    crop_bottom: 0,
                    crop_left: 0,
                    visible: true,
                    locked: false,
                    fill: "#101318".to_owned(),
                    text: String::new(),
                    text_size: 0,
                },
                SceneLayer {
                    id: "scene-main-text".to_owned(),
                    name: "Today's Message".to_owned(),
                    kind: SceneLayerKind::Text,
                    x: 148,
                    y: 842,
                    width: 860,
                    height: 80,
                    rotation_deg: 0,
                    opacity: 100,
                    crop_top: 0,
                    crop_right: 0,
                    crop_bottom: 0,
                    crop_left: 0,
                    visible: true,
                    locked: false,
                    fill: "#f2f3f4".to_owned(),
                    text: "Today's Message".to_owned(),
                    text_size: 48,
                },
            ],
        },
        Scene {
            id: "scene-lyrics".to_owned(),
            name: "Worship Lyrics".to_owned(),
            subtitle: "Background · Lyric text · Logo".to_owned(),
            background: "#11151b".to_owned(),
            layers: vec![
                SceneLayer {
                    id: "scene-lyrics-bg".to_owned(),
                    name: "Background".to_owned(),
                    kind: SceneLayerKind::Image,
                    x: 0,
                    y: 0,
                    width: 1920,
                    height: 1080,
                    rotation_deg: 0,
                    opacity: 100,
                    crop_top: 0,
                    crop_right: 0,
                    crop_bottom: 0,
                    crop_left: 0,
                    visible: true,
                    locked: true,
                    fill: "#22313d".to_owned(),
                    text: String::new(),
                    text_size: 0,
                },
                SceneLayer {
                    id: "scene-lyrics-lyric".to_owned(),
                    name: "Lyric text".to_owned(),
                    kind: SceneLayerKind::Text,
                    x: 150,
                    y: 340,
                    width: 1620,
                    height: 400,
                    rotation_deg: 0,
                    opacity: 100,
                    crop_top: 0,
                    crop_right: 0,
                    crop_bottom: 0,
                    crop_left: 0,
                    visible: true,
                    locked: false,
                    fill: "#ffffff".to_owned(),
                    text: "Come, let us sing for joy".to_owned(),
                    text_size: 108,
                },
                SceneLayer {
                    id: "scene-lyrics-logo".to_owned(),
                    name: "Church logo".to_owned(),
                    kind: SceneLayerKind::Logo,
                    x: 1720,
                    y: 72,
                    width: 110,
                    height: 110,
                    rotation_deg: 0,
                    opacity: 100,
                    crop_top: 0,
                    crop_right: 0,
                    crop_bottom: 0,
                    crop_left: 0,
                    visible: true,
                    locked: false,
                    fill: "#cbb37a".to_owned(),
                    text: String::new(),
                    text_size: 0,
                },
            ],
        },
        Scene {
            id: "scene-welcome".to_owned(),
            name: "Welcome Loop".to_owned(),
            subtitle: "Background · Title · Accent shape".to_owned(),
            background: "#12161c".to_owned(),
            layers: vec![
                SceneLayer {
                    id: "scene-welcome-bg".to_owned(),
                    name: "Backdrop".to_owned(),
                    kind: SceneLayerKind::Image,
                    x: 0,
                    y: 0,
                    width: 1920,
                    height: 1080,
                    rotation_deg: 0,
                    opacity: 100,
                    crop_top: 0,
                    crop_right: 0,
                    crop_bottom: 0,
                    crop_left: 0,
                    visible: true,
                    locked: true,
                    fill: "#24323b".to_owned(),
                    text: String::new(),
                    text_size: 0,
                },
                SceneLayer {
                    id: "scene-welcome-accent".to_owned(),
                    name: "Accent band".to_owned(),
                    kind: SceneLayerKind::Shape,
                    x: 0,
                    y: 812,
                    width: 1920,
                    height: 268,
                    rotation_deg: 0,
                    opacity: 100,
                    crop_top: 0,
                    crop_right: 0,
                    crop_bottom: 0,
                    crop_left: 0,
                    visible: true,
                    locked: false,
                    fill: "#1f4d46".to_owned(),
                    text: String::new(),
                    text_size: 0,
                },
                SceneLayer {
                    id: "scene-welcome-text".to_owned(),
                    name: "Welcome text".to_owned(),
                    kind: SceneLayerKind::Text,
                    x: 200,
                    y: 280,
                    width: 1520,
                    height: 280,
                    rotation_deg: 0,
                    opacity: 100,
                    crop_top: 0,
                    crop_right: 0,
                    crop_bottom: 0,
                    crop_left: 0,
                    visible: true,
                    locked: false,
                    fill: "#f2f3f4".to_owned(),
                    text: "Welcome".to_owned(),
                    text_size: 148,
                },
            ],
        },
        Scene {
            id: "scene-sermon".to_owned(),
            name: "Sermon Lower Third".to_owned(),
            subtitle: "Camera · Shape · Text · 4 layers".to_owned(),
            background: "#101318".to_owned(),
            layers: vec![
                SceneLayer {
                    id: "scene-sermon-camera".to_owned(),
                    name: "Camera 1".to_owned(),
                    kind: SceneLayerKind::Camera,
                    x: 0,
                    y: 0,
                    width: 1920,
                    height: 1080,
                    rotation_deg: 0,
                    opacity: 100,
                    crop_top: 0,
                    crop_right: 0,
                    crop_bottom: 0,
                    crop_left: 0,
                    visible: true,
                    locked: false,
                    fill: "#2a313a".to_owned(),
                    text: String::new(),
                    text_size: 0,
                },
                SceneLayer {
                    id: "scene-sermon-bar".to_owned(),
                    name: "Name strap".to_owned(),
                    kind: SceneLayerKind::Shape,
                    x: 96,
                    y: 816,
                    width: 1120,
                    height: 168,
                    rotation_deg: 0,
                    opacity: 94,
                    crop_top: 0,
                    crop_right: 0,
                    crop_bottom: 0,
                    crop_left: 0,
                    visible: true,
                    locked: false,
                    fill: "#0f1318".to_owned(),
                    text: String::new(),
                    text_size: 0,
                },
                SceneLayer {
                    id: "scene-sermon-name".to_owned(),
                    name: "Speaker name".to_owned(),
                    kind: SceneLayerKind::Text,
                    x: 140,
                    y: 838,
                    width: 760,
                    height: 64,
                    rotation_deg: 0,
                    opacity: 100,
                    crop_top: 0,
                    crop_right: 0,
                    crop_bottom: 0,
                    crop_left: 0,
                    visible: true,
                    locked: false,
                    fill: "#f2f3f4".to_owned(),
                    text: "Living Hope".to_owned(),
                    text_size: 50,
                },
                SceneLayer {
                    id: "scene-sermon-role".to_owned(),
                    name: "Speaker role".to_owned(),
                    kind: SceneLayerKind::Text,
                    x: 140,
                    y: 910,
                    width: 600,
                    height: 48,
                    rotation_deg: 0,
                    opacity: 100,
                    crop_top: 0,
                    crop_right: 0,
                    crop_bottom: 0,
                    crop_left: 0,
                    visible: true,
                    locked: false,
                    fill: "#a2a8b2".to_owned(),
                    text: "Pastor · Sunday Gathering".to_owned(),
                    text_size: 30,
                },
            ],
        },
    ]
}

fn starter_media() -> Vec<MediaItem> {
    let item = |id: &str,
                name: &str,
                kind: MediaKind,
                folder: MediaFolder,
                size: &str,
                duration: &str,
                detail: &str,
                tags: &[&str],
                added: &str,
                a: &str,
                b: &str| MediaItem {
        id: id.to_owned(),
        name: name.to_owned(),
        kind,
        folder,
        size_label: size.to_owned(),
        duration_label: duration.to_owned(),
        detail: detail.to_owned(),
        tags: tags.iter().map(|tag| (*tag).to_owned()).collect(),
        added_label: added.to_owned(),
        color_a: a.to_owned(),
        color_b: b.to_owned(),
    };
    vec![
        item(
            "media-sunrise",
            "Sunrise Over Hills",
            MediaKind::Image,
            MediaFolder::Backgrounds,
            "2.4 MB",
            "—",
            "3840 × 2160 · JPG",
            &["background", "warm", "nature"],
            "Added today",
            "#9a6b4b",
            "#2e3a46",
        ),
        item(
            "media-worship-loop",
            "Worship Loop 01",
            MediaKind::Video,
            MediaFolder::Backgrounds,
            "18.6 MB",
            "00:45",
            "1920 × 1080 · MP4 · Loop",
            &["background", "motion", "worship"],
            "Added yesterday",
            "#2a4052",
            "#151c23",
        ),
        item(
            "media-quiet-water",
            "Quiet Water",
            MediaKind::Image,
            MediaFolder::Backgrounds,
            "1.8 MB",
            "—",
            "2560 × 1440 · JPG",
            &["background", "calm", "water"],
            "Added 2 days ago",
            "#31515b",
            "#1a2c35",
        ),
        item(
            "media-notes",
            "Sermon Notes Template",
            MediaKind::Pdf,
            MediaFolder::Sermons,
            "420 KB",
            "—",
            "PDF · 2 pages",
            &["sermon", "notes", "outline"],
            "Added 3 days ago",
            "#4d4740",
            "#2d2a26",
        ),
        item(
            "media-sermon-lt",
            "Sermon Lower Third",
            MediaKind::Video,
            MediaFolder::Sermons,
            "8.1 MB",
            "00:20",
            "1920 × 1080 · MP4 · Alpha",
            &["lower third", "sermon", "overlay"],
            "Added 3 days ago",
            "#3d3530",
            "#1a1b1f",
        ),
        item(
            "media-welcome",
            "Welcome Announcement",
            MediaKind::Image,
            MediaFolder::Announcements,
            "960 KB",
            "—",
            "1920 × 1080 · PNG",
            &["announcement", "welcome", "notice"],
            "Added 4 days ago",
            "#3a4b3d",
            "#1c2620",
        ),
        item(
            "media-reel",
            "Announcement Reel",
            MediaKind::Video,
            MediaFolder::Announcements,
            "24.3 MB",
            "01:10",
            "1920 × 1080 · MP4",
            &["announcement", "reel", "events"],
            "Added last week",
            "#4a4137",
            "#211f1d",
        ),
        item(
            "media-pad",
            "Instrumental Pad",
            MediaKind::Audio,
            MediaFolder::Audio,
            "32.0 MB",
            "02:30",
            "WAV · 48 kHz stereo",
            &["music", "pad", "worship"],
            "Added last week",
            "#2f3d56",
            "#181d2a",
        ),
        item(
            "media-choir",
            "Choir Rehearsal",
            MediaKind::Audio,
            MediaFolder::Audio,
            "14.2 MB",
            "01:08",
            "MP3 · 44.1 kHz stereo",
            &["music", "choir", "rehearsal"],
            "Added last week",
            "#473b5a",
            "#211d2b",
        ),
        item(
            "media-youth-poster",
            "Youth Night Poster",
            MediaKind::Image,
            MediaFolder::Images,
            "1.1 MB",
            "—",
            "1080 × 1350 · PNG",
            &["youth", "poster", "event"],
            "Added last week",
            "#4d3a55",
            "#221b28",
        ),
        item(
            "media-logo",
            "Church Logo",
            MediaKind::Logo,
            MediaFolder::Logos,
            "64 KB",
            "—",
            "1024 × 1024 · PNG · Transparent",
            &["logo", "brand", "mark"],
            "Added 2 weeks ago",
            "#8d7b4f",
            "#3b3322",
        ),
        item(
            "media-countdown",
            "Service Countdown",
            MediaKind::Video,
            MediaFolder::Video,
            "12.7 MB",
            "00:30",
            "1920 × 1080 · MP4",
            &["countdown", "service", "timer"],
            "Added 2 weeks ago",
            "#3d3230",
            "#1c1717",
        ),
    ]
}

fn starter_songs() -> Vec<SongItem> {
    vec![
        SongItem {
            id: "song-amazing-grace".to_owned(),
            title: "Amazing Grace".to_owned(),
            author: "John Newton · Public domain".to_owned(),
            key: "G".to_owned(),
            tempo: "72 BPM".to_owned(),
            tags: vec!["grace".to_owned(), "hymn".to_owned(), "worship".to_owned()],
            sections: vec![
                SongSection {
                    label: "Verse 1".to_owned(),
                    lyrics: "Amazing grace! how sweet the sound\nThat saved a wretch like me!\nI once was lost, but now am found,\nWas blind, but now I see.".to_owned(),
                },
                SongSection {
                    label: "Verse 2".to_owned(),
                    lyrics: "'Twas grace that taught my heart to fear,\nAnd grace my fears relieved;\nHow precious did that grace appear\nThe hour I first believed!".to_owned(),
                },
            ],
        },
        SongItem {
            id: "song-holy-holy-holy".to_owned(),
            title: "Holy, Holy, Holy".to_owned(),
            author: "Reginald Heber · Public domain".to_owned(),
            key: "D".to_owned(),
            tempo: "80 BPM".to_owned(),
            tags: vec!["hymn".to_owned(), "adoration".to_owned(), "trinity".to_owned()],
            sections: vec![
                SongSection {
                    label: "Verse 1".to_owned(),
                    lyrics: "Holy, holy, holy! Lord God Almighty!\nEarly in the morning our song shall rise to Thee;\nHoly, holy, holy! merciful and mighty!\nGod in three Persons, blessed Trinity!".to_owned(),
                },
                SongSection {
                    label: "Verse 2".to_owned(),
                    lyrics: "Holy, holy, holy! all the saints adore Thee,\nCasting down their golden crowns around the glassy sea;\nCherubim and seraphim falling down before Thee,\nWhich wert, and art, and evermore shalt be.".to_owned(),
                },
            ],
        },
        SongItem {
            id: "song-doxology".to_owned(),
            title: "The Doxology".to_owned(),
            author: "Thomas Ken · Public domain".to_owned(),
            key: "C".to_owned(),
            tempo: "76 BPM".to_owned(),
            tags: vec!["benediction".to_owned(), "praise".to_owned(), "hymn".to_owned()],
            sections: vec![SongSection {
                label: "Verse".to_owned(),
                lyrics: "Praise God, from whom all blessings flow;\nPraise Him, all creatures here below;\nPraise Him above, ye heav'nly host;\nPraise Father, Son, and Holy Ghost.".to_owned(),
            }],
        },
        SongItem {
            id: "song-psalm-23".to_owned(),
            title: "The Lord's My Shepherd".to_owned(),
            author: "Scottish Psalter · Public domain".to_owned(),
            key: "F".to_owned(),
            tempo: "68 BPM".to_owned(),
            tags: vec!["psalm".to_owned(), "comfort".to_owned(), "hymn".to_owned()],
            sections: vec![
                SongSection {
                    label: "Verse 1".to_owned(),
                    lyrics: "The Lord's my Shepherd, I'll not want;\nHe makes me down to lie\nIn pastures green; He leadeth me\nThe quiet waters by.".to_owned(),
                },
                SongSection {
                    label: "Verse 2".to_owned(),
                    lyrics: "My soul He doth restore again;\nAnd me to walk doth make\nWithin the paths of righteousness,\nE'en for His own name's sake.".to_owned(),
                },
            ],
        },
    ]
}

fn starter_bible() -> BibleState {
    let kjv = BibleTranslation {
        id: "bible-eng-kjv".to_owned(),
        abbreviation: "KJV".to_owned(),
        name: "King James Version".to_owned(),
        language: "English".to_owned(),
        preview_available: true,
        books: vec![
            BibleBook {
                name: "John".to_owned(),
                chapters: vec![BibleChapter {
                    number: 3,
                    verses: vec![
                        BibleVerse {
                            number: 16,
                            text: "For God so loved the world, that he gave his only begotten Son, that whosoever believeth in him should not perish, but have everlasting life.".to_owned(),
                        },
                        BibleVerse {
                            number: 17,
                            text: "For God sent not his Son into the world to condemn the world; but that the world through him might be saved.".to_owned(),
                        },
                        BibleVerse {
                            number: 18,
                            text: "He that believeth on him is not condemned: but he that believeth not is condemned already, because he hath not believed in the name of the only begotten Son of God.".to_owned(),
                        },
                    ],
                }],
            },
            BibleBook {
                name: "Psalms".to_owned(),
                chapters: vec![BibleChapter {
                    number: 23,
                    verses: vec![
                        BibleVerse {
                            number: 1,
                            text: "The LORD is my shepherd; I shall not want.".to_owned(),
                        },
                        BibleVerse {
                            number: 2,
                            text: "He maketh me to lie down in green pastures: he leadeth me beside the still waters.".to_owned(),
                        },
                        BibleVerse {
                            number: 3,
                            text: "He restoreth my soul: he leadeth me in the paths of righteousness for his name's sake.".to_owned(),
                        },
                    ],
                }],
            },
        ],
    };
    let asv = BibleTranslation {
        id: "bible-eng-asv".to_owned(),
        abbreviation: "ASV".to_owned(),
        name: "American Standard Version".to_owned(),
        language: "English".to_owned(),
        preview_available: true,
        books: vec![
            BibleBook {
                name: "John".to_owned(),
                chapters: vec![BibleChapter {
                    number: 3,
                    verses: vec![
                        BibleVerse {
                            number: 16,
                            text: "For God so loved the world, that he gave his only begotten Son, that whosoever believeth on him should not perish, but have eternal life.".to_owned(),
                        },
                        BibleVerse {
                            number: 17,
                            text: "For God sent not the Son into the world to judge the world; but that the world should be saved through him.".to_owned(),
                        },
                        BibleVerse {
                            number: 18,
                            text: "He that believeth on him is not judged: he that believeth not hath been judged already, because he hath not believed on the name of the only begotten Son of God.".to_owned(),
                        },
                    ],
                }],
            },
            BibleBook {
                name: "Psalms".to_owned(),
                chapters: vec![BibleChapter {
                    number: 23,
                    verses: vec![
                        BibleVerse {
                            number: 1,
                            text: "Jehovah is my shepherd; I shall not want.".to_owned(),
                        },
                        BibleVerse {
                            number: 2,
                            text: "He maketh me to lie down in green pastures; He leadeth me beside still waters.".to_owned(),
                        },
                        BibleVerse {
                            number: 3,
                            text: "He restoreth my soul: He guideth me in the paths of righteousness for his names sake.".to_owned(),
                        },
                    ],
                }],
            },
        ],
    };
    let bsb = BibleTranslation {
        id: "bible-eng-bsb".to_owned(),
        abbreviation: "BSB".to_owned(),
        name: "Berean Standard Bible".to_owned(),
        language: "English".to_owned(),
        preview_available: true,
        books: vec![
            BibleBook {
                name: "John".to_owned(),
                chapters: vec![BibleChapter {
                    number: 3,
                    verses: vec![
                        BibleVerse {
                            number: 16,
                            text: "For God so loved the world that He gave His one and only Son, that everyone who believes in Him shall not perish but have eternal life.".to_owned(),
                        },
                        BibleVerse {
                            number: 17,
                            text: "For God did not send His Son into the world to condemn the world, but to save the world through Him.".to_owned(),
                        },
                        BibleVerse {
                            number: 18,
                            text: "Whoever believes in Him is not condemned, but whoever does not believe has already been condemned, because he has not believed in the name of God’s one and only Son.".to_owned(),
                        },
                    ],
                }],
            },
            BibleBook {
                name: "Psalms".to_owned(),
                chapters: vec![BibleChapter {
                    number: 23,
                    verses: vec![
                        BibleVerse {
                            number: 1,
                            text: "The Lord is my shepherd; I shall not want.".to_owned(),
                        },
                        BibleVerse {
                            number: 2,
                            text: "He makes me lie down in green pastures; He leads me beside quiet waters.".to_owned(),
                        },
                        BibleVerse {
                            number: 3,
                            text: "He restores my soul; He guides me in the paths of righteousness for the sake of His name.".to_owned(),
                        },
                    ],
                }],
            },
        ],
    };
    let catalogue: &[(&str, &str, &str, &str)] = &[
        (
            "bible-swahili-suv",
            "SUV",
            "Biblia Takatifu (SUV - Swahili Union Version)",
            "Swahili",
        ),
        (
            "bible-swahili-rsuv",
            "RSUV",
            "Biblia Habari Njema (RSUV - Swahili)",
            "Swahili",
        ),
        ("bible-eng-amp", "AMP", "Amplified Bible", "English"),
        (
            "bible-eng-ampc",
            "AMPC",
            "Amplified Classic Bible",
            "English",
        ),
        (
            "bible-eng-niv",
            "NIV",
            "New International Version",
            "English",
        ),
        (
            "bible-eng-nkjv",
            "NKJV",
            "New King James Version",
            "English",
        ),
        (
            "bible-eng-esv",
            "ESV",
            "English Standard Version",
            "English",
        ),
        ("bible-eng-nlt", "NLT", "New Living Translation", "English"),
        ("bible-eng-kjv", "KJV", "King James Version", "English"),
        (
            "bible-eng-nasb",
            "NASB",
            "New American Standard Bible",
            "English",
        ),
        ("bible-eng-bsb", "BSB", "Berean Standard Bible", "English"),
        (
            "bible-eng-csb",
            "CSB",
            "Christian Standard Bible",
            "English",
        ),
        ("bible-eng-tpt", "TPT", "The Passion Translation", "English"),
        ("bible-eng-gnt", "GNT", "Good News Translation", "English"),
        (
            "bible-eng-hcsb",
            "HCSB",
            "Holman Christian Standard Bible",
            "English",
        ),
        ("bible-eng-net", "NET", "New English Translation", "English"),
        (
            "bible-eng-nirv",
            "NIrV",
            "New International Reader's Version",
            "English",
        ),
        (
            "bible-eng-nrsv",
            "NRSV",
            "New Revised Standard Version",
            "English",
        ),
        (
            "bible-eng-asv",
            "ASV",
            "American Standard Version",
            "English",
        ),
        ("bible-eng-darby", "DARBY", "Darby Translation", "English"),
        ("bible-eng-easy", "EASY", "Easy-to-Read Version", "English"),
        (
            "bible-eng-erv",
            "ERV",
            "Easy-to-Read Version (ERV)",
            "English",
        ),
        ("bible-eng-gw", "GW", "GOD'S WORD Translation", "English"),
        ("bible-eng-lsb", "LSB", "Legacy Standard Bible", "English"),
        ("bible-eng-mev", "MEV", "Modern English Version", "English"),
        ("bible-eng-nasu", "NASU", "NASB Update", "English"),
        (
            "bible-eng-rsv",
            "RSV",
            "Revised Standard Version",
            "English",
        ),
        ("bible-eng-tlb", "TLB", "The Living Bible", "English"),
        ("bible-eng-tyn", "TYN", "Tyndale 1537 Bible", "English"),
        (
            "bible-eng-ylt",
            "YLT",
            "Young's Literal Translation",
            "English",
        ),
    ];
    let mut translations: Vec<BibleTranslation> = catalogue
        .iter()
        .map(|(id, abbreviation, name, language)| {
            if *id == kjv.id {
                kjv.clone()
            } else if *id == asv.id {
                asv.clone()
            } else if *id == bsb.id {
                bsb.clone()
            } else {
                BibleTranslation {
                    id: (*id).to_owned(),
                    abbreviation: (*abbreviation).to_owned(),
                    name: (*name).to_owned(),
                    language: (*language).to_owned(),
                    preview_available: false,
                    books: Vec::new(),
                }
            }
        })
        .collect();
    if let Some(kjv_entry) = translations.iter_mut().find(|entry| entry.id == kjv.id) {
        kjv_entry.books.clone_from(&kjv.books);
    }
    BibleState {
        translations,
        selected_translation_id: kjv.id,
        selected_book: Some("John".to_owned()),
        selected_chapter: Some(3),
        selected_verse: Some(16),
    }
}

fn starter_service_plan() -> Vec<ServiceItem> {
    let item =
        |id: &str, kind: ServiceItemKind, title: &str, detail: &str, duration: &str, cue: &str| {
            ServiceItem {
                id: id.to_owned(),
                kind,
                title: title.to_owned(),
                detail: detail.to_owned(),
                duration_label: duration.to_owned(),
                cue_label: cue.to_owned(),
            }
        };
    vec![
        item(
            "service-countdown",
            ServiceItemKind::Countdown,
            "Pre-service countdown",
            "Welcome loop · 5 minute countdown",
            "05:00",
            "Screens",
        ),
        item(
            "service-welcome",
            ServiceItemKind::Announcement,
            "Welcome & notices",
            "Welcome & Announcements · 3 slides",
            "02:00",
            "Host",
        ),
        item(
            "service-worship",
            ServiceItemKind::Song,
            "Worship set",
            "Amazing Grace · Holy, Holy, Holy · The Doxology",
            "18:00",
            "Worship team",
        ),
        item(
            "service-header-word",
            ServiceItemKind::Header,
            "Word & Teaching",
            "Section heading",
            "—",
            "—",
        ),
        item(
            "service-scripture",
            ServiceItemKind::Scripture,
            "Scripture reading",
            "John 3:16–18 · KJV",
            "05:00",
            "Reader",
        ),
        item(
            "service-sermon",
            ServiceItemKind::Sermon,
            "Living Hope",
            "Sermon outline · 4 points",
            "30:00",
            "Pastor",
        ),
        item(
            "service-prayer",
            ServiceItemKind::Prayer,
            "Response & prayer",
            "Ministry team available at the front",
            "08:00",
            "Prayer team",
        ),
        item(
            "service-benediction",
            ServiceItemKind::Benediction,
            "Benediction",
            "Go in peace. Serve the Lord.",
            "01:00",
            "Pastor",
        ),
    ]
}

fn starter_projects() -> Vec<ProjectPreview> {
    vec![
        ProjectPreview {
            id: "project-easter".to_owned(),
            name: "Easter 2027 · Stage & Media".to_owned(),
            kind_label: "Service series".to_owned(),
            updated_label: "Updated 2 hours ago".to_owned(),
            progress: 65,
        },
        ProjectPreview {
            id: "project-youth".to_owned(),
            name: "Youth Night Series".to_owned(),
            kind_label: "StudioPresentation project".to_owned(),
            updated_label: "Updated yesterday".to_owned(),
            progress: 40,
        },
        ProjectPreview {
            id: "project-christmas".to_owned(),
            name: "Christmas Eve Service".to_owned(),
            kind_label: "Service plan".to_owned(),
            updated_label: "Updated 4 days ago".to_owned(),
            progress: 15,
        },
    ]
}

// ---------------------------------------------------------------------------
// Phase 3 projection
// ---------------------------------------------------------------------------

impl WorkspaceState {
    /// Project the durable Phase 3 content workspace into the legacy studio
    /// view consumed by the restored Slint shell. Scenes, media and dashboard
    /// projects remain local preview data; presentations, songs, Bible, service
    /// planning and selection are replaced with real content-derived values.
    pub fn apply_content_projection(&mut self, content: &content::ContentWorkspace) {
        let themes = content.themes();
        self.presentations = content
            .presentations()
            .iter()
            .map(|presentation| project_presentation(presentation, themes))
            .collect();
        self.songs = content.songs().iter().map(project_song).collect();
        self.bible = project_bible(content.bible());
        self.song_query = content.song_query().to_owned();
        self.selected_song_id = content.selected_song_id().map(str::to_owned);
        let service = content.selected_service();
        self.selected_service_item_id = content.selected_service_item_id().map(str::to_owned);
        self.service_plan = service
            .map(|service| service.items.iter().map(project_service_item).collect())
            .unwrap_or_default();
        let preview = content.runtime().preview_state();
        self.selected_presentation_id = preview.presentation_id.clone();
        self.selected_slide_id = preview.slide_id.clone();
        let program = content.runtime().program_state();
        self.program_presentation_id = program.presentation_id.clone();
        self.program_slide_id = program.slide_id.clone();
    }
}

fn project_presentation(
    presentation: &content::Presentation,
    themes: &[content::Theme],
) -> StudioPresentation {
    let theme = themes
        .iter()
        .find(|theme| theme.id == presentation.theme_id)
        .or_else(|| themes.first());
    let subtitle = if !presentation.metadata.subtitle.trim().is_empty() {
        presentation.metadata.subtitle.clone()
    } else if !presentation.metadata.author.trim().is_empty() {
        presentation.metadata.author.clone()
    } else {
        format!("{} slides", presentation.slides.len())
    };
    let slides = presentation
        .slides
        .iter()
        .map(|slide| project_slide(slide, presentation, theme))
        .collect();
    StudioPresentation {
        id: presentation.id.clone(),
        title: presentation.metadata.title.clone(),
        subtitle,
        updated_label: content::presentation::updated_label(&presentation.updated_at),
        slides,
    }
}

fn project_slide(
    slide: &content::PresentationSlide,
    presentation: &content::Presentation,
    theme: Option<&content::Theme>,
) -> StudioSlide {
    // The legacy studio monitor draws one text block for a slide. Designed
    // slides keep the original first-text projection. Generated song/Bible
    // slides place a top band first, so select the main band instead of the
    // title/footer band. Full multi-element rendering is performed by the
    // native renderer for real outputs.
    let first_text_element = slide
        .elements
        .iter()
        .find_map(|element| match &element.kind {
            content::ElementKind::Text(text) => Some((element, text)),
            _ => None,
        });
    let first_is_band = first_text_element.is_some_and(|(element, _)| {
        matches!(
            element.name.as_str(),
            "Song title" | "Song footer" | "Scripture reference" | "Translation"
        )
    });
    let main_text = if first_is_band {
        slide
            .elements
            .iter()
            .filter_map(|element| match &element.kind {
                content::ElementKind::Text(text)
                    if !matches!(
                        element.name.as_str(),
                        "Song title" | "Song footer" | "Scripture reference" | "Translation"
                    ) =>
                {
                    Some((element.bounds.width * element.bounds.height, text))
                }
                _ => None,
            })
            .max_by(|(left, _), (right, _)| left.total_cmp(right))
            .map(|(_, text)| text)
            .or(first_text_element.map(|(_, text)| text))
    } else {
        first_text_element.map(|(_, text)| text)
    };
    let body = main_text
        .map(|text| text.content.clone())
        .unwrap_or_default();
    let style = main_text.map(|text| &text.style);
    let fallback_size = theme.map(|theme| theme.body_size).unwrap_or(64.0);
    let font_size = style
        .map(|style| style.font_size)
        .unwrap_or(fallback_size)
        .round()
        .clamp(16.0, 140.0) as u16;
    let bold = style.is_some_and(|style| style.bold);
    let italic = style.is_some_and(|style| style.italic);
    let align = match style.map(|style| style.align) {
        Some(content::HorizontalAlign::Left | content::HorizontalAlign::Justify) => {
            SlideTextAlign::Left
        }
        Some(content::HorizontalAlign::Right) => SlideTextAlign::Right,
        _ => SlideTextAlign::Center,
    };
    let background = project_background(slide, presentation, theme);
    StudioSlide {
        id: slide.id.clone(),
        title: if slide.name.trim().is_empty() {
            "Slide".to_owned()
        } else {
            slide.name.clone()
        },
        body,
        background,
        font_size,
        bold,
        italic,
        align,
    }
}

fn project_background(
    slide: &content::PresentationSlide,
    presentation: &content::Presentation,
    theme: Option<&content::Theme>,
) -> SlideBackground {
    match &slide.background {
        content::Background::Theme => {
            let theme_id = theme
                .map(|theme| theme.id.as_str())
                .unwrap_or(&presentation.theme_id);
            match theme_id {
                "theme-slate" => SlideBackground::Slate,
                "theme-paper" => SlideBackground::Paper,
                "theme-forest" => SlideBackground::Forest,
                _ => SlideBackground::Midnight,
            }
        }
        content::Background::Solid { color } => {
            let (r, g, b) = (u16::from(color.r), u16::from(color.g), u16::from(color.b));
            if r > 200 && g > 195 && b > 180 {
                SlideBackground::Paper
            } else if g > r && g > b {
                SlideBackground::Forest
            } else if b > r + 12 {
                SlideBackground::Slate
            } else {
                SlideBackground::Midnight
            }
        }
        content::Background::Gradient { .. } => SlideBackground::Slate,
        content::Background::Image { .. } => SlideBackground::Slate,
    }
}

fn project_song(song: &content::Song) -> SongItem {
    let sections = song
        .ordered_sections()
        .into_iter()
        .map(|section| SongSection {
            label: section.label.clone(),
            lyrics: section.lyrics.clone(),
        })
        .collect();
    SongItem {
        id: song.id.clone(),
        title: song.title.clone(),
        author: if song.authors.is_empty() {
            "Unknown".to_owned()
        } else {
            song.authors.join(", ")
        },
        key: if song.key.trim().is_empty() {
            "—".to_owned()
        } else {
            song.key.clone()
        },
        tempo: song
            .tempo_bpm
            .map_or_else(|| "—".to_owned(), |tempo| format!("{tempo} bpm")),
        tags: song
            .categories
            .iter()
            .chain(song.tags.iter())
            .cloned()
            .collect(),
        sections,
    }
}

fn project_bible(bible: &content::BibleLibrary) -> BibleState {
    let translations = bible
        .translations
        .iter()
        .map(|translation| {
            let active = bible.active_translation_id.as_deref() == Some(translation.id.as_str());
            let books = if active {
                translation
                    .books
                    .iter()
                    .map(|book| {
                        let is_selected =
                            bible.selected_book.as_deref() == Some(book.name.as_str());
                        let chapters = if is_selected {
                            book.chapters
                                .iter()
                                .map(|chapter| BibleChapter {
                                    number: chapter.number,
                                    verses: chapter
                                        .verses
                                        .iter()
                                        .map(|verse| BibleVerse {
                                            number: verse.number,
                                            text: verse.text.clone(),
                                        })
                                        .collect(),
                                })
                                .collect()
                        } else {
                            Vec::new()
                        };
                        BibleBook {
                            name: book.name.clone(),
                            chapters,
                        }
                    })
                    .collect()
            } else if bible.selected_book.is_none() && translation.books.is_empty() {
                Vec::new()
            } else {
                // Non-active translations keep their book names so the
                // translation switcher remains usable, without shipping their
                // text through every UI event.
                translation
                    .books
                    .iter()
                    .map(|book| BibleBook {
                        name: book.name.clone(),
                        chapters: Vec::new(),
                    })
                    .collect()
            };
            BibleTranslation {
                id: translation.id.clone(),
                abbreviation: translation.abbreviation.clone(),
                name: translation.name.clone(),
                language: translation.language.clone(),
                preview_available: active,
                books,
            }
        })
        .collect();
    BibleState {
        translations,
        selected_translation_id: bible.active_translation_id.clone().unwrap_or_default(),
        selected_book: bible.selected_book.clone(),
        selected_chapter: bible.selected_chapter,
        selected_verse: bible.selected_verse,
    }
}

fn project_service_item(item: &content::ServiceItem) -> ServiceItem {
    let kind = match item.kind {
        content::ServiceItemKind::Song => ServiceItemKind::Song,
        content::ServiceItemKind::BiblePassage => ServiceItemKind::Scripture,
        content::ServiceItemKind::Presentation
        | content::ServiceItemKind::Media
        | content::ServiceItemKind::Announcement => ServiceItemKind::Announcement,
        content::ServiceItemKind::Sermon => ServiceItemKind::Sermon,
        content::ServiceItemKind::Prayer => ServiceItemKind::Prayer,
        content::ServiceItemKind::Countdown => ServiceItemKind::Countdown,
        content::ServiceItemKind::Header => ServiceItemKind::Header,
        content::ServiceItemKind::Benediction => ServiceItemKind::Benediction,
    };
    let detail = if item.detail.trim().is_empty() {
        item.kind.label().to_owned()
    } else {
        item.detail.clone()
    };
    ServiceItem {
        id: item.id.clone(),
        kind,
        title: item.title.clone(),
        detail,
        duration_label: if item.duration_minutes == 0 {
            "—".to_owned()
        } else {
            format!("{} min", item.duration_minutes)
        },
        cue_label: if item.cue.trim().is_empty() {
            "Unassigned".to_owned()
        } else {
            item.cue.clone()
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn starter_workspace_has_valid_defaults() {
        let workspace = WorkspaceState::starter();
        assert_eq!(workspace.presentations.len(), 3);
        assert_eq!(workspace.scenes.len(), 4);
        assert_eq!(workspace.media.len(), 12);
        assert_eq!(workspace.songs.len(), 4);
        assert_eq!(workspace.bible.translations.len(), 30);
        assert_eq!(workspace.service_plan.len(), 8);
        assert_eq!(workspace.projects.len(), 3);
        assert!(workspace.selected_presentation().is_some());
        assert!(workspace.selected_slide().is_some());
        assert!(workspace.selected_scene().is_some());
        assert!(workspace.selected_layer().is_some());
        assert!(workspace.selected_media_id.is_some());
        assert!(workspace.selected_song_id.is_some());
        assert_eq!(workspace.bible.reference_label(), "John 3:16 · KJV");
        assert!(workspace.selected_service_item_id.is_some());
        assert_eq!(workspace.filtered_media().len(), 12);
    }

    #[test]
    fn slide_selection_and_patch_are_validated() {
        let mut workspace = WorkspaceState::starter();
        workspace
            .select_presentation("pres-youth")
            .expect("select presentation");
        assert_eq!(
            workspace
                .selected_slide()
                .map(|(_, slide)| slide.id.as_str()),
            Some("slide-youth-title")
        );
        let change = workspace.step_slide(10).expect("step to last slide");
        assert!(matches!(change, WorkspaceChange::SlideSelected { .. }));
        assert_eq!(
            workspace
                .selected_slide()
                .map(|(_, slide)| slide.id.as_str()),
            Some("slide-youth-close")
        );

        let change = workspace
            .update_slide(
                "pres-youth",
                "slide-youth-close",
                SlidePatch {
                    title: Some("New Title".to_owned()),
                    body: Some("New body".to_owned()),
                    font_size: Some(60),
                    bold: Some(false),
                    italic: Some(true),
                    align: Some(SlideTextAlign::Right),
                    background: Some(SlideBackground::Paper),
                },
            )
            .expect("update slide");
        assert!(matches!(change, WorkspaceChange::SlideUpdated { .. }));
        let slide = workspace.selected_slide().expect("slide").1;
        assert_eq!(slide.title, "New Title");
        assert_eq!(slide.font_size, 60);
        assert_eq!(slide.align, SlideTextAlign::Right);
        assert_eq!(slide.background, SlideBackground::Paper);

        let before = workspace.selected_slide().expect("slide").1.clone();
        assert!(
            workspace
                .update_slide(
                    "pres-youth",
                    "slide-youth-close",
                    SlidePatch {
                        font_size: Some(500),
                        title: Some("Must not apply".to_owned()),
                        ..SlidePatch::default()
                    },
                )
                .is_err()
        );
        assert_eq!(workspace.selected_slide().expect("slide").1, &before);
        assert!(
            workspace
                .select_slide("pres-sunday", "slide-youth-close")
                .is_err()
        );
    }

    #[test]
    fn layer_selection_lock_nudge_alignment_and_snap() {
        let mut workspace = WorkspaceState::starter();
        workspace.select_scene("scene-main").expect("select scene");
        assert!(workspace.selected_layer_ids.is_empty());
        workspace
            .select_layer("scene-main", Some("scene-main-text"), false)
            .expect("select");
        workspace
            .select_layer("scene-main", Some("scene-main-bar"), true)
            .expect("additive select");
        assert_eq!(workspace.selected_layer_ids.len(), 2);
        workspace
            .select_layer("scene-main", Some("scene-main-text"), true)
            .expect("toggle off");
        assert_eq!(workspace.selected_layer_ids, vec!["scene-main-bar"]);

        let original = workspace.selected_layer().expect("selected").clone();
        workspace
            .nudge_layer("scene-main", "scene-main-bar", 14, -7)
            .expect("nudge");
        let moved = workspace
            .selected_scene()
            .expect("scene")
            .layers
            .iter()
            .find(|layer| layer.id == "scene-main-bar")
            .expect("bar");
        assert_eq!(moved.x, 120);
        assert_eq!(moved.y, 810);
        assert_eq!(moved.width, original.width);

        workspace
            .update_layer(
                "scene-main",
                "scene-main-bar",
                LayerPatch {
                    locked: Some(true),
                    ..LayerPatch::default()
                },
            )
            .expect("lock");
        assert!(
            workspace
                .update_layer(
                    "scene-main",
                    "scene-main-bar",
                    LayerPatch {
                        x: Some(200),
                        ..LayerPatch::default()
                    },
                )
                .is_err()
        );
        assert!(
            workspace
                .nudge_layer("scene-main", "scene-main-bar", 10, 0)
                .is_err()
        );
        workspace
            .update_layer(
                "scene-main",
                "scene-main-bar",
                LayerPatch {
                    visible: Some(false),
                    ..LayerPatch::default()
                },
            )
            .expect("visibility allowed while locked");
        assert!(
            !workspace
                .selected_scene()
                .expect("scene")
                .layers
                .iter()
                .find(|layer| layer.id == "scene-main-bar")
                .expect("bar")
                .visible
        );

        workspace
            .update_layer(
                "scene-main",
                "scene-main-bar",
                LayerPatch {
                    locked: Some(false),
                    ..LayerPatch::default()
                },
            )
            .expect("unlock");
        let change = workspace
            .align_selection(AlignMode::Right)
            .expect("align right");
        assert!(matches!(
            change,
            WorkspaceChange::SelectionAligned { moved: 1, .. }
        ));
        let bar = workspace
            .selected_scene()
            .expect("scene")
            .layers
            .iter()
            .find(|layer| layer.id == "scene-main-bar")
            .expect("bar");
        assert_eq!(bar.x + bar.width, SCENE_WIDTH);
    }

    #[test]
    fn adding_media_layers_accepts_visual_assets_and_rejects_audio() {
        let mut workspace = WorkspaceState::starter();
        let scene_id = workspace.selected_scene_id.clone().expect("scene");
        let before = workspace.selected_scene().expect("scene").layers.len();
        let change = workspace
            .add_media_layer(&scene_id, "media-sunrise")
            .expect("add image");
        match change {
            WorkspaceChange::LayerAdded {
                layer_id,
                layer_name,
                ..
            } => {
                assert_eq!(layer_name, "Sunrise Over Hills");
                assert_eq!(workspace.selected_layer_ids, vec![layer_id]);
            }
            other => panic!("unexpected change: {other:?}"),
        }
        assert_eq!(
            workspace.selected_scene().expect("scene").layers.len(),
            before + 1
        );
        assert!(workspace.add_media_layer(&scene_id, "media-pad").is_err());
        assert!(workspace.add_media_layer(&scene_id, "missing").is_err());
    }

    #[test]
    fn media_filter_query_and_selection_stay_consistent() {
        let mut workspace = WorkspaceState::starter();
        workspace
            .set_media_folder(MediaFolder::Audio)
            .expect("audio folder");
        assert_eq!(workspace.filtered_media().len(), 2);
        assert!(workspace.selected_media_id.is_none());

        workspace
            .set_media_query("choir".to_owned())
            .expect("query");
        assert_eq!(workspace.filtered_media().len(), 1);
        workspace
            .select_media(Some("media-choir"))
            .expect("select media");
        assert_eq!(workspace.selected_media_id.as_deref(), Some("media-choir"));

        workspace
            .set_media_query("sunrise".to_owned())
            .expect("query");
        assert!(workspace.filtered_media().is_empty());
        assert!(workspace.selected_media_id.is_none());
        workspace
            .set_media_folder(MediaFolder::All)
            .expect("all folder");
        assert_eq!(workspace.filtered_media().len(), 1);
        assert!(workspace.select_media(Some("missing")).is_err());
        assert!(workspace.set_media_query("x".repeat(81)).is_err());
    }

    #[test]
    fn song_search_is_case_insensitive_and_filters_lyrics() {
        let mut workspace = WorkspaceState::starter();
        assert_eq!(workspace.filtered_songs().len(), 4);
        workspace
            .set_song_query("AMAZING".to_owned())
            .expect("query");
        assert_eq!(
            workspace
                .filtered_songs()
                .first()
                .map(|song| song.id.as_str()),
            Some("song-amazing-grace")
        );
        workspace
            .set_song_query("shepherd".to_owned())
            .expect("lyric search");
        assert_eq!(workspace.filtered_songs().len(), 1);
        assert_eq!(workspace.selected_song_id, None);
        assert!(workspace.select_song("missing").is_err());
    }

    #[test]
    fn bible_selection_validates_translation_book_chapter_and_verse() {
        let mut workspace = WorkspaceState::starter();
        workspace
            .update_bible_selection(Some("bible-eng-asv"), None, None, None)
            .expect("translation");
        assert_eq!(workspace.bible.reference_label(), "John 3:16 · ASV");
        workspace
            .update_bible_selection(None, Some("Psalms"), None, None)
            .expect("book");
        assert_eq!(workspace.bible.reference_label(), "Psalms 23:1 · ASV");
        workspace
            .update_bible_selection(None, None, None, Some(3))
            .expect("verse");
        assert_eq!(workspace.bible.reference_label(), "Psalms 23:3 · ASV");
        assert!(
            workspace
                .update_bible_selection(None, None, Some(99), None)
                .is_err()
        );
        assert!(
            workspace
                .update_bible_selection(None, None, None, Some(99))
                .is_err()
        );

        workspace
            .update_bible_selection(Some("bible-eng-niv"), None, None, None)
            .expect("translation without preview");
        assert_eq!(
            workspace.bible.reference_label(),
            "NIV · preview text not loaded"
        );
        assert!(workspace.bible.chapter().is_none());
        assert!(
            workspace
                .update_bible_selection(None, Some("John"), None, None)
                .is_err()
        );
        workspace
            .update_bible_selection(Some("bible-eng-kjv"), None, None, None)
            .expect("back to preview translation");
        assert_eq!(workspace.bible.reference_label(), "John 3:16 · KJV");
        assert!(
            workspace
                .update_bible_selection(Some("missing"), None, None, None)
                .is_err()
        );
    }

    #[test]
    fn service_selection_and_reset_restore_starter_state() {
        let mut workspace = WorkspaceState::starter();
        workspace
            .select_service_item("service-sermon")
            .expect("select service item");
        assert_eq!(
            workspace.selected_service_item_id.as_deref(),
            Some("service-sermon")
        );
        assert!(workspace.select_service_item("missing").is_err());

        workspace
            .update_slide(
                "pres-sunday",
                "slide-welcome",
                SlidePatch {
                    title: Some("Changed".to_owned()),
                    ..SlidePatch::default()
                },
            )
            .expect("edit");
        let _ = workspace.reset();
        assert_eq!(
            workspace.selected_service_item_id.as_deref(),
            Some("service-welcome")
        );
        assert_eq!(
            workspace
                .selected_slide()
                .map(|(_, slide)| slide.title.as_str()),
            Some("This Week at Church")
        );
    }
}
