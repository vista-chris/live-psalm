//! Complete content workspace: libraries, editing state, Preview/Program,
//! outputs, service planning and portable project import/export.
//!
//! The workspace is the authoritative Phase 3 aggregate. It is pure domain
//! state: persistence adapters serialize it into [`ContentRecord`] values and
//! the application core stores those records. Every mutation is validated
//! before state changes; mutations mark only the records they affect so the
//! storage layer can perform incremental writes.

use std::collections::{BTreeSet, HashSet};

use serde::{Deserialize, Serialize};

use crate::bible::{
    BibleCatalogEntry, BibleFormatOptions, BibleLibrary, BibleSearchHit, BibleSearchScope,
    BibleTranslation, BibleTranslationFile, bible_catalog, bundled_translation_by_id,
    bundled_translations, is_bundled_translation_id, parse_bible_import_content,
};
use crate::editor::PresentationEditor;
use crate::error::{ContentError, invalid, not_found};
use crate::media::{MediaAsset, MediaBackground, slide_is_pure_media};
use crate::presentation::{
    Background, Bounds, Color, Element, ElementKind, ImageFit, Presentation, PresentationSlide,
    Theme, Transition, builtin_themes, new_id, now_utc,
};
use crate::project::{
    ImportPolicy, ImportReport, ProjectFile, build_project_file, project_from_json,
    project_to_json, read_project_file, validate_project, write_project_file,
};
use crate::runtime::{
    AspectRatio, Display, OutputEvent, OutputManager, OutputPlan, OutputResolution, OutputRole,
    PreviewProgram,
};
use crate::service::{
    Service, ServiceItem, ServiceItemKind, ServiceItemSource, ServiceLibrary, ServiceTemplate,
    builtin_service_templates,
};
use crate::slide_settings::{
    SlideSettings, SlideSettingsScope, SlideStyle, SlideStyleOverrides, SlideStyleSet,
    apply_override_to_theme,
};
use crate::song::{
    SectionKind, Song, SongArrangement, SongFilter, SongUsageAction, export_song_collection,
    import_song_collection, search_songs,
};

/// Schema version written with each content record.
pub const CONTENT_SCHEMA_VERSION: u32 = 1;

/// Record kind for a presentation document.
pub const RECORD_PRESENTATION: &str = "presentation";
/// Record kind for a song.
pub const RECORD_SONG: &str = "song";
/// Record kind for a service plan.
pub const RECORD_SERVICE: &str = "service";
/// Record kind for a theme.
pub const RECORD_THEME: &str = "theme";
/// Record kind for a service template.
pub const RECORD_SERVICE_TEMPLATE: &str = "service_template";
/// Record kind for an installed Bible translation.
pub const RECORD_BIBLE_TRANSLATION: &str = "bible_translation";
/// Record kind for workspace metadata (selection, outputs, filters, preview).
pub const RECORD_META: &str = "meta";
/// Record kind for an operator media-library asset.
pub const RECORD_MEDIA_ASSET: &str = "media_asset";

/// Identifier used for the single workspace metadata record.
pub const META_ID: &str = "workspace";

/// Version of the bundled offline Bible set preinstalled into workspaces.
/// Version 2 preinstalls the complete 14-translation Electron manifest set.
/// Existing workspaces below this version receive missing manifest
/// translations once, without resurrecting translations the operator removes
/// after the upgrade.
const BUNDLED_BIBLE_SEED_VERSION: u32 = 2;

/// A serialized content record that can be persisted by the storage layer.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ContentRecord {
    /// Record kind.
    pub kind: String,
    /// Stable object identifier.
    pub id: String,
    /// Schema version of the serialized data.
    pub schema_version: u32,
    /// JSON payload.
    pub data: String,
    /// Last update timestamp.
    pub updated_at: String,
}

/// Incremental persistence batch produced by the workspace.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct ContentChanges {
    /// Records to insert or replace.
    pub upserts: Vec<ContentRecord>,
    /// Records to delete as `(kind, id)` pairs.
    pub deletes: Vec<(String, String)>,
}

impl ContentChanges {
    /// Whether no persistence work is required.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.upserts.is_empty() && self.deletes.is_empty()
    }
}

/// Persisted workspace metadata.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
struct WorkspaceMeta {
    editor_presentation_id: Option<String>,
    editor_slide_id: Option<String>,
    preview_presentation_id: Option<String>,
    preview_slide_id: Option<String>,
    selected_song_id: Option<String>,
    song_filter: SongFilter,
    selected_service_id: Option<String>,
    selected_item_id: Option<String>,
    bible_active_translation_id: Option<String>,
    bible_selected_book: Option<String>,
    bible_selected_chapter: Option<u16>,
    bible_selected_verse: Option<u16>,
    bible_selected_end_verse: Option<u16>,
    outputs: OutputManager,
    #[serde(default)]
    slide_settings: SlideSettings,
    #[serde(default = "default_bible_whole_chapter")]
    bible_whole_chapter: bool,
    #[serde(default)]
    bible_parallel_enabled: bool,
    #[serde(default)]
    bible_parallel_translation_id: Option<String>,
    #[serde(default)]
    presentation_query: String,
    #[serde(default)]
    bundled_bible_seed_version: u32,
    #[serde(default)]
    global_background: Option<MediaBackground>,
}

const fn default_bible_whole_chapter() -> bool {
    true
}

/// Read-only editor state projected to the UI.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct EditorReadModel {
    /// Presentation open in the editor.
    pub presentation_id: Option<String>,
    /// Active slide in the editor.
    pub active_slide_id: Option<String>,
    /// Selected slides.
    pub selected_slide_ids: Vec<String>,
    /// Selected elements on the active slide.
    pub selected_element_ids: Vec<String>,
    /// Undo steps available.
    pub undo_len: usize,
    /// Redo steps available.
    pub redo_len: usize,
    /// Items on the clipboard.
    pub clipboard_len: usize,
    /// Whether the document has unsaved edits.
    pub dirty: bool,
}

/// UI-friendly snapshot of the Bible library without shipping whole
/// translations on every event.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ContentBibleReadModel {
    /// Verified catalogue of the 14 legacy manifest translations with licence
    /// metadata and bundled/local-only status.
    pub catalog: Vec<BibleCatalogEntry>,
    /// Installed translation summaries.
    pub translations: Vec<BibleTranslationSummary>,
    /// Active translation summary.
    pub active_translation_id: Option<String>,
    /// Active translation name.
    pub active_name: String,
    /// Active translation abbreviation.
    pub active_abbreviation: String,
    /// Active translation language.
    pub active_language: String,
    /// Active translation licence label.
    pub license_name: String,
    /// Active translation attribution.
    pub attribution: String,
    /// Whether the full canon is installed.
    pub complete: bool,
    /// Whether the active translation may be redistributed.
    pub redistributable: bool,
    /// Books in the active translation.
    pub books: Vec<String>,
    /// Chapter numbers in the selected book.
    pub chapters: Vec<u16>,
    /// Selected book.
    pub selected_book: Option<String>,
    /// Selected chapter.
    pub selected_chapter: Option<u16>,
    /// First selected verse.
    pub selected_verse: Option<u16>,
    /// Last selected verse.
    pub selected_end_verse: Option<u16>,
    /// Resolved verses for the selected passage.
    pub verses: Vec<crate::bible::BibleVerse>,
    /// Every verse in the selected book/chapter of the active translation,
    /// used by the inline Bible browser verse grid.
    #[serde(default)]
    pub chapter_verses: Vec<crate::bible::BibleVerse>,
    /// Human-readable current reference.
    pub reference: String,
    /// Error resolving the current selection, if any.
    pub selection_error: Option<String>,
    /// Whether chapter selection means the whole chapter.
    pub whole_chapter: bool,
    /// Whether a parallel translation is shown.
    pub parallel_enabled: bool,
    /// Parallel translation identifier, when selected.
    pub parallel_translation_id: Option<String>,
    /// Parallel translation abbreviation, when selected.
    pub parallel_abbreviation: Option<String>,
    /// Parallel verses for the current passage.
    pub parallel_verses: Vec<crate::bible::BibleVerse>,
    /// Bible keyword search query.
    pub search_query: String,
    /// Bible keyword search hits.
    pub search_hits: Vec<BibleSearchHit>,
}

/// Summary of an installed translation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BibleTranslationSummary {
    /// Translation identifier.
    pub id: String,
    /// Abbreviation.
    pub abbreviation: String,
    /// Display name.
    pub name: String,
    /// Language.
    pub language: String,
    /// Licence name.
    pub license_name: String,
    /// Required attribution text.
    pub attribution: String,
    /// Whether the translation is public domain.
    pub public_domain: bool,
    /// Whether the text may be redistributed.
    pub redistributable: bool,
    /// Whether the text ships bundled with this build.
    pub bundled: bool,
    /// Whether the translation is complete.
    pub complete: bool,
}

/// Complete read model delivered to UI and diagnostics.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ContentReadModel {
    /// All presentations.
    pub presentations: Vec<Presentation>,
    /// All songs.
    pub songs: Vec<Song>,
    /// All service plans.
    pub services: Vec<Service>,
    /// All themes.
    pub themes: Vec<Theme>,
    /// Service templates.
    pub service_templates: Vec<ServiceTemplate>,
    /// Installed Bible library summary and selected passage.
    pub bible: ContentBibleReadModel,
    /// Stored Slide Settings (style scopes, not presentation slides).
    pub slide_settings: SlideSettings,
    /// Resolved Slide Settings styles for every scope.
    pub slide_styles: SlideStyleSet,
    /// Active Slide Settings base theme identifier.
    pub active_theme_id: String,
    /// Presentation library search query.
    pub presentation_query: String,
    /// Filtered presentation ids in library order.
    pub filtered_presentation_ids: Vec<String>,
    /// Preview/Program runtime.
    pub runtime: PreviewProgram,
    /// Output assignments and displays.
    pub outputs: OutputManager,
    /// Editor state.
    pub editor: EditorReadModel,
    /// Derived media references.
    pub media: Vec<crate::project::MediaReference>,
    /// Operator media-library assets (links/uploads, categories and thumbnails).
    pub media_assets: Vec<MediaAsset>,
    /// Selected song.
    pub selected_song_id: Option<String>,
    /// Song search text.
    pub song_query: String,
    /// Complete song filter.
    pub song_filter: SongFilter,
    /// Filtered song ids, in display order.
    pub filtered_song_ids: Vec<String>,
    /// Selected service.
    pub selected_service_id: Option<String>,
    /// Selected service item.
    pub selected_item_id: Option<String>,
    /// Last launched service item, if any.
    pub last_launch: Option<LaunchOutcome>,
}

/// Result of launching a service item into the presentation workflow.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LaunchOutcome {
    /// Service item identifier.
    pub item_id: String,
    /// What was launched.
    pub kind: ServiceItemKind,
    /// Presentation loaded into Preview and the editor.
    pub presentation_id: Option<String>,
    /// Whether a presentation was generated during launch.
    pub generated: bool,
    /// Media path when launching a media reference without a composable slide.
    pub media_path: Option<String>,
    /// Operator-facing description.
    pub detail: String,
}

/// Authoritative Phase 3 content workspace.
#[derive(Debug, Clone)]
pub struct ContentWorkspace {
    presentations: Vec<Presentation>,
    songs: Vec<Song>,
    services: Vec<Service>,
    service_templates: Vec<ServiceTemplate>,
    themes: Vec<Theme>,
    bible: BibleLibrary,
    outputs: OutputManager,
    runtime: PreviewProgram,
    editor: Option<PresentationEditor>,
    selected_song_id: Option<String>,
    song_filter: SongFilter,
    selected_service_id: Option<String>,
    selected_item_id: Option<String>,
    last_launch: Option<LaunchOutcome>,
    presentation_query: String,
    bundled_bible_seed_version: u32,
    slide_settings: SlideSettings,
    bible_whole_chapter: bool,
    bible_parallel_enabled: bool,
    bible_parallel_translation_id: Option<String>,
    bible_search_query: String,
    bible_search_hits: Vec<BibleSearchHit>,
    media_assets: Vec<MediaAsset>,
    dirty: BTreeSet<(String, String)>,
    deleted: BTreeSet<(String, String)>,
}

impl ContentWorkspace {
    /// Build a seeded workspace for a first run. The seed contains real,
    /// editable content so the application is useful before any imports.
    #[must_use]
    pub fn seed() -> Self {
        let themes = builtin_themes();
        let songs = seed_songs();
        let mut presentations = seed_presentations(&themes);
        let mut bible = BibleLibrary::new(bundled_translations().unwrap_or_default())
            .unwrap_or_else(|_| BibleLibrary::default());
        // Electron's default active translation is NKJV.
        if bible.select_translation("bible-eng-nkjv").is_err() {
            let _ = bible.select_translation("bible-eng-asv");
        }
        let templates = builtin_service_templates();
        let mut services = Vec::new();
        let mut service = templates
            .first()
            .and_then(|template| template.instantiate("Sunday Service").ok())
            .unwrap_or_else(|| Service::new("Sunday Service"));
        service.scheduled_for = None;
        service.notes =
            "Seed service plan. Replace items with your own songs, passages and presentations."
                .to_owned();
        let first_song = songs
            .first()
            .map(|song| (song.id.clone(), song.title.clone()));
        let second_song = songs
            .get(1)
            .map(|song| (song.id.clone(), song.title.clone()));
        let first_presentation = presentations
            .first()
            .map(|presentation| (presentation.id.clone(), presentation.metadata.title.clone()));
        let passage = bible.selected_passage();
        let mut song_index = 0;
        for item in &mut service.items {
            match item.kind {
                ServiceItemKind::Song => {
                    let source = if song_index == 0 {
                        &first_song
                    } else {
                        &second_song
                    };
                    if let Some((id, title)) = source {
                        *item = ServiceItem::song(id.clone(), title.clone(), None);
                    }
                    song_index += 1;
                }
                ServiceItemKind::BiblePassage => {
                    if let Some(passage) = &passage {
                        *item = ServiceItem::bible(passage.clone(), "Installed translation");
                    }
                }
                ServiceItemKind::Presentation => {
                    if let Some((id, title)) = &first_presentation {
                        *item = ServiceItem::presentation(id.clone(), title.clone());
                    }
                }
                _ => {}
            }
        }
        if service.validate().is_ok() {
            services.push(service);
        }
        let preview_id = presentations
            .first()
            .map(|presentation| presentation.id.clone());
        let active_theme_id = themes
            .first()
            .map(|theme| theme.id.clone())
            .unwrap_or_else(|| "theme-modern-worship".to_owned());
        let mut workspace = Self {
            presentations: std::mem::take(&mut presentations),
            songs,
            services,
            service_templates: templates,
            themes,
            bible,
            outputs: OutputManager::default(),
            runtime: PreviewProgram::default(),
            editor: None,
            selected_song_id: None,
            song_filter: SongFilter::default(),
            selected_service_id: None,
            selected_item_id: None,
            last_launch: None,
            presentation_query: String::new(),
            bundled_bible_seed_version: BUNDLED_BIBLE_SEED_VERSION,
            slide_settings: SlideSettings::for_theme(active_theme_id),
            bible_whole_chapter: true,
            bible_parallel_enabled: false,
            bible_parallel_translation_id: None,
            bible_search_query: String::new(),
            bible_search_hits: Vec::new(),
            media_assets: Vec::new(),
            dirty: BTreeSet::new(),
            deleted: BTreeSet::new(),
        };
        if let Some(id) = preview_id {
            let _ = workspace.open_presentation(&id);
        }
        workspace.selected_song_id = workspace.songs.first().map(|song| song.id.clone());
        if let Some(id) = workspace.services.first().map(|service| service.id.clone()) {
            workspace.selected_service_id = Some(id);
        }
        workspace.selected_item_id = workspace
            .services
            .first()
            .and_then(|service| service.items.first())
            .map(|item| item.id.clone());
        workspace.mark_all_dirty();
        workspace
    }

    /// Rebuild a workspace from persisted records. Unknown record kinds are
    /// ignored for forward compatibility; malformed known records fail closed.
    ///
    /// # Errors
    ///
    /// Returns a serialization or validation error.
    pub fn from_records(records: &[ContentRecord]) -> Result<Self, ContentError> {
        if records.is_empty() {
            return Ok(Self::seed());
        }
        let mut presentations = Vec::new();
        let mut songs = Vec::new();
        let mut services = Vec::new();
        let mut templates = Vec::new();
        let mut themes = Vec::new();
        let mut translations = Vec::new();
        let mut media_assets: Vec<MediaAsset> = Vec::new();
        let mut meta: Option<WorkspaceMeta> = None;
        for record in records {
            match record.kind.as_str() {
                RECORD_PRESENTATION => {
                    let presentation: Presentation =
                        serde_json::from_str(&record.data).map_err(|error| {
                            ContentError::Serialization(format!(
                                "presentation {}: {error}",
                                record.id
                            ))
                        })?;
                    presentation.validate()?;
                    if presentation.format_version < 1 {
                        return Err(invalid("presentation format version must be at least 1"));
                    }
                    presentations.push(presentation);
                }
                RECORD_SONG => {
                    let song: Song = serde_json::from_str(&record.data).map_err(|error| {
                        ContentError::Serialization(format!("song {}: {error}", record.id))
                    })?;
                    song.validate()?;
                    songs.push(song);
                }
                RECORD_SERVICE => {
                    let service: Service = serde_json::from_str(&record.data).map_err(|error| {
                        ContentError::Serialization(format!("service {}: {error}", record.id))
                    })?;
                    service.validate()?;
                    services.push(service);
                }
                RECORD_SERVICE_TEMPLATE => {
                    let template: ServiceTemplate =
                        serde_json::from_str(&record.data).map_err(|error| {
                            ContentError::Serialization(format!(
                                "service template {}: {error}",
                                record.id
                            ))
                        })?;
                    template.validate()?;
                    templates.push(template);
                }
                RECORD_THEME => {
                    let theme: Theme = serde_json::from_str(&record.data).map_err(|error| {
                        ContentError::Serialization(format!("theme {}: {error}", record.id))
                    })?;
                    theme.validate()?;
                    themes.push(theme);
                }
                RECORD_BIBLE_TRANSLATION => {
                    let translation: BibleTranslation = serde_json::from_str(&record.data)
                        .map_err(|error| {
                            ContentError::Serialization(format!(
                                "Bible translation {}: {error}",
                                record.id
                            ))
                        })?;
                    translation.validate()?;
                    translations.push(translation);
                }
                RECORD_MEDIA_ASSET => {
                    let asset: MediaAsset = serde_json::from_str(&record.data).map_err(|error| {
                        ContentError::Serialization(format!(
                            "media asset {}: {error}",
                            record.id
                        ))
                    })?;
                    asset.validate()?;
                    media_assets.push(asset);
                }
                RECORD_META if record.id == META_ID => {
                    meta = Some(serde_json::from_str(&record.data).map_err(|error| {
                        ContentError::Serialization(format!("workspace metadata: {error}"))
                    })?);
                }
                _ => {}
            }
        }
        if themes.is_empty() {
            themes = builtin_themes();
        }
        if templates.is_empty() {
            templates = builtin_service_templates();
        }
        let loaded_bible_seed_version = if translations.is_empty() {
            0
        } else {
            meta.as_ref()
                .map(|meta| meta.bundled_bible_seed_version)
                .unwrap_or(0)
        };
        let mut migrated_bundled_translations = Vec::new();
        if translations.is_empty() {
            translations = bundled_translations()?;
            migrated_bundled_translations = translations
                .iter()
                .map(|translation| translation.id.clone())
                .collect();
        } else if loaded_bible_seed_version < BUNDLED_BIBLE_SEED_VERSION {
            for translation in bundled_translations()? {
                if translations
                    .iter()
                    .any(|existing| existing.id == translation.id)
                {
                    continue;
                }
                migrated_bundled_translations.push(translation.id.clone());
                translations.push(translation);
            }
        }
        validate_workspace_collections(
            &presentations,
            &songs,
            &services,
            &templates,
            &themes,
            &translations,
        )?;
        let mut bible = BibleLibrary::new(translations)?;
        let meta = meta.unwrap_or_default();
        if let Some(id) = &meta.bible_active_translation_id
            && bible.select_translation(id).is_ok()
        {
            let _ = bible.select_passage(
                None,
                meta.bible_selected_book.as_deref(),
                meta.bible_selected_chapter,
                meta.bible_selected_verse,
                meta.bible_selected_end_verse,
            );
        }
        let selected_song_id = meta
            .selected_song_id
            .clone()
            .filter(|id| songs.iter().any(|song| &song.id == id))
            .or_else(|| songs.first().map(|song| song.id.clone()));
        let mut slide_settings = meta.slide_settings.clone();
        let mut themes = themes;
        migrate_builtin_theme_catalog(&mut themes, &mut slide_settings, &mut presentations);
        if slide_settings.active_theme_id.trim().is_empty()
            || !themes
                .iter()
                .any(|theme| theme.id == slide_settings.active_theme_id)
        {
            slide_settings.active_theme_id = themes
                .first()
                .map(|theme| theme.id.clone())
                .unwrap_or_else(|| "theme-modern-worship".to_owned());
        }
        if slide_settings.validate().is_err() {
            slide_settings = SlideSettings::for_theme(slide_settings.active_theme_id.clone());
        }
        slide_settings.migrate_legacy_overrides();
        let bible_parallel_id = meta.bible_parallel_translation_id.clone().filter(|id| {
            bible
                .translations
                .iter()
                .any(|translation| &translation.id == id)
        });
        let bible_parallel_enabled = meta.bible_parallel_enabled && bible_parallel_id.is_some();
        let mut runtime = PreviewProgram::default();
        runtime.set_global_background(meta.global_background.clone());
        let mut workspace = Self {
            presentations,
            songs,
            services,
            service_templates: templates,
            themes,
            bible,
            outputs: meta.outputs.clone(),
            runtime,
            editor: None,
            selected_song_id,
            song_filter: meta.song_filter.clone(),
            selected_service_id: None,
            selected_item_id: None,
            last_launch: None,
            presentation_query: meta.presentation_query.clone(),
            bundled_bible_seed_version: BUNDLED_BIBLE_SEED_VERSION,
            slide_settings,
            bible_whole_chapter: meta.bible_whole_chapter,
            bible_parallel_enabled,
            bible_parallel_translation_id: bible_parallel_id,
            bible_search_query: String::new(),
            bible_search_hits: Vec::new(),
            media_assets,
            dirty: BTreeSet::new(),
            deleted: BTreeSet::new(),
        };
        let selected_service_id = meta
            .selected_service_id
            .clone()
            .filter(|id| workspace.services.iter().any(|service| &service.id == id))
            .or_else(|| workspace.services.first().map(|service| service.id.clone()));
        if let Some(id) = selected_service_id {
            let _ = workspace.select_service(&id);
            if let Some(item_id) = meta.selected_item_id.as_deref() {
                let _ = workspace.select_service_item(item_id);
            }
        }
        let preview_id = meta
            .preview_presentation_id
            .clone()
            .filter(|id| workspace.presentations.iter().any(|p| &p.id == id))
            .or_else(|| {
                workspace
                    .presentations
                    .first()
                    .map(|presentation| presentation.id.clone())
            });
        if let Some(id) = preview_id {
            workspace.open_presentation(&id)?;
            if let Some(slide_id) = &meta.preview_slide_id {
                let _ = workspace.runtime.select_preview_slide(slide_id);
            }
            if let Some(editor) = &mut workspace.editor
                && let Some(slide_id) = &meta.editor_slide_id
                && editor.presentation().slide(slide_id).is_some()
            {
                let _ = editor.select_slide(slide_id, false);
            }
        }
        let preview_item_background = workspace.selected_item_background_matching_preview();
        workspace.runtime.set_preview_item_background(preview_item_background);
        workspace.restyle_generated_presentations();
        workspace.sync_runtime_themes();
        // Record hydration is not a user edit.
        workspace.dirty.clear();
        workspace.deleted.clear();
        if loaded_bible_seed_version < BUNDLED_BIBLE_SEED_VERSION {
            for id in migrated_bundled_translations {
                workspace.mark(RECORD_BIBLE_TRANSLATION, &id);
            }
            workspace.mark_meta();
        }
        Ok(workspace)
    }

    /// Current read-only projection for snapshots and events.
    #[must_use]
    pub fn read_model(&self) -> ContentReadModel {
        let filter = self.song_filter.clone();
        let filtered_song_ids = search_songs(&self.songs, &filter)
            .into_iter()
            .map(|song| song.id.clone())
            .collect();
        let editor = self
            .editor
            .as_ref()
            .map(|editor| EditorReadModel {
                presentation_id: Some(editor.presentation().id.clone()),
                active_slide_id: editor.active_slide_id().map(str::to_owned),
                selected_slide_ids: editor.selected_slide_ids().iter().cloned().collect(),
                selected_element_ids: editor.selected_element_ids().iter().cloned().collect(),
                undo_len: editor.undo_len(),
                redo_len: editor.redo_len(),
                clipboard_len: editor.clipboard().map_or(0, |clipboard| clipboard.len()),
                dirty: editor.is_dirty(),
            })
            .unwrap_or_default();
        let base_theme = self.active_theme();
        let slide_styles = SlideStyleSet::resolve(&self.slide_settings, &base_theme);
        let presentation_query = self.presentation_query.trim().to_lowercase();
        let filtered_presentations = self
            .presentations
            .iter()
            .filter(|presentation| {
                presentation_query.is_empty()
                    || presentation
                        .metadata
                        .title
                        .to_lowercase()
                        .contains(&presentation_query)
                    || presentation
                        .metadata
                        .subtitle
                        .to_lowercase()
                        .contains(&presentation_query)
                    || presentation
                        .metadata
                        .description
                        .to_lowercase()
                        .contains(&presentation_query)
                    || presentation
                        .metadata
                        .tags
                        .iter()
                        .any(|tag| tag.to_lowercase().contains(&presentation_query))
            })
            .map(|presentation| presentation.id.clone())
            .collect();
        ContentReadModel {
            presentations: self.presentations.clone(),
            songs: self.songs.clone(),
            services: self.services.clone(),
            themes: self.themes.clone(),
            service_templates: self.service_templates.clone(),
            bible: self.bible_read_model(),
            slide_settings: self.slide_settings.clone(),
            slide_styles,
            active_theme_id: self.slide_settings.active_theme_id.clone(),
            presentation_query: self.presentation_query.clone(),
            filtered_presentation_ids: filtered_presentations,
            runtime: self.runtime.clone(),
            outputs: self.outputs.clone(),
            editor,
            media: crate::project::collect_media_references(&self.presentations),
            media_assets: self.media_assets.clone(),
            selected_song_id: self.selected_song_id.clone(),
            song_query: self.song_filter.query.clone(),
            song_filter: self.song_filter.clone(),
            filtered_song_ids,
            selected_service_id: self.selected_service_id.clone(),
            selected_item_id: self.selected_item_id.clone(),
            last_launch: self.last_launch.clone(),
        }
    }

    /// Full presentation list.
    #[must_use]
    pub fn presentations(&self) -> &[Presentation] {
        &self.presentations
    }

    /// Full songs.
    #[must_use]
    pub fn songs(&self) -> &[Song] {
        &self.songs
    }

    /// Full services.
    #[must_use]
    pub fn services(&self) -> &[Service] {
        &self.services
    }

    /// Full service templates.
    #[must_use]
    pub fn service_templates(&self) -> &[ServiceTemplate] {
        &self.service_templates
    }

    /// Full themes.
    #[must_use]
    pub fn themes(&self) -> &[Theme] {
        &self.themes
    }

    /// Full Bible library.
    #[must_use]
    pub fn bible(&self) -> &BibleLibrary {
        &self.bible
    }

    /// Output assignments.
    #[must_use]
    pub const fn outputs(&self) -> &OutputManager {
        &self.outputs
    }

    /// Preview/Program runtime.
    #[must_use]
    pub const fn runtime(&self) -> &PreviewProgram {
        &self.runtime
    }

    /// Current editor.
    #[must_use]
    pub const fn editor(&self) -> Option<&PresentationEditor> {
        self.editor.as_ref()
    }

    /// Selected song identifier.
    #[must_use]
    pub fn selected_song_id(&self) -> Option<&str> {
        self.selected_song_id.as_deref()
    }

    /// Selected service.
    #[must_use]
    pub fn selected_service(&self) -> Option<&Service> {
        let id = self.selected_service_id.as_deref()?;
        self.services.iter().find(|service| service.id == id)
    }

    /// Selected service identifier.
    #[must_use]
    pub fn selected_service_id(&self) -> Option<&str> {
        self.selected_service_id.as_deref()
    }

    /// Selected service item identifier.
    #[must_use]
    pub fn selected_service_item_id(&self) -> Option<&str> {
        self.selected_item_id.as_deref()
    }

    /// Current song query string.
    #[must_use]
    pub fn song_query(&self) -> &str {
        &self.song_filter.query
    }

    /// Service library view including templates and selection.
    #[must_use]
    pub fn service_library(&self) -> ServiceLibrary {
        ServiceLibrary {
            services: self.services.clone(),
            templates: self.service_templates.clone(),
            selected_service_id: self.selected_service_id.clone(),
            selected_item_id: self.selected_item_id.clone(),
        }
    }

    // ---- Details used by actions ----------------------------------------

    fn theme(&self, id: &str) -> Theme {
        self.themes
            .iter()
            .find(|theme| theme.id == id)
            .cloned()
            .unwrap_or_else(|| builtin_themes()[0].clone())
    }

    fn active_theme(&self) -> Theme {
        self.theme(&self.slide_settings.active_theme_id)
    }

    /// Current Slide Settings state.
    #[must_use]
    pub const fn slide_settings(&self) -> &SlideSettings {
        &self.slide_settings
    }

    /// Resolved style for a content scope against the active base theme.
    #[must_use]
    pub fn resolved_slide_style(&self, scope: SlideSettingsScope) -> SlideStyle {
        let base = self.active_theme();
        self.slide_settings.resolve(&base, scope)
    }

    fn scope_for_presentation(presentation: &Presentation) -> SlideSettingsScope {
        if presentation.metadata.author.eq_ignore_ascii_case("Scripture")
            || presentation
                .metadata
                .tags
                .iter()
                .any(|tag| tag == "generated:bible" || tag == "bible")
        {
            SlideSettingsScope::Bible
        } else if presentation
            .metadata
            .tags
            .iter()
            .any(|tag| tag == "generated:song" || tag == "song")
        {
            SlideSettingsScope::Songs
        } else {
            SlideSettingsScope::Global
        }
    }

    fn theme_for_presentation(&self, presentation: Option<&Presentation>) -> Theme {
        let base = presentation
            .map(|presentation| self.theme(&presentation.theme_id))
            .unwrap_or_else(|| self.active_theme());
        let scope = presentation
            .map(Self::scope_for_presentation)
            .unwrap_or(SlideSettingsScope::Global);
        self.slide_settings.resolve_theme(&base, scope)
    }

    fn sync_runtime_themes(&mut self) {
        let preview_theme = self.theme_for_presentation(self.runtime.preview_presentation());
        let program_theme = self.theme_for_presentation(self.runtime.program_presentation());
        self.runtime.set_surface_themes(preview_theme, program_theme);
    }

    /// Re-apply resolved Bible/song theme styles and safe-area bounds to
    /// generated service presentations so slide-settings edits update existing
    /// previews and live snapshots (matching Electron's live theme rendering).
    fn restyle_generated_presentations(&mut self) {
        let active_theme = self.active_theme();
        let global_style = self
            .slide_settings
            .resolve(&active_theme, SlideSettingsScope::Global);
        let bible_style = self
            .slide_settings
            .resolve(&active_theme, SlideSettingsScope::Bible);
        let song_style = self
            .slide_settings
            .resolve(&active_theme, SlideSettingsScope::Songs);
        let active_id = self.slide_settings.active_theme_id.clone();
        let mut changed = Vec::new();
        for presentation in &mut self.presentations {
            let scope = Self::scope_for_presentation(presentation);
            if scope == SlideSettingsScope::Global && presentation.metadata.tags.iter().any(|tag| tag == "generated:media") {
                continue;
            }
            if presentation.theme_id != active_id {
                presentation.theme_id = active_id.clone();
            }
            match scope {
                SlideSettingsScope::Bible => restyle_generated_presentation(presentation, &bible_style),
                SlideSettingsScope::Songs => restyle_generated_presentation(presentation, &song_style),
                SlideSettingsScope::Global => {
                    apply_global_typography_to_presentation(presentation, &global_style);
                }
            }
            changed.push(presentation.id.clone());
        }
        for id in changed {
            self.mark(RECORD_PRESENTATION, &id);
        }
        // Update preview snapshot from the restyled library presentation so
        // safe-area bounds and typography take effect immediately.
        let preview = self
            .runtime
            .preview_state()
            .presentation_id
            .as_deref()
            .and_then(|id| self.presentations.iter().find(|p| p.id == id).cloned())
            .or_else(|| self.runtime.preview_presentation().cloned());
        if let Some(preview) = preview {
            let theme = self.theme_for_presentation(Some(&preview));
            let _ = self.runtime.refresh_preview(&preview, &theme);
        }
        if let Some(mut program) = self.runtime.program_presentation().cloned() {
            let scope = Self::scope_for_presentation(&program);
            match scope {
                SlideSettingsScope::Bible => {
                    restyle_generated_presentation(&mut program, &bible_style);
                }
                SlideSettingsScope::Songs => {
                    restyle_generated_presentation(&mut program, &song_style);
                }
                SlideSettingsScope::Global => {
                    apply_global_typography_to_presentation(&mut program, &global_style);
                }
            }
            let theme = self.theme_for_presentation(Some(&program));
            self.runtime.restyle_program_snapshot(program, theme);
        }
        self.sync_runtime_themes();
    }

    fn after_style_change(&mut self) {
        self.restyle_generated_presentations();
        self.mark_meta();
    }

    /// Update the presentation library search query.
    pub fn set_presentation_query(&mut self, query: impl Into<String>) {
        self.presentation_query = query.into();
        self.mark_meta();
    }

    /// Change the active projection theme used by generated projected slides.
    ///
    /// # Errors
    ///
    /// Returns [`ContentError::NotFound`] when the theme does not exist.
    pub fn set_active_theme(&mut self, theme_id: &str) -> Result<(), ContentError> {
        if !self.themes.iter().any(|theme| theme.id == theme_id) {
            return Err(not_found(format!("theme {theme_id}")));
        }
        self.slide_settings.active_theme_id = theme_id.to_owned();
        self.refresh_editor_theme();
        self.after_style_change();
        Ok(())
    }

    /// Update Slide Settings for a scope. Global edits mutate the active theme
    /// itself; Bible/song edits are stored as per-theme overrides so switching
    /// themes preserves each theme's independent section settings.
    ///
    /// # Errors
    ///
    /// Returns a validation error for out-of-range values.
    pub fn update_slide_settings(
        &mut self,
        scope: SlideSettingsScope,
        patch: &SlideStyleOverrides,
    ) -> Result<(), ContentError> {
        self.slide_settings.migrate_legacy_overrides();
        let theme_id = self.slide_settings.active_theme_id.clone();
        match scope {
            SlideSettingsScope::Global => {
                let base = self.theme(&theme_id);
                let updated = apply_override_to_theme(&base, patch)?;
                if let Some(existing) = self.themes.iter_mut().find(|theme| theme.id == theme_id) {
                    *existing = updated;
                }
                self.slide_settings.global = SlideStyleOverrides::default();
                self.mark(RECORD_THEME, &theme_id);
                self.refresh_open_theme()?;
            }
            SlideSettingsScope::Bible | SlideSettingsScope::Songs => {
                self.slide_settings.update_for_theme(&theme_id, scope, patch)?;
            }
        }
        self.after_style_change();
        Ok(())
    }

    /// Reset one Slide Settings scope to follow the base theme.
    pub fn reset_slide_settings(&mut self, scope: SlideSettingsScope) {
        self.slide_settings.migrate_legacy_overrides();
        let theme_id = self.slide_settings.active_theme_id.clone();
        self.slide_settings.reset_for_theme(&theme_id, scope);
        match scope {
            SlideSettingsScope::Bible => self.slide_settings.bible = SlideStyleOverrides::default(),
            SlideSettingsScope::Songs => self.slide_settings.songs = SlideStyleOverrides::default(),
            SlideSettingsScope::Global => {}
        }
        self.after_style_change();
    }

    /// Refresh an open editor/preview theme if it references the active theme.
    /// Update the main/top/bottom text of the Preview slide (Slide settings
    /// Content section). Scripture slides are read-only and reject body edits.
    pub fn update_preview_slide_content(
        &mut self,
        main_text: Option<String>,
        top_line: Option<String>,
        bottom_line: Option<String>,
        notes: Option<String>,
    ) -> Result<(), ContentError> {
        let mut presentation = self
            .runtime
            .preview_presentation()
            .cloned()
            .ok_or_else(|| ContentError::Empty("no preview presentation is loaded".to_owned()))?;
        let slide_id = self
            .runtime
            .preview_state()
            .slide_id
            .clone()
            .ok_or_else(|| ContentError::Empty("no preview slide is selected".to_owned()))?;
        let scripture = Self::scope_for_presentation(&presentation) == SlideSettingsScope::Bible;
        if main_text.is_some() && scripture {
            return Err(ContentError::Invalid(
                "scripture text is read-only; change the passage from the Bible tab".to_owned(),
            ));
        }
        let slide = presentation
            .slides
            .iter_mut()
            .find(|slide| slide.id == slide_id)
            .ok_or_else(|| not_found(format!("preview slide {slide_id}")))?;
        if let Some(value) = main_text {
            let target = slide.elements.iter_mut().find(|element| {
                if !element.is_text() {
                    return false;
                }
                let name = element.name.to_ascii_lowercase();
                name != "song title"
                    && name != "scripture reference"
                    && name != "song footer"
                    && name != "translation"
            });
            match target {
                Some(element) => {
                    if let ElementKind::Text(text) = &mut element.kind {
                        text.content = value;
                    }
                }
                None => {
                    let style = self.resolved_slide_style(SlideSettingsScope::Songs).main_text_style();
                    slide.elements.push(Element::text(
                        value,
                        Bounds::new(260.0, 340.0, 1400.0, 400.0),
                        style,
                    ));
                }
            }
        }
        if let Some(value) = top_line {
            if let Some(element) = slide.elements.iter_mut().find(|element| {
                matches!(element.name.to_ascii_lowercase().as_str(), "song title" | "scripture reference")
            }) {
                if let ElementKind::Text(text) = &mut element.kind {
                    text.content = value;
                }
            } else {
                slide.name = value;
            }
        }
        if let Some(value) = bottom_line {
            if let Some(element) = slide.elements.iter_mut().find(|element| {
                matches!(element.name.to_ascii_lowercase().as_str(), "song footer" | "translation")
            }) {
                if let ElementKind::Text(text) = &mut element.kind {
                    text.content = value;
                }
            }
        }
        if let Some(value) = notes {
            // The Slide settings sheet edits the active item's speaker notes
            // (Electron `PlaylistItem.speakerNotes`). Keep the preview slide and
            // every slide of the same generated presentation in sync so the
            // stage display shows the note across the whole item.
            slide.notes = value.clone();
            for other in &mut presentation.slides {
                other.notes = value.clone();
            }
            if let (Some(service_id), Some(item_id)) = (
                self.selected_service_id.clone(),
                self.selected_item_id.clone(),
            ) {
                let mut marked = false;
                if let Some(service) = self.services.iter_mut().find(|s| s.id == service_id)
                    && let Some(item) = service.items.iter_mut().find(|item| item.id == item_id)
                {
                    item.notes = value;
                    service.updated_at = now_utc();
                    marked = true;
                }
                if marked {
                    self.mark(RECORD_SERVICE, &service_id);
                }
            }
        }
        let id = presentation.id.clone();
        if let Some(index) = self.presentations.iter().position(|existing| existing.id == id) {
            self.presentations[index] = presentation.clone();
            self.mark(RECORD_PRESENTATION, &id);
            if let Some(editor) = &self.editor
                && editor.presentation().id == id
            {
                let mut updated_editor = PresentationEditor::new(presentation.clone())?;
                updated_editor.mark_saved();
                self.editor = Some(updated_editor);
            }
        }
        let theme = self.theme_for_presentation(Some(&presentation));
        self.runtime.refresh_preview(&presentation, &theme)?;
        self.after_style_change();
        Ok(())
    }

    fn refresh_editor_theme(&mut self) {
        let Some(editor) = &self.editor else {
            return;
        };
        let presentation = editor.presentation().clone();
        let theme = self.theme_for_presentation(Some(&presentation));
        if self.runtime.preview_state().presentation_id.as_deref() == Some(presentation.id.as_str())
        {
            let _ = self.runtime.refresh_preview(&presentation, &theme);
        }
    }

    fn sync_editor_change(&mut self) -> Result<(), ContentError> {
        let Some(editor) = &self.editor else {
            return Ok(());
        };
        let presentation = editor.presentation().clone();
        presentation.validate()?;
        let id = presentation.id.clone();
        let index = self
            .presentations
            .iter()
            .position(|existing| existing.id == id)
            .ok_or_else(|| not_found(format!("presentation {id}")))?;
        let theme = self.theme_for_presentation(Some(&presentation));
        self.presentations[index] = presentation.clone();
        self.mark(RECORD_PRESENTATION, &id);
        self.mark_meta();
        if self.runtime.preview_state().presentation_id.as_deref() == Some(id.as_str()) {
            self.runtime.refresh_preview(&presentation, &theme)?;
        }
        Ok(())
    }

    /// Run an edit against the open presentation, validate and publish it to
    /// the library, Preview (when it is the previewed deck) and persistence
    /// tracking.
    ///
    /// # Errors
    ///
    /// Returns an empty-state error when no presentation is open, or the
    /// editor's validation error.
    pub fn edit_open<T>(
        &mut self,
        edit: impl FnOnce(&mut PresentationEditor) -> Result<T, ContentError>,
    ) -> Result<T, ContentError> {
        let editor = self.editor.as_mut().ok_or_else(|| {
            ContentError::Empty("no presentation is open in the editor".to_owned())
        })?;
        let value = edit(editor)?;
        self.sync_editor_change()?;
        // The editor's active slide and the Preview selection stay aligned for
        // the presentation open in the editor.
        if let Some(editor) = &self.editor {
            let presentation_id = editor.presentation().id.clone();
            let slide_id = editor.active_slide_id().map(str::to_owned);
            if self.runtime.preview_state().presentation_id.as_deref()
                == Some(presentation_id.as_str())
                && let Some(slide_id) = slide_id
            {
                let _ = self.runtime.select_preview_slide(&slide_id);
            }
        }
        Ok(value)
    }

    // ---- Presentations ---------------------------------------------------

    /// Create a presentation, selecting it for editing and Preview.
    ///
    /// # Errors
    ///
    /// Returns a validation error for an empty title.
    pub fn create_presentation(
        &mut self,
        title: impl Into<String>,
    ) -> Result<String, ContentError> {
        let title = title.into();
        if title.trim().is_empty() {
            return Err(invalid("presentation title must not be empty"));
        }
        let theme = self
            .themes
            .first()
            .cloned()
            .ok_or_else(|| invalid("no themes exist"))?;
        let mut presentation = Presentation::new(title);
        presentation.theme_id = theme.id.clone();
        presentation.validate()?;
        let id = presentation.id.clone();
        self.presentations.push(presentation);
        self.mark(RECORD_PRESENTATION, &id);
        self.open_presentation(&id)?;
        Ok(id)
    }

    /// Open a presentation in the editor and Preview.
    ///
    /// # Errors
    ///
    /// Returns a not-found error or validation error.
    pub fn open_presentation(&mut self, presentation_id: &str) -> Result<(), ContentError> {
        let presentation = self
            .presentations
            .iter()
            .find(|presentation| presentation.id == presentation_id)
            .cloned()
            .ok_or_else(|| not_found(format!("presentation {presentation_id}")))?;
        let theme = self.theme_for_presentation(Some(&presentation));
        let mut editor = PresentationEditor::new(presentation.clone())?;
        editor.mark_saved();
        self.editor = Some(editor);
        self.runtime.load_preview(&presentation, &theme)?;
        self.mark_meta();
        Ok(())
    }

    /// Duplicate a presentation with fresh identifiers and open the copy.
    ///
    /// # Errors
    ///
    /// Returns a not-found error.
    pub fn duplicate_presentation(
        &mut self,
        presentation_id: &str,
    ) -> Result<String, ContentError> {
        let source = self
            .presentations
            .iter()
            .find(|presentation| presentation.id == presentation_id)
            .cloned()
            .ok_or_else(|| not_found(format!("presentation {presentation_id}")))?;
        let mut copy = source;
        copy.id = new_id("pres");
        copy.metadata.title = format!("{} copy", copy.metadata.title);
        for slide in &mut copy.slides {
            slide.id = new_id("slide");
            for element in &mut slide.elements {
                element.id = new_id("el");
            }
        }
        copy.touch();
        copy.validate()?;
        let id = copy.id.clone();
        self.presentations.push(copy);
        self.mark(RECORD_PRESENTATION, &id);
        self.open_presentation(&id)?;
        Ok(id)
    }

    /// Delete a presentation. Presentations referenced by a service item are
    /// protected so plans never contain dangling references.
    ///
    /// # Errors
    ///
    /// Returns a not-found error or a conflict when a service uses it.
    pub fn delete_presentation(&mut self, presentation_id: &str) -> Result<(), ContentError> {
        if !self
            .presentations
            .iter()
            .any(|presentation| presentation.id == presentation_id)
        {
            return Err(not_found(format!("presentation {presentation_id}")));
        }
        if let Some(service) = self.services.iter().find(|service| {
            service.items.iter().any(|item| {
                matches!(
                    &item.source,
                    Some(ServiceItemSource::Presentation { presentation_id: id }) if id == presentation_id
                )
            })
        }) {
            return Err(ContentError::Conflict(format!(
                "presentation is used by service {:?}; remove or repoint that item first",
                service.title
            )));
        }
        let was_editor = self
            .editor
            .as_ref()
            .is_some_and(|editor| editor.presentation().id == presentation_id);
        let was_preview =
            self.runtime.preview_state().presentation_id.as_deref() == Some(presentation_id);
        self.presentations
            .retain(|presentation| presentation.id != presentation_id);
        self.mark_deleted(RECORD_PRESENTATION, presentation_id);
        if was_editor {
            self.editor = None;
        }
        if was_preview {
            self.runtime.unload_preview();
        }
        if was_editor && let Some(next) = self.presentations.first().map(|p| p.id.clone()) {
            self.open_presentation(&next)?;
        }
        self.mark_meta();
        Ok(())
    }

    // ---- Themes ----------------------------------------------------------

    /// Create a custom theme derived from an existing theme.
    ///
    /// # Errors
    ///
    /// Returns a validation error or not-found base theme.
    pub fn create_theme(
        &mut self,
        name: impl Into<String>,
        base_theme_id: &str,
    ) -> Result<String, ContentError> {
        let name = name.into();
        if name.trim().is_empty() {
            return Err(invalid("theme name must not be empty"));
        }
        let base = self
            .themes
            .iter()
            .find(|theme| theme.id == base_theme_id)
            .cloned()
            .ok_or_else(|| not_found(format!("theme {base_theme_id}")))?;
        let mut theme = base;
        theme.id = new_id("theme");
        theme.name = name;
        theme.builtin = false;
        theme.validate()?;
        let id = theme.id.clone();
        self.themes.push(theme);
        self.mark(RECORD_THEME, &id);
        Ok(id)
    }

    /// Replace a custom theme. Built-in themes are immutable.
    ///
    /// # Errors
    ///
    /// Returns a not-found, conflict or validation error.
    pub fn update_theme(&mut self, theme: Theme) -> Result<(), ContentError> {
        let existing = self
            .themes
            .iter()
            .find(|existing| existing.id == theme.id)
            .ok_or_else(|| not_found(format!("theme {}", theme.id)))?;
        if existing.builtin {
            return Err(ContentError::Conflict(
                "built-in themes cannot be replaced".to_owned(),
            ));
        }
        theme.validate()?;
        if theme.builtin {
            return Err(invalid("custom theme marker must be false"));
        }
        let id = theme.id.clone();
        let index = self
            .themes
            .iter()
            .position(|existing| existing.id == id)
            .expect("checked");
        self.themes[index] = theme;
        self.mark(RECORD_THEME, &id);
        self.refresh_open_theme()?;
        self.after_style_change();
        Ok(())
    }

    /// Delete a custom theme that is not referenced by a presentation.
    ///
    /// # Errors
    ///
    /// Returns a not-found, conflict or validation error.
    pub fn delete_theme(&mut self, theme_id: &str) -> Result<(), ContentError> {
        let theme = self
            .themes
            .iter()
            .find(|theme| theme.id == theme_id)
            .ok_or_else(|| not_found(format!("theme {theme_id}")))?;
        if theme.builtin {
            return Err(ContentError::Conflict(
                "built-in themes cannot be deleted".to_owned(),
            ));
        }
        if let Some(presentation) = self
            .presentations
            .iter()
            .find(|presentation| presentation.theme_id == theme_id)
        {
            return Err(ContentError::Conflict(format!(
                "theme is used by presentation {:?}",
                presentation.metadata.title
            )));
        }
        self.themes.retain(|theme| theme.id != theme_id);
        self.slide_settings.theme_overrides.remove(theme_id);
        self.mark_deleted(RECORD_THEME, theme_id);
        self.after_style_change();
        Ok(())
    }

    fn refresh_open_theme(&mut self) -> Result<(), ContentError> {
        if let Some(editor) = &self.editor {
            let presentation = editor.presentation().clone();
            let theme = self.theme_for_presentation(Some(&presentation));
            if self.runtime.preview_state().presentation_id.as_deref()
                == Some(presentation.id.as_str())
            {
                self.runtime.refresh_preview(&presentation, &theme)?;
            }
        }
        Ok(())
    }

    /// Create a presentation that displays a custom title card.
    fn add_generated_presentation(
        &mut self,
        title: &str,
        subtitle: &str,
        notes: &str,
    ) -> Result<String, ContentError> {
        let theme = self
            .themes
            .first()
            .cloned()
            .unwrap_or_else(|| builtin_themes()[0].clone());
        let mut presentation = Presentation::new(title);
        presentation.theme_id = theme.id.clone();
        presentation.metadata.subtitle = subtitle.to_owned();
        let mut slide = PresentationSlide::new(title.to_owned());
        slide.background = Background::Theme;
        let title_style = theme.title_style();
        slide.elements.push(Element::text(
            title.to_owned(),
            Bounds::new(160.0, 300.0, 1600.0, 300.0),
            title_style,
        ));
        if !subtitle.trim().is_empty() {
            let body_style = theme.body_style();
            slide.elements.push(Element::text(
                subtitle.to_owned(),
                Bounds::new(160.0, 640.0, 1600.0, 200.0),
                body_style,
            ));
        }
        slide.notes = notes.to_owned();
        presentation.slides = vec![slide];
        presentation.validate()?;
        let id = presentation.id.clone();
        self.presentations.push(presentation);
        self.mark(RECORD_PRESENTATION, &id);
        self.open_presentation(&id)?;
        Ok(id)
    }

    // ---- Songs -----------------------------------------------------------

    /// Create a song and select it.
    ///
    /// # Errors
    ///
    /// Returns a validation error, including duplicate identifiers.
    pub fn create_song(&mut self, song: Song) -> Result<String, ContentError> {
        song.validate()?;
        if self.songs.iter().any(|existing| existing.id == song.id) {
            return Err(ContentError::Conflict(format!(
                "song {} already exists",
                song.id
            )));
        }
        let id = song.id.clone();
        self.songs.push(song);
        self.mark(RECORD_SONG, &id);
        self.selected_song_id = Some(id.clone());
        self.mark_meta();
        Ok(id)
    }

    /// Replace an existing song.
    ///
    /// # Errors
    ///
    /// Returns a not-found or validation error.
    pub fn update_song(&mut self, song: Song) -> Result<(), ContentError> {
        song.validate()?;
        let index = self
            .songs
            .iter()
            .position(|existing| existing.id == song.id)
            .ok_or_else(|| not_found(format!("song {}", song.id)))?;
        let id = song.id.clone();
        self.songs[index] = song;
        self.mark(RECORD_SONG, &id);
        Ok(())
    }

    /// Delete a song that is not referenced by a service.
    ///
    /// # Errors
    ///
    /// Returns a not-found or conflict error.
    pub fn delete_song(&mut self, song_id: &str) -> Result<(), ContentError> {
        if !self.songs.iter().any(|song| song.id == song_id) {
            return Err(not_found(format!("song {song_id}")));
        }
        if let Some(service) = self.services.iter().find(|service| {
            service.items.iter().any(|item| {
                matches!(
                    &item.source,
                    Some(ServiceItemSource::Song { song_id: id, .. }) if id == song_id
                )
            })
        }) {
            return Err(ContentError::Conflict(format!(
                "song is used by service {:?}; remove or repoint that item first",
                service.title
            )));
        }
        self.songs.retain(|song| song.id != song_id);
        self.mark_deleted(RECORD_SONG, song_id);
        if self.selected_song_id.as_deref() == Some(song_id) {
            self.selected_song_id = self.songs.first().map(|song| song.id.clone());
        }
        self.mark_meta();
        Ok(())
    }

    /// Select a song by id.
    ///
    /// # Errors
    ///
    /// Returns a not-found error.
    pub fn select_song(&mut self, song_id: &str) -> Result<(), ContentError> {
        if !self.songs.iter().any(|song| song.id == song_id) {
            return Err(not_found(format!("song {song_id}")));
        }
        self.selected_song_id = Some(song_id.to_owned());
        self.mark_meta();
        Ok(())
    }

    /// Search and filter songs using a temporary filter.
    #[must_use]
    pub fn find_songs<'a>(&'a self, filter: &SongFilter) -> Vec<&'a Song> {
        search_songs(&self.songs, filter)
    }

    /// Install songs from a song collection JSON document.
    ///
    /// # Errors
    ///
    /// Returns an unsupported, validation or conflict error.
    pub fn import_songs(
        &mut self,
        json: &str,
        policy: ImportPolicy,
    ) -> Result<(usize, usize), ContentError> {
        let incoming = import_song_collection(json)?;
        let mut imported = 0;
        let mut skipped = 0;
        for song in incoming {
            if let Some(index) = self
                .songs
                .iter()
                .position(|existing| existing.id == song.id)
            {
                match policy {
                    ImportPolicy::SkipExisting => {
                        skipped += 1;
                        continue;
                    }
                    ImportPolicy::ReplaceExisting => {
                        self.songs[index] = song.clone();
                        self.mark(RECORD_SONG, &song.id);
                        imported += 1;
                        continue;
                    }
                }
            }
            self.songs.push(song.clone());
            self.mark(RECORD_SONG, &song.id);
            imported += 1;
        }
        if self.selected_song_id.is_none() {
            self.selected_song_id = self.songs.first().map(|song| song.id.clone());
        }
        self.mark_meta();
        Ok((imported, skipped))
    }

    /// Export all songs as a song collection JSON document.
    ///
    /// # Errors
    ///
    /// Returns a validation or serialization error.
    pub fn export_songs(&self) -> Result<String, ContentError> {
        export_song_collection(&self.songs)
    }

    /// Import a song collection from a file.
    ///
    /// # Errors
    ///
    /// Returns an I/O, format, validation or merge error.
    pub fn import_songs_from_path(
        &mut self,
        path: &std::path::Path,
        policy: ImportPolicy,
    ) -> Result<(usize, usize), ContentError> {
        let json = std::fs::read_to_string(path)?;
        self.import_songs(&json, policy)
    }

    /// Export the song collection to a file.
    ///
    /// # Errors
    ///
    /// Returns a format, serialization or I/O error.
    pub fn export_songs_to_path(&self, path: &std::path::Path) -> Result<(), ContentError> {
        let json = self.export_songs()?;
        std::fs::write(path, json)?;
        Ok(())
    }

    /// Save a song (create or update) and optionally add it to the current
    /// service or take it live. This is the transactional core behind the
    /// original editor's "Save to library", "Save and add to playlist" and
    /// "Save and go live" actions.
    ///
    /// # Errors
    ///
    /// Returns a validation, not-found, conversion or Preview error.
    pub fn save_song_with_usage(
        &mut self,
        song: Song,
        usage: SongUsageAction,
    ) -> Result<String, ContentError> {
        let id = song.id.clone();
        if self.songs.iter().any(|existing| existing.id == song.id) {
            self.update_song(song)?;
        } else {
            self.create_song(song)?;
        }
        self.use_song(&id, usage)?;
        Ok(id)
    }

    /// Apply an action to an existing song: add to the service and optionally
    /// generate slides and take them live.
    ///
    /// # Errors
    ///
    /// Returns a not-found, validation or Preview error.
    pub fn use_song(&mut self, song_id: &str, usage: SongUsageAction) -> Result<(), ContentError> {
        if !self.songs.iter().any(|song| song.id == song_id) {
            return Err(not_found(format!("song {song_id}")));
        }
        match usage {
            SongUsageAction::Library => {
                self.select_song(song_id)?;
            }
            SongUsageAction::Service => {
                self.add_song_to_service(song_id, None, None)?;
            }
            SongUsageAction::GoLive => {
                self.add_song_to_service(song_id, None, None)?;
                self.convert_song_to_presentation(song_id, None)?;
                self.runtime.send_preview_to_program()?;
            }
        }
        Ok(())
    }

    /// Convert a song into a presentation, add it to the library and open it.
    ///
    /// # Errors
    ///
    /// Returns a not-found, validation or conversion error.
    pub fn convert_song_to_presentation(
        &mut self,
        song_id: &str,
        arrangement_id: Option<&str>,
    ) -> Result<String, ContentError> {
        let song = self
            .songs
            .iter()
            .find(|song| song.id == song_id)
            .cloned()
            .ok_or_else(|| not_found(format!("song {song_id}")))?;
        let theme = self.active_theme();
        let style = self.resolved_slide_style(SlideSettingsScope::Songs);
        let presentation = song.to_presentation_with_style(&theme, &style, arrangement_id)?;
        let id = presentation.id.clone();
        self.presentations.push(presentation);
        self.mark(RECORD_PRESENTATION, &id);
        self.open_presentation(&id)?;
        Ok(id)
    }

    // ---- Bible -----------------------------------------------------------

    fn bible_read_model(&self) -> ContentBibleReadModel {
        let catalog = bible_catalog().to_vec();
        let summaries = self
            .bible
            .translations
            .iter()
            .map(|translation| BibleTranslationSummary {
                id: translation.id.clone(),
                abbreviation: translation.abbreviation.clone(),
                name: translation.name.clone(),
                language: translation.language.clone(),
                license_name: translation.license.name.clone(),
                attribution: translation.license.attribution.clone(),
                public_domain: translation.license.public_domain,
                redistributable: translation.license.may_redistribute(),
                bundled: is_bundled_translation_id(&translation.id),
                complete: translation.complete,
            })
            .collect();
        let active = self.bible.active_translation();
        let selection = self.bible.selected_content();
        let (verses, error) = match &selection {
            Ok(content) => (content.verses.clone(), None),
            Err(error) => (Vec::new(), Some(error.to_string())),
        };
        let chapter_verses = self
            .bible
            .active_translation()
            .and_then(|translation| {
                let book = self.bible.selected_book.as_deref()?;
                let chapter = self.bible.selected_chapter?;
                translation.chapter(book, chapter)
            })
            .map(|chapter| chapter.verses.clone())
            .unwrap_or_default();
        let parallel = self.selected_parallel_content();
        let parallel_translation = self
            .bible_parallel_translation_id
            .as_deref()
            .and_then(|id| self.bible.translations.iter().find(|entry| entry.id == id));
        ContentBibleReadModel {
            catalog,
            translations: summaries,
            active_translation_id: active.map(|translation| translation.id.clone()),
            active_name: active
                .map(|translation| translation.name.clone())
                .unwrap_or_default(),
            active_abbreviation: active
                .map(|translation| translation.abbreviation.clone())
                .unwrap_or_default(),
            active_language: active
                .map(|translation| translation.language.clone())
                .unwrap_or_default(),
            license_name: active
                .map(|translation| translation.license.name.clone())
                .unwrap_or_default(),
            attribution: active
                .map(|translation| translation.license.attribution.clone())
                .unwrap_or_default(),
            complete: active.is_some_and(|translation| translation.complete),
            redistributable: active
                .is_some_and(|translation| translation.license.may_redistribute()),
            books: active
                .map(|translation| {
                    translation
                        .books
                        .iter()
                        .map(|book| book.name.clone())
                        .collect()
                })
                .unwrap_or_default(),
            chapters: self
                .bible
                .active_translation()
                .and_then(|translation| {
                    self.bible
                        .selected_book
                        .as_deref()
                        .and_then(|book| translation.book(book))
                })
                .map(|book| book.chapters.iter().map(|chapter| chapter.number).collect())
                .unwrap_or_default(),
            selected_book: self.bible.selected_book.clone(),
            selected_chapter: self.bible.selected_chapter,
            selected_verse: self.bible.selected_verse,
            selected_end_verse: self.bible.selected_end_verse,
            verses,
            chapter_verses,
            reference: self.bible.reference_label(),
            selection_error: error,
            whole_chapter: self.bible_whole_chapter,
            parallel_enabled: self.bible_parallel_enabled,
            parallel_translation_id: self.bible_parallel_translation_id.clone(),
            parallel_abbreviation: parallel_translation
                .map(|translation| translation.abbreviation.clone()),
            parallel_verses: parallel.map(|content| content.verses).unwrap_or_default(),
            search_query: self.bible_search_query.clone(),
            search_hits: self.bible_search_hits.clone(),
        }
    }

    /// Resolve the current passage in the enabled parallel translation.
    #[must_use]
    fn selected_parallel_content(&self) -> Option<crate::bible::PassageContent> {
        if !self.bible_parallel_enabled {
            return None;
        }
        let parallel_id = self.bible_parallel_translation_id.as_deref()?;
        if self.bible.active_translation_id.as_deref() == Some(parallel_id) {
            return None;
        }
        let selected = self.bible.selected_passage()?;
        self.bible
            .passage_content(&crate::bible::BiblePassage {
                translation_id: parallel_id.to_owned(),
                ..selected
            })
            .ok()
    }

    /// Switch the active Bible translation.
    ///
    /// # Errors
    ///
    /// Returns a not-found error.
    pub fn select_bible_translation(&mut self, translation_id: &str) -> Result<(), ContentError> {
        self.bible.select_translation(translation_id)?;
        if self.bible_parallel_translation_id.as_deref() == Some(translation_id) {
            // A translation cannot be both primary and parallel. Mirror the
            // original Bible tab: clear the parallel choice and leave dual
            // display mode.
            self.bible_parallel_translation_id = None;
            self.bible_parallel_enabled = false;
        }
        if self.bible_whole_chapter {
            let _ = self.expand_selected_chapter();
        }
        self.mark_meta();
        Ok(())
    }

    /// Clear the chosen parallel translation and leave dual display mode.
    ///
    /// # Errors
    ///
    /// Returns an empty-state error only when no translation is installed.
    pub fn clear_bible_parallel(&mut self) -> Result<(), ContentError> {
        self.bible_parallel_enabled = false;
        self.bible_parallel_translation_id = None;
        self.mark_meta();
        Ok(())
    }

    /// Toggle the displayed reading between the current translation and the
    /// chosen parallel translation when dual display is off. Mirrors the
    /// original `Translate to X` action; the two translations swap roles so the
    /// button can toggle back without losing either selection.
    ///
    /// # Errors
    ///
    /// Returns an empty-state error when no parallel translation is chosen.
    pub fn translate_bible_to_parallel(&mut self) -> Result<(), ContentError> {
        if self.bible_parallel_enabled {
            return Ok(());
        }
        let Some(parallel_id) = self.bible_parallel_translation_id.clone() else {
            return Err(ContentError::Empty(
                "choose a parallel Bible version first".to_owned(),
            ));
        };
        let Some(active_id) = self.bible.active_translation_id.clone() else {
            return Err(ContentError::Empty(
                "no Bible translation is installed".to_owned(),
            ));
        };
        if parallel_id == active_id {
            return Ok(());
        }
        self.bible.select_translation(&parallel_id)?;
        self.bible_parallel_translation_id = Some(active_id);
        if self.bible_whole_chapter {
            let _ = self.expand_selected_chapter();
        }
        self.mark_meta();
        Ok(())
    }

    /// Select a Bible passage and verse range.
    ///
    /// # Errors
    ///
    /// Returns a validation error for unknown or invalid selections.
    pub fn select_bible_passage(
        &mut self,
        translation_id: Option<&str>,
        book: Option<&str>,
        chapter: Option<u16>,
        verse: Option<u16>,
        end_verse: Option<u16>,
    ) -> Result<(), ContentError> {
        let explicit_verse = verse.is_some();
        let explicit_range = end_verse.is_some();
        self.bible
            .select_passage(translation_id, book, chapter, verse, end_verse)?;
        if explicit_verse || explicit_range {
            self.bible_whole_chapter = false;
        }
        if self.bible_whole_chapter {
            self.expand_selected_chapter()?;
        }
        self.mark_meta();
        Ok(())
    }

    /// Select / deselect whole-chapter mode. When enabled the current chapter
    /// is selected from verse 1 to its final verse; when disabled the
    /// selection collapses back to the current first verse.
    ///
    /// # Errors
    ///
    /// Returns a selection error if no chapter is available.
    pub fn set_bible_whole_chapter(&mut self, enabled: bool) -> Result<(), ContentError> {
        self.bible_whole_chapter = enabled;
        if enabled {
            self.expand_selected_chapter()?;
        } else if let (Some(start), Some(end)) =
            (self.bible.selected_verse, self.bible.selected_end_verse)
            && end > start
        {
            self.bible
                .select_passage(None, None, None, Some(start), Some(start))?;
        }
        self.mark_meta();
        Ok(())
    }

    fn expand_selected_chapter(&mut self) -> Result<(), ContentError> {
        let (Some(book), Some(chapter)) = (
            self.bible.selected_book.clone(),
            self.bible.selected_chapter,
        ) else {
            return Err(ContentError::Empty(
                "no Bible chapter is selected".to_owned(),
            ));
        };
        let (first_verse, last_verse) = self
            .bible
            .active_translation()
            .and_then(|translation| translation.chapter(&book, chapter))
            .and_then(|chapter| {
                Some((
                    chapter.verses.first()?.number,
                    chapter.verses.last()?.number,
                ))
            })
            .ok_or_else(|| not_found(format!("{book} chapter {chapter}")))?;
        self.bible
            .select_passage(None, None, None, Some(first_verse), Some(last_verse))
            .map_err(|error| invalid(error.to_string()))?;
        Ok(())
    }

    /// Enable or disable a parallel Bible translation.
    ///
    /// # Errors
    ///
    /// Returns a not-found error for an unknown translation or an empty-state
    /// error when no second translation is installed.
    pub fn set_bible_parallel(
        &mut self,
        enabled: bool,
        translation_id: Option<&str>,
    ) -> Result<(), ContentError> {
        if !enabled {
            if let Some(id) = translation_id {
                if !self
                    .bible
                    .translations
                    .iter()
                    .any(|translation| translation.id == id)
                {
                    return Err(not_found(format!("Bible translation {id}")));
                }
                if self.bible.active_translation_id.as_deref() != Some(id) {
                    self.bible_parallel_translation_id = Some(id.to_owned());
                }
            }
            self.bible_parallel_enabled = false;
            self.mark_meta();
            return Ok(());
        }
        let active_id = self.bible.active_translation_id.clone();
        let chosen = match translation_id {
            Some(id) => {
                if !self
                    .bible
                    .translations
                    .iter()
                    .any(|translation| translation.id == id)
                {
                    return Err(not_found(format!("Bible translation {id}")));
                }
                id.to_owned()
            }
            None => self
                .bible_parallel_translation_id
                .clone()
                .filter(|id| {
                    self.bible
                        .translations
                        .iter()
                        .any(|translation| &translation.id == id)
                })
                .or_else(|| {
                    self.bible
                        .translations
                        .iter()
                        .find(|translation| Some(&translation.id) != active_id.as_ref())
                        .map(|translation| translation.id.clone())
                })
                .ok_or_else(|| {
                    ContentError::Empty(
                        "install a second Bible translation for parallel view".to_owned(),
                    )
                })?,
        };
        if Some(&chosen) == active_id.as_ref() {
            return Err(invalid(
                "parallel translation must differ from the primary translation",
            ));
        }
        self.bible_parallel_translation_id = Some(chosen);
        self.bible_parallel_enabled = true;
        self.mark_meta();
        Ok(())
    }

    /// Update the Bible keyword search query and its active-translation hits.
    ///
    /// # Errors
    ///
    /// Returns an empty-state error when no translation is installed.
    pub fn set_bible_search(&mut self, query: &str) -> Result<(), ContentError> {
        self.bible_search_query = query.to_owned();
        if query.trim().is_empty() {
            self.bible_search_hits.clear();
            return Ok(());
        }
        self.bible_search_hits =
            self.bible
                .search(query, BibleSearchScope::ActiveTranslation, 35)?;
        Ok(())
    }

    /// Search the active or all translations.
    ///
    /// # Errors
    ///
    /// Returns an empty-state error when no translation is installed.
    pub fn search_bible(
        &self,
        query: &str,
        scope: BibleSearchScope,
        limit: usize,
    ) -> Result<Vec<BibleSearchHit>, ContentError> {
        self.bible.search(query, scope, limit)
    }

    /// Install a Bible translation package.
    ///
    /// # Errors
    ///
    /// Returns an unsupported, licence, validation or conflict error.
    pub fn install_bible_translation(&mut self, json: &str) -> Result<String, ContentError> {
        let id = self.bible.install_translation(json)?;
        self.mark(RECORD_BIBLE_TRANSLATION, &id);
        self.mark_meta();
        Ok(id)
    }

    /// Install one translation that ships bundled with this build.
    ///
    /// This is used to restore a bundled translation after the operator
    /// uninstalled it, and for installing any future verified bundled entry.
    ///
    /// # Errors
    ///
    /// Returns a not-found error for an unknown or non-bundled identifier, or a
    /// conflict when the translation is already installed.
    pub fn install_bundled_bible_translation(
        &mut self,
        translation_id: &str,
    ) -> Result<String, ContentError> {
        if self
            .bible
            .translations
            .iter()
            .any(|translation| translation.id == translation_id)
        {
            return Err(ContentError::Conflict(format!(
                "Bible translation {translation_id} is already installed"
            )));
        }
        let translation = bundled_translation_by_id(translation_id)?.ok_or_else(|| {
            not_found(format!(
                "bundled Bible translation {translation_id} (local-only entries require a licensed package import)"
            ))
        })?;
        let package = BibleTranslationFile {
            format: crate::bible::BIBLE_FORMAT.to_owned(),
            format_version: crate::bible::BIBLE_FORMAT_VERSION,
            exported_at: now_utc(),
            translation,
        };
        let json = serde_json::to_string(&package)?;
        self.install_bible_translation(&json)
    }

    /// Uninstall a translation. A seed fallback ensures at least one remains
    /// only when translations were previously installed.
    ///
    /// # Errors
    ///
    /// Returns a not-found error or a conflict when it is the only installed
    /// translation.
    pub fn uninstall_bible_translation(
        &mut self,
        translation_id: &str,
    ) -> Result<(), ContentError> {
        if self.bible.translations.len() <= 1 {
            return Err(ContentError::Conflict(
                "at least one Bible translation must remain installed".to_owned(),
            ));
        }
        self.bible.uninstall_translation(translation_id)?;
        self.mark_deleted(RECORD_BIBLE_TRANSLATION, translation_id);
        self.mark_meta();
        Ok(())
    }

    /// Export one translation package, honouring licence metadata.
    ///
    /// # Errors
    ///
    /// Returns a not-found or licence error.
    pub fn export_bible_translation(&self, translation_id: &str) -> Result<String, ContentError> {
        self.bible.export_translation(translation_id)
    }

    /// Install a Bible translation package from a file.
    ///
    /// # Errors
    ///
    /// Returns an I/O, format, validation or conflict error.
    pub fn install_bible_translation_from_path(
        &mut self,
        path: &std::path::Path,
    ) -> Result<String, ContentError> {
        let json = std::fs::read_to_string(path)?;
        self.install_bible_translation(&json)
    }

    /// Import a custom or package translation from a JSON or XML file. The
    /// imported translation becomes active, mirroring the original Bible tab's
    /// import flow. Custom imports receive local-only licence metadata.
    ///
    /// # Errors
    ///
    /// Returns an I/O, format, validation or conflict error.
    pub fn import_bible_translation_file(
        &mut self,
        path: &std::path::Path,
        name_override: &str,
        abbreviation_override: &str,
    ) -> Result<String, ContentError> {
        let content = std::fs::read_to_string(path)?;
        let file_name = path
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or_default();
        let translation = parse_bible_import_content(
            &content,
            file_name,
            name_override,
            abbreviation_override,
        )?;
        let id = self.bible.install_translation_value(translation)?;
        self.mark(RECORD_BIBLE_TRANSLATION, &id);
        self.select_bible_translation(&id)?;
        Ok(id)
    }

    /// Export one translation package to a file, honouring licence metadata.
    ///
    /// # Errors
    ///
    /// Returns a not-found, licence, serialization or I/O error.
    pub fn export_bible_translation_to_path(
        &self,
        translation_id: &str,
        path: &std::path::Path,
    ) -> Result<(), ContentError> {
        let json = self.export_bible_translation(translation_id)?;
        std::fs::write(path, json)?;
        Ok(())
    }

    /// Convert the selected Bible passage into a presentation, add it to the
    /// library and open it.
    ///
    /// # Errors
    ///
    /// Returns a selection, validation or conversion error.
    pub fn add_bible_passage_to_presentation(
        &mut self,
        options: &BibleFormatOptions,
    ) -> Result<String, ContentError> {
        let theme = self.active_theme();
        let style = self.resolved_slide_style(SlideSettingsScope::Bible);
        let content = self.bible.selected_content()?;
        let parallel = self.selected_parallel_content();
        let presentation = crate::bible::passage_content_to_presentation_with_style(
            &content,
            parallel.as_ref(),
            &theme,
            &style,
            options,
        )?;
        let id = presentation.id.clone();
        self.presentations.push(presentation);
        self.mark(RECORD_PRESENTATION, &id);
        self.open_presentation(&id)?;
        Ok(id)
    }

    /// Generate slides for the selected Bible passage and optionally add a
    /// Scripture item to the service and/or take the slides live. The original
    /// Bible tab's add-and-go-live workflow is a single action here so the
    /// service item and Program state cannot diverge.
    ///
    /// # Errors
    ///
    /// Returns a selection, conversion, service or Preview error.
    pub fn use_selected_bible_passage(
        &mut self,
        options: &BibleFormatOptions,
        add_to_service: bool,
        go_live: bool,
    ) -> Result<String, ContentError> {
        let after_item_id = self.selected_item_id.clone();
        let presentation_id = self.add_bible_passage_to_presentation(options)?;
        if add_to_service {
            self.add_selected_bible_to_service(after_item_id.as_deref())?;
        }
        if go_live {
            self.runtime.send_preview_to_program()?;
        }
        Ok(presentation_id)
    }

    // ---- Explicit Bible browser workflows --------------------------------

    fn parallel_content_for(
        &self,
        passage: &crate::bible::BiblePassage,
    ) -> Option<crate::bible::PassageContent> {
        if !self.bible_parallel_enabled {
            return None;
        }
        let parallel_id = self.bible_parallel_translation_id.as_deref()?;
        if parallel_id == passage.translation_id {
            return None;
        }
        self.bible
            .passage_content(&crate::bible::BiblePassage {
                translation_id: parallel_id.to_owned(),
                ..passage.clone()
            })
            .ok()
    }

    fn resolve_bible_passage(
        &self,
        book: &str,
        chapter: u16,
        start_verse: u16,
        end_verse: Option<u16>,
    ) -> Result<crate::bible::BiblePassage, ContentError> {
        let translation = self.bible.active_translation().ok_or_else(|| {
            ContentError::Empty("no Bible translation is installed".to_owned())
        })?;
        let target_book = translation
            .book(book)
            .ok_or_else(|| not_found(format!("Bible book {book}")))?;
        let target_chapter = target_book
            .chapters
            .iter()
            .find(|entry| entry.number == chapter)
            .ok_or_else(|| {
                not_found(format!("{} chapter {chapter}", target_book.name))
            })?;
        let first_verse = target_chapter
            .verses
            .first()
            .map(|verse| verse.number)
            .ok_or_else(|| invalid(format!("{} {chapter} has no verses", target_book.name)))?;
        let last_verse = target_chapter
            .verses
            .last()
            .map(|verse| verse.number)
            .unwrap_or(first_verse);
        let (start, end) = match end_verse {
            None => {
                let start = if start_verse <= 1 {
                    first_verse
                } else {
                    start_verse
                };
                (start, last_verse)
            }
            Some(end) => {
                let start = start_verse.max(1).min(end.max(1));
                (start, end)
            }
        };
        Ok(crate::bible::BiblePassage {
            translation_id: translation.id.clone(),
            book: target_book.name.clone(),
            chapter: target_chapter.number,
            start_verse: start,
            end_verse: end,
        })
    }

    fn bible_presentation_for_passage(
        &self,
        passage: &crate::bible::BiblePassage,
        options: &BibleFormatOptions,
        include_parallel: bool,
    ) -> Result<Presentation, ContentError> {
        let content = self.bible.passage_content(passage)?;
        let parallel = if include_parallel {
            self.parallel_content_for(passage)
        } else {
            None
        };
        let theme = self.active_theme();
        let style = self.resolved_slide_style(SlideSettingsScope::Bible);
        crate::bible::passage_content_to_presentation_with_style(
            &content,
            parallel.as_ref(),
            &theme,
            &style,
            options,
        )
    }

    fn display_bible_reference(
        &self,
        passage: &crate::bible::BiblePassage,
        whole_chapter: bool,
    ) -> String {
        let book_display = self
            .bible
            .active_translation()
            .map(|translation| {
                crate::bible_language::localized_book_name(
                    &passage.book,
                    &translation.id,
                    &translation.name,
                    &translation.abbreviation,
                )
            })
            .unwrap_or_else(|| passage.book.clone());
        if whole_chapter {
            format!("{book_display} {}", passage.chapter)
        } else if passage.start_verse == passage.end_verse {
            format!(
                "{book_display} {}:{}",
                passage.chapter, passage.start_verse
            )
        } else {
            format!(
                "{book_display} {}:{}-{}",
                passage.chapter, passage.start_verse, passage.end_verse
            )
        }
    }

    fn add_bible_passage_item(
        &mut self,
        passage: crate::bible::BiblePassage,
        presentation: &Presentation,
    ) -> Result<String, ContentError> {
        let content = self.bible.passage_content(&passage)?;
        let detail = format!(
            "{} · {}",
            content.translation_name, content.translation_abbreviation
        );
        let service_id = self.selected_service_id_required()?;
        let existing_id = self
            .services
            .iter()
            .find(|service| service.id == service_id)
            .and_then(|service| {
                service.items.iter().find_map(|item| match &item.source {
                    Some(ServiceItemSource::Bible { passage: existing })
                        if existing.book.eq_ignore_ascii_case(&passage.book)
                            && existing.chapter == passage.chapter
                            && existing.start_verse == passage.start_verse
                            && existing.end_verse == passage.end_verse =>
                    {
                        Some(item.id.clone())
                    }
                    _ => None,
                })
            });
        let item_id = if let Some(existing_id) = existing_id {
            let service = self
                .services
                .iter_mut()
                .find(|service| service.id == service_id)
                .expect("selected service exists");
            if let Some(item) = service.items.iter_mut().find(|item| item.id == existing_id) {
                item.title = passage.reference();
                item.detail = detail;
                item.source = Some(ServiceItemSource::Bible {
                    passage: passage.clone(),
                });
            }
            self.mark(RECORD_SERVICE, &service_id);
            self.selected_item_id = Some(existing_id.clone());
            self.mark_meta();
            existing_id
        } else {
            let item = ServiceItem::bible(passage, detail);
            self.add_service_item(item, None)?
        };
        let theme = self.active_theme();
        self.runtime.load_preview(presentation, &theme)?;
        self.mark_meta();
        Ok(item_id)
    }

    /// Add a whole chapter from the inline Bible browser to the current
    /// service, replacing an existing item for the same passage. Preview loads
    /// the generated slides without polluting the presentation library.
    ///
    /// # Errors
    ///
    /// Returns a selection, service, conversion or Preview error.
    pub fn add_bible_chapter_to_service(
        &mut self,
        book: &str,
        chapter: u16,
    ) -> Result<String, ContentError> {
        let passage = self.resolve_bible_passage(book, chapter, 1, None)?;
        let presentation = self.bible_presentation_for_passage(
            &passage,
            &BibleFormatOptions::default(),
            true,
        )?;
        self.add_bible_passage_item(passage, &presentation)
    }

    /// Add a single verse from the inline Bible browser to the current service.
    ///
    /// # Errors
    ///
    /// Returns a selection, service, conversion or Preview error.
    pub fn add_bible_verse_to_service(
        &mut self,
        book: &str,
        chapter: u16,
        verse: u16,
    ) -> Result<String, ContentError> {
        let passage = self.resolve_bible_passage(book, chapter, verse, Some(verse))?;
        let presentation = self.bible_presentation_for_passage(
            &passage,
            &BibleFormatOptions::default(),
            true,
        )?;
        self.add_bible_passage_item(passage, &presentation)
    }

    /// Create and open an editable presentation for an explicit Bible passage
    /// chosen in the inline browser. `end_verse` of `None` covers the whole
    /// chapter.
    ///
    /// # Errors
    ///
    /// Returns a selection, conversion, validation or Preview error.
    pub fn create_bible_presentation_for_passage(
        &mut self,
        book: &str,
        chapter: u16,
        start_verse: u16,
        end_verse: Option<u16>,
    ) -> Result<String, ContentError> {
        let passage = self.resolve_bible_passage(book, chapter, start_verse, end_verse)?;
        let whole_chapter = end_verse.is_none() && start_verse <= 1;
        let reference = self.display_bible_reference(&passage, whole_chapter);
        let mut presentation = self.bible_presentation_for_passage(
            &passage,
            &BibleFormatOptions::default(),
            true,
        )?;
        presentation.metadata.title = reference;
        presentation.touch();
        presentation.validate()?;
        let id = presentation.id.clone();
        self.presentations.push(presentation);
        self.mark(RECORD_PRESENTATION, &id);
        self.open_presentation(&id)?;
        Ok(id)
    }

    /// Preview a single Bible search hit in Preview without adding it to the
    /// presentation library or service plan, mirroring the original Bible
    /// tab's search result preview.
    ///
    /// # Errors
    ///
    /// Returns a selection, conversion or Preview error.
    pub fn preview_bible_verse(
        &mut self,
        book: &str,
        chapter: u16,
        verse: u16,
    ) -> Result<String, ContentError> {
        let passage = self.resolve_bible_passage(book, chapter, verse, Some(verse))?;
        let presentation = self.bible_presentation_for_passage(
            &passage,
            &BibleFormatOptions::default(),
            false,
        )?;
        let theme = self.active_theme();
        self.runtime.load_preview(&presentation, &theme)?;
        self.mark_meta();
        Ok(presentation.id)
    }

    /// Preview and immediately send a single Bible search hit to Program.
    ///
    /// # Errors
    ///
    /// Returns a selection, conversion or Preview/Program error.
    pub fn take_bible_verse_live(
        &mut self,
        book: &str,
        chapter: u16,
        verse: u16,
    ) -> Result<(), ContentError> {
        self.preview_bible_verse(book, chapter, verse)?;
        self.runtime.send_preview_to_program()
    }

    /// Append a Bible search hit to the active service item, or create a new
    /// Bible item when no item is active. Mirrors the original
    /// `Append to current item` search-result action.
    ///
    /// # Errors
    ///
    /// Returns a selection, service, conversion or validation error.
    pub fn append_bible_verse_to_active_item(
        &mut self,
        book: &str,
        chapter: u16,
        verse: u16,
    ) -> Result<String, ContentError> {
        let passage = self.resolve_bible_passage(book, chapter, verse, Some(verse))?;
        let verse_presentation = self.bible_presentation_for_passage(
            &passage,
            &BibleFormatOptions::default(),
            false,
        )?;
        let service_id = self.selected_service_id_required()?;
        let active_item = self.selected_item_id.as_deref().and_then(|item_id| {
            self.services
                .iter()
                .find(|service| service.id == service_id)
                .and_then(|service| {
                    service
                        .items
                        .iter()
                        .find(|item| item.id == item_id)
                        .cloned()
                })
        });
        let Some(active_item) = active_item else {
            return self.add_bible_verse_to_service(book, chapter, verse);
        };
        let verse_reference = verse_presentation.metadata.title.clone();
        let theme = self.active_theme();
        let appended_slides = verse_presentation.slides.clone();
        match active_item.source.clone() {
            Some(ServiceItemSource::Presentation { presentation_id }) => {
                let mut presentation = self
                    .presentations
                    .iter()
                    .find(|presentation| presentation.id == presentation_id)
                    .cloned()
                    .ok_or_else(|| not_found(format!("presentation {presentation_id}")))?;
                let new_title = format!("{} | {}", active_item.title, verse_reference);
                let mut last_slide_id = None;
                for mut slide in appended_slides {
                    slide.id = new_id("slide");
                    last_slide_id = Some(slide.id.clone());
                    presentation.slides.push(slide);
                }
                presentation.metadata.title = new_title.clone();
                presentation.touch();
                presentation.validate()?;
                if let Some(existing) = self
                    .presentations
                    .iter_mut()
                    .find(|existing| existing.id == presentation_id)
                {
                    *existing = presentation.clone();
                }
                self.mark(RECORD_PRESENTATION, &presentation_id);
                if let Some(service) = self
                    .services
                    .iter_mut()
                    .find(|service| service.id == service_id)
                {
                    if let Some(item) = service
                        .items
                        .iter_mut()
                        .find(|item| item.id == active_item.id)
                    {
                        item.title = new_title;
                    }
                }
                self.mark(RECORD_SERVICE, &service_id);
                self.runtime.load_preview(&presentation, &theme)?;
                if let Some(slide_id) = last_slide_id {
                    let _ = self.runtime.select_preview_slide(&slide_id);
                }
                self.mark_meta();
                Ok(active_item.id)
            }
            Some(ServiceItemSource::Bible {
                passage: existing_passage,
            }) => {
                let existing_presentation = self.bible_presentation_for_passage(
                    &existing_passage,
                    &BibleFormatOptions::default(),
                    false,
                )?;
                self.append_slides_to_service_item(
                    &active_item,
                    existing_presentation,
                    appended_slides,
                    &verse_reference,
                )
            }
            Some(ServiceItemSource::Song {
                song_id,
                arrangement_id,
            }) => {
                let song = self
                    .songs
                    .iter()
                    .find(|song| song.id == song_id)
                    .cloned()
                    .ok_or_else(|| not_found(format!("song {song_id}")))?;
                let style = self.resolved_slide_style(SlideSettingsScope::Songs);
                let existing_presentation = song.to_presentation_with_style(
                    &theme,
                    &style,
                    arrangement_id.as_deref(),
                )?;
                self.append_slides_to_service_item(
                    &active_item,
                    existing_presentation,
                    appended_slides,
                    &verse_reference,
                )
            }
            _ => {
                let existing_presentation = self.generated_item_presentation(&active_item)?;
                self.append_slides_to_service_item(
                    &active_item,
                    existing_presentation,
                    appended_slides,
                    &verse_reference,
                )
            }
        }
    }

    fn generated_item_presentation(&self, item: &ServiceItem) -> Result<Presentation, ContentError> {
        let theme = self.active_theme();
        let mut presentation = Presentation::new(item.title.clone());
        presentation.theme_id = theme.id.clone();
        presentation.metadata.subtitle = item.detail.clone();
        let mut slide = PresentationSlide::new(item.title.clone());
        slide.background = Background::Theme;
        slide.elements.push(Element::text(
            item.title.clone(),
            Bounds::new(160.0, 300.0, 1600.0, 300.0),
            theme.title_style(),
        ));
        if !item.detail.trim().is_empty() {
            slide.elements.push(Element::text(
                item.detail.clone(),
                Bounds::new(160.0, 640.0, 1600.0, 200.0),
                theme.body_style(),
            ));
        }
        slide.notes = item.notes.clone();
        presentation.slides = vec![slide];
        presentation.validate()?;
        Ok(presentation)
    }

    fn append_slides_to_service_item(
        &mut self,
        item: &ServiceItem,
        mut presentation: Presentation,
        appended_slides: Vec<PresentationSlide>,
        verse_reference: &str,
    ) -> Result<String, ContentError> {
        let service_id = self.selected_service_id_required()?;
        let theme = self.active_theme();
        let new_title = format!("{} | {}", item.title, verse_reference);
        let mut last_slide_id = None;
        for mut slide in appended_slides {
            slide.id = new_id("slide");
            last_slide_id = Some(slide.id.clone());
            presentation.slides.push(slide);
        }
        presentation.id = new_id("pres");
        presentation.metadata.title = new_title.clone();
        presentation.theme_id = theme.id.clone();
        presentation.touch();
        presentation.validate()?;
        let presentation_id = presentation.id.clone();
        self.presentations.push(presentation.clone());
        self.mark(RECORD_PRESENTATION, &presentation_id);
        if let Some(service) = self
            .services
            .iter_mut()
            .find(|service| service.id == service_id)
        {
            if let Some(service_item) = service.items.iter_mut().find(|candidate| candidate.id == item.id) {
                service_item.title = new_title;
                service_item.detail = "Combined presentation".to_owned();
                service_item.source = Some(ServiceItemSource::Presentation {
                    presentation_id: presentation_id.clone(),
                });
            }
        }
        self.mark(RECORD_SERVICE, &service_id);
        self.selected_item_id = Some(item.id.clone());
        self.runtime.load_preview(&presentation, &theme)?;
        if let Some(slide_id) = last_slide_id {
            let _ = self.runtime.select_preview_slide(&slide_id);
        }
        self.mark_meta();
        Ok(item.id.clone())
    }

    // ---- Services --------------------------------------------------------

    /// Parse a simple template scripture title such as
    /// `Scripture Comfort: Psalm 23:1-6` into a Bible passage.
    fn parse_template_reference(&self, title: &str) -> Option<crate::bible::BiblePassage> {
        let parts: Vec<&str> = title.split(':').collect();
        if parts.len() < 2 {
            return None;
        }
        let verse_range = parts.last()?.trim();
        let chapter_part = parts[parts.len() - 2].trim();
        let (book, chapter) = chapter_part.rsplit_once(' ')?;
        let chapter = chapter.trim().parse::<u16>().ok()?;
        let (start, end) = if let Some((start, end)) = verse_range.split_once('-') {
            (
                start.trim().parse::<u16>().ok()?,
                end.trim().parse::<u16>().ok()?,
            )
        } else if let Some((start, end)) = verse_range.split_once('–') {
            (
                start.trim().parse::<u16>().ok()?,
                end.trim().parse::<u16>().ok()?,
            )
        } else {
            let verse = verse_range.parse::<u16>().ok()?;
            (verse, verse)
        };
        let book = book.trim();
        let book = if book.eq_ignore_ascii_case("psalm") {
            "Psalms"
        } else {
            book
        };
        let passage = crate::bible::BiblePassage {
            translation_id: self.bible.active_translation_id.clone()?,
            book: book.to_owned(),
            chapter,
            start_verse: start,
            end_verse: end.max(start),
        };
        self.bible.passage_content(&passage).ok()?;
        Some(passage)
    }

    /// Link template items that have no explicit source to real library
    /// content so every generated template can be launched immediately.
    fn hydrate_template_sources(&self, service: &mut Service) {
        let mut song_index = 0usize;
        for item in &mut service.items {
            if item.source.is_some() {
                continue;
            }
            match item.kind {
                ServiceItemKind::Song => {
                    if let Some(song) = self.songs.get(song_index % self.songs.len().max(1)) {
                        song_index += 1;
                        item.title = song.title.clone();
                        item.source = Some(ServiceItemSource::Song {
                            song_id: song.id.clone(),
                            arrangement_id: None,
                        });
                        item.detail = format!("{} sections", song.sections.len());
                    }
                }
                ServiceItemKind::BiblePassage => {
                    let parsed = self.parse_template_reference(&item.title);
                    let generic_title = parsed.is_none();
                    let passage = parsed.or_else(|| self.bible.selected_passage());
                    if let Some(passage) = passage {
                        if generic_title {
                            item.title = passage.reference();
                        }
                        item.source = Some(ServiceItemSource::Bible { passage });
                        item.detail = "Installed translation".to_owned();
                    }
                }
                ServiceItemKind::Presentation => {
                    if let Some(presentation) = self.presentations.first() {
                        item.title = presentation.metadata.title.clone();
                        item.source = Some(ServiceItemSource::Presentation {
                            presentation_id: presentation.id.clone(),
                        });
                        item.detail = "Presentation slides".to_owned();
                    }
                }
                _ => {}
            }
        }
    }

    /// Create a service, optionally from a template, and select it.
    ///
    /// # Errors
    ///
    /// Returns a validation error for an empty title or an unknown template.
    pub fn create_service(
        &mut self,
        title: impl Into<String>,
        template_id: Option<&str>,
    ) -> Result<String, ContentError> {
        let title = title.into();
        if title.trim().is_empty() {
            return Err(invalid("service title must not be empty"));
        }
        let mut service = if let Some(template_id) = template_id {
            let template = self
                .service_templates
                .iter()
                .find(|template| template.id == template_id)
                .ok_or_else(|| not_found(format!("service template {template_id}")))?;
            template.instantiate(title)?
        } else {
            Service::new(title)
        };
        self.hydrate_template_sources(&mut service);
        service.validate()?;
        let id = service.id.clone();
        self.services.push(service);
        self.mark(RECORD_SERVICE, &id);
        self.selected_service_id = Some(id.clone());
        self.selected_item_id = None;
        self.mark_meta();
        Ok(id)
    }

    /// Delete a service and repair selection.
    ///
    /// # Errors
    ///
    /// Returns a not-found error.
    pub fn delete_service(&mut self, service_id: &str) -> Result<(), ContentError> {
        if !self.services.iter().any(|service| service.id == service_id) {
            return Err(not_found(format!("service {service_id}")));
        }
        self.services.retain(|service| service.id != service_id);
        self.mark_deleted(RECORD_SERVICE, service_id);
        if self.selected_service_id.as_deref() == Some(service_id) {
            self.selected_service_id = self.services.first().map(|service| service.id.clone());
            self.selected_item_id = self
                .services
                .first()
                .and_then(|service| service.items.first())
                .map(|item| item.id.clone());
        }
        self.mark_meta();
        Ok(())
    }

    /// Duplicate a service with fresh item identifiers and select the copy.
    ///
    /// # Errors
    ///
    /// Returns a not-found or validation error.
    pub fn duplicate_service(&mut self, service_id: &str) -> Result<String, ContentError> {
        let source = self
            .services
            .iter()
            .find(|service| service.id == service_id)
            .cloned()
            .ok_or_else(|| not_found(format!("service {service_id}")))?;
        let mut copy = source;
        copy.id = new_id("service");
        copy.title = format!("{} copy", copy.title);
        copy.template_id = None;
        for item in &mut copy.items {
            item.id = new_id("svcitem");
        }
        copy.updated_at = now_utc();
        copy.validate()?;
        let id = copy.id.clone();
        self.services.push(copy);
        self.mark(RECORD_SERVICE, &id);
        self.selected_service_id = Some(id.clone());
        self.selected_item_id = self
            .services
            .iter()
            .find(|service| service.id == id)
            .and_then(|service| service.items.first())
            .map(|item| item.id.clone());
        self.mark_meta();
        Ok(id)
    }

    /// Replace the selected service's items with a template's items. The
    /// service id, title, schedule and notes are kept.
    ///
    /// # Errors
    ///
    /// Returns a not-found, validation or selection error.
    pub fn apply_service_template(&mut self, template_id: &str) -> Result<(), ContentError> {
        let template = self
            .service_templates
            .iter()
            .find(|template| template.id == template_id)
            .cloned()
            .ok_or_else(|| not_found(format!("service template {template_id}")))?;
        let service_id = self.selected_service_id_required()?;
        let title = self
            .services
            .iter()
            .find(|service| service.id == service_id)
            .map(|service| service.title.clone())
            .ok_or_else(|| not_found(format!("service {service_id}")))?;
        let mut replacement = template.instantiate(title)?;
        replacement.id = service_id.clone();
        replacement.template_id = Some(template.id.clone());
        self.hydrate_template_sources(&mut replacement);
        replacement.validate()?;
        let first_item = replacement.items.first().map(|item| item.id.clone());
        let service = self
            .services
            .iter_mut()
            .find(|service| service.id == service_id)
            .ok_or_else(|| not_found(format!("service {service_id}")))?;
        service.items = replacement.items;
        service.template_id = replacement.template_id;
        service.updated_at = now_utc();
        self.selected_item_id = first_item;
        self.mark(RECORD_SERVICE, &service_id);
        self.mark_meta();
        Ok(())
    }

    /// Remove every item from the selected service while preserving the
    /// service itself and its notes.
    ///
    /// # Errors
    ///
    /// Returns a selection error.
    pub fn clear_service_items(&mut self) -> Result<usize, ContentError> {
        let service_id = self.selected_service_id_required()?;
        let service = self
            .services
            .iter_mut()
            .find(|service| service.id == service_id)
            .ok_or_else(|| not_found(format!("service {service_id}")))?;
        let removed = service.items.len();
        service.items.clear();
        service.updated_at = now_utc();
        self.selected_item_id = None;
        self.mark(RECORD_SERVICE, &service_id);
        self.mark_meta();
        Ok(removed)
    }

    /// Update the operator-editable fields of a service item without touching
    /// its linked library source. Used by the item editor / rename workflow.
    ///
    /// # Errors
    ///
    /// Returns a validation, not-found or selection error.
    pub fn update_service_item_fields(
        &mut self,
        item_id: &str,
        title: impl Into<String>,
        detail: impl Into<String>,
        duration_minutes: u16,
        cue: impl Into<String>,
        notes: impl Into<String>,
    ) -> Result<(), ContentError> {
        let title = title.into();
        if title.trim().is_empty() {
            return Err(invalid("service item title must not be empty"));
        }
        if duration_minutes > 1_440 {
            return Err(invalid(
                "service item duration must not exceed 1440 minutes",
            ));
        }
        let service_id = self.selected_service_id_required()?;
        let service = self
            .services
            .iter_mut()
            .find(|service| service.id == service_id)
            .ok_or_else(|| not_found(format!("service {service_id}")))?;
        let item = service
            .items
            .iter_mut()
            .find(|item| item.id == item_id)
            .ok_or_else(|| not_found(format!("service item {item_id}")))?;
        item.title = title.trim().to_owned();
        item.detail = detail.into();
        item.duration_minutes = duration_minutes;
        item.cue = cue.into();
        item.notes = notes.into();
        service.updated_at = now_utc();
        self.selected_item_id = Some(item_id.to_owned());
        self.mark(RECORD_SERVICE, &service_id);
        self.mark_meta();
        Ok(())
    }

    /// Duplicate one item in the selected service, inserting it immediately
    /// after the original, and select the copy.
    ///
    /// # Errors
    ///
    /// Returns a not-found, validation or selection error.
    pub fn duplicate_service_item(&mut self, item_id: &str) -> Result<String, ContentError> {
        let service_id = self.selected_service_id_required()?;
        let service = self
            .services
            .iter()
            .find(|service| service.id == service_id)
            .ok_or_else(|| not_found(format!("service {service_id}")))?;
        let original = service
            .items
            .iter()
            .find(|item| item.id == item_id)
            .cloned()
            .ok_or_else(|| not_found(format!("service item {item_id}")))?;
        let after = item_id.to_owned();
        let mut copy = original;
        copy.id = new_id("svcitem");
        copy.title = format!("{} copy", copy.title);
        if let Some(ServiceItemSource::Bible { .. }) = &copy.source {
            // The passage itself can be shared; the item id is fresh.
        }
        copy.validate()?;
        let id = copy.id.clone();
        let service = self
            .services
            .iter_mut()
            .find(|service| service.id == service_id)
            .ok_or_else(|| not_found(format!("service {service_id}")))?;
        service.insert_item(copy, Some(&after));
        self.selected_item_id = Some(id.clone());
        self.mark(RECORD_SERVICE, &service_id);
        self.mark_meta();
        Ok(id)
    }

    /// Select a service.
    ///
    /// # Errors
    ///
    /// Returns a not-found error.
    pub fn select_service(&mut self, service_id: &str) -> Result<(), ContentError> {
        if !self.services.iter().any(|service| service.id == service_id) {
            return Err(not_found(format!("service {service_id}")));
        }
        self.selected_service_id = Some(service_id.to_owned());
        self.selected_item_id = None;
        self.mark_meta();
        Ok(())
    }

    fn selected_service_id_required(&self) -> Result<String, ContentError> {
        self.selected_service_id
            .clone()
            .ok_or_else(|| ContentError::Empty("no service is selected".to_owned()))
    }

    /// Select a service item.
    ///
    /// # Errors
    ///
    /// Returns a not-found error or empty selection.
    pub fn select_service_item(&mut self, item_id: &str) -> Result<(), ContentError> {
        let service_id = self.selected_service_id_required()?;
        let service = self
            .services
            .iter()
            .find(|service| service.id == service_id)
            .ok_or_else(|| not_found(format!("service {service_id}")))?;
        if !service.items.iter().any(|item| item.id == item_id) {
            return Err(not_found(format!("service item {item_id}")));
        }
        self.selected_item_id = Some(item_id.to_owned());
        self.mark_meta();
        Ok(())
    }

    /// Add an item to the selected service.
    ///
    /// # Errors
    ///
    /// Returns a validation, selection or conflict error.
    pub fn add_service_item(
        &mut self,
        item: ServiceItem,
        after_item_id: Option<&str>,
    ) -> Result<String, ContentError> {
        item.validate()?;
        let service_id = self.selected_service_id_required()?;
        let service = self
            .services
            .iter_mut()
            .find(|service| service.id == service_id)
            .ok_or_else(|| not_found(format!("service {service_id}")))?;
        if service.items.iter().any(|existing| existing.id == item.id) {
            return Err(ContentError::Conflict(format!(
                "service already contains item {}",
                item.id
            )));
        }
        let id = item.id.clone();
        service.insert_item(item, after_item_id);
        self.mark(RECORD_SERVICE, &service_id);
        self.selected_item_id = Some(id.clone());
        self.mark_meta();
        Ok(id)
    }

    /// Add a song reference item to the selected service.
    ///
    /// # Errors
    ///
    /// Returns a not-found or validation error.
    pub fn add_song_to_service(
        &mut self,
        song_id: &str,
        arrangement_id: Option<String>,
        after_item_id: Option<&str>,
    ) -> Result<String, ContentError> {
        let song = self
            .songs
            .iter()
            .find(|song| song.id == song_id)
            .cloned()
            .ok_or_else(|| not_found(format!("song {song_id}")))?;
        if let Some(arrangement_id) = &arrangement_id
            && !song
                .arrangements
                .iter()
                .any(|arrangement| &arrangement.id == arrangement_id)
        {
            return Err(not_found(format!("arrangement {arrangement_id}")));
        }
        self.add_service_item(
            ServiceItem::song(song.id, song.title, arrangement_id),
            after_item_id,
        )
    }

    /// Add the currently selected Bible passage to the selected service.
    ///
    /// # Errors
    ///
    /// Returns an empty selection or validation error.
    pub fn add_selected_bible_to_service(
        &mut self,
        after_item_id: Option<&str>,
    ) -> Result<String, ContentError> {
        let content = self.bible.selected_content()?;
        let item = ServiceItem::bible(
            content.passage,
            format!(
                "{} · {}",
                content.translation_name, content.translation_abbreviation
            ),
        );
        self.add_service_item(item, after_item_id)
    }

    /// Add a presentation reference item to the selected service.
    ///
    /// # Errors
    ///
    /// Returns a not-found or validation error.
    pub fn add_presentation_to_service(
        &mut self,
        presentation_id: &str,
        after_item_id: Option<&str>,
    ) -> Result<String, ContentError> {
        let title = self
            .presentations
            .iter()
            .find(|presentation| presentation.id == presentation_id)
            .map(|presentation| presentation.metadata.title.clone())
            .ok_or_else(|| not_found(format!("presentation {presentation_id}")))?;
        self.add_service_item(
            ServiceItem::presentation(presentation_id, title),
            after_item_id,
        )
    }

    /// Remove an item from the selected service.
    ///
    /// # Errors
    ///
    /// Returns a not-found or empty selection error.
    pub fn remove_service_item(&mut self, item_id: &str) -> Result<(), ContentError> {
        let service_id = self.selected_service_id_required()?;
        let service = self
            .services
            .iter_mut()
            .find(|service| service.id == service_id)
            .ok_or_else(|| not_found(format!("service {service_id}")))?;
        service.remove_item(item_id)?;
        if self.selected_item_id.as_deref() == Some(item_id) {
            self.selected_item_id = service.items.first().map(|item| item.id.clone());
        }
        self.mark(RECORD_SERVICE, &service_id);
        self.mark_meta();
        Ok(())
    }

    /// Move an item inside the selected service.
    ///
    /// # Errors
    ///
    /// Returns a not-found error.
    pub fn move_service_item(
        &mut self,
        item_id: &str,
        new_index: usize,
    ) -> Result<(), ContentError> {
        let service_id = self.selected_service_id_required()?;
        let service = self
            .services
            .iter_mut()
            .find(|service| service.id == service_id)
            .ok_or_else(|| not_found(format!("service {service_id}")))?;
        service.move_item(item_id, new_index)?;
        self.mark(RECORD_SERVICE, &service_id);
        Ok(())
    }

    /// Replace the selected service's item order.
    ///
    /// # Errors
    ///
    /// Returns an invalid-order, not-found or selection error.
    pub fn reorder_service_items(&mut self, order: &[String]) -> Result<(), ContentError> {
        let service_id = self.selected_service_id_required()?;
        let service = self
            .services
            .iter_mut()
            .find(|service| service.id == service_id)
            .ok_or_else(|| not_found(format!("service {service_id}")))?;
        service.reorder_items(order)?;
        self.mark(RECORD_SERVICE, &service_id);
        Ok(())
    }

    /// Update one item of the selected service.
    ///
    /// # Errors
    ///
    /// Returns an invalid, not-found or selection error.
    pub fn update_service_item(&mut self, item: ServiceItem) -> Result<(), ContentError> {
        let service_id = self.selected_service_id_required()?;
        let service = self
            .services
            .iter_mut()
            .find(|service| service.id == service_id)
            .ok_or_else(|| not_found(format!("service {service_id}")))?;
        service.update_item(item)?;
        self.mark(RECORD_SERVICE, &service_id);
        Ok(())
    }

    /// Set service-level notes.
    ///
    /// # Errors
    ///
    /// Returns a selection error.
    pub fn set_service_notes(&mut self, notes: impl Into<String>) -> Result<(), ContentError> {
        let service_id = self.selected_service_id_required()?;
        let notes = notes.into();
        let service = self
            .services
            .iter_mut()
            .find(|service| service.id == service_id)
            .ok_or_else(|| not_found(format!("service {service_id}")))?;
        service.set_notes(notes);
        self.mark(RECORD_SERVICE, &service_id);
        Ok(())
    }

    /// Rename the selected service and optionally set its schedule label.
    ///
    /// # Errors
    ///
    /// Returns a validation or selection error.
    pub fn update_service_meta(
        &mut self,
        title: String,
        scheduled_for: Option<String>,
    ) -> Result<(), ContentError> {
        if title.trim().is_empty() {
            return Err(invalid("service title must not be empty"));
        }
        let service_id = self.selected_service_id_required()?;
        let service = self
            .services
            .iter_mut()
            .find(|service| service.id == service_id)
            .ok_or_else(|| not_found(format!("service {service_id}")))?;
        service.title = title;
        service.scheduled_for = scheduled_for;
        service.updated_at = now_utc();
        self.mark(RECORD_SERVICE, &service_id);
        Ok(())
    }

    /// Add a custom service template.
    ///
    /// # Errors
    ///
    /// Returns a conflict or validation error.
    pub fn add_service_template(&mut self, template: ServiceTemplate) -> Result<(), ContentError> {
        template.validate()?;
        if self
            .service_templates
            .iter()
            .any(|existing| existing.id == template.id)
        {
            return Err(ContentError::Conflict(format!(
                "service template {} already exists",
                template.id
            )));
        }
        let id = template.id.clone();
        self.service_templates.push(template);
        self.mark(RECORD_SERVICE_TEMPLATE, &id);
        Ok(())
    }

    /// Launches the selected (or supplied) service item into Preview and the
    /// editor, generating a presentation when the item's source requires it.
    ///
    /// # Errors
    ///
    /// Returns a not-found, empty selection, conversion or generation error.
    pub fn launch_service_item(
        &mut self,
        item_id: Option<&str>,
    ) -> Result<LaunchOutcome, ContentError> {
        let service_id = self.selected_service_id_required()?;
        let service = self
            .services
            .iter()
            .find(|service| service.id == service_id)
            .ok_or_else(|| not_found(format!("service {service_id}")))?;
        let item_id = match item_id {
            Some(id) => id.to_owned(),
            None => self
                .selected_item_id
                .clone()
                .ok_or_else(|| ContentError::Empty("no service item is selected".to_owned()))?,
        };
        let item = service
            .items
            .iter()
            .find(|item| item.id == item_id)
            .cloned()
            .ok_or_else(|| not_found(format!("service item {item_id}")))?;
        self.selected_item_id = Some(item_id);
        self.mark_meta();
        self.launch_item(&item)
    }

    fn launch_item(&mut self, item: &ServiceItem) -> Result<LaunchOutcome, ContentError> {
        let outcome = match &item.source {
            Some(ServiceItemSource::Presentation { presentation_id }) => {
                self.open_presentation(presentation_id)?;
                LaunchOutcome {
                    item_id: item.id.clone(),
                    kind: item.kind,
                    presentation_id: Some(presentation_id.clone()),
                    generated: false,
                    media_path: None,
                    detail: format!("Opened presentation for {:?}", item.title),
                }
            }
            Some(ServiceItemSource::Song {
                song_id,
                arrangement_id,
            }) => {
                let presentation_id =
                    self.convert_song_to_presentation(song_id, arrangement_id.as_deref())?;
                LaunchOutcome {
                    item_id: item.id.clone(),
                    kind: item.kind,
                    presentation_id: Some(presentation_id),
                    generated: true,
                    media_path: None,
                    detail: format!("Generated slides for {:?}", item.title),
                }
            }
            Some(ServiceItemSource::Bible { passage }) => {
                let content = self.bible.passage_content(passage)?;
                let parallel = if self.bible_parallel_enabled
                    && self.bible.active_translation_id.as_deref()
                        == Some(passage.translation_id.as_str())
                {
                    self.bible_parallel_translation_id
                        .as_deref()
                        .and_then(|parallel_id| {
                            self.bible
                                .passage_content(&crate::bible::BiblePassage {
                                    translation_id: parallel_id.to_owned(),
                                    ..passage.clone()
                                })
                                .ok()
                        })
                } else {
                    None
                };
                let theme = self.active_theme();
                let style = self.resolved_slide_style(SlideSettingsScope::Bible);
                let presentation = crate::bible::passage_content_to_presentation_with_style(
                    &content,
                    parallel.as_ref(),
                    &theme,
                    &style,
                    &BibleFormatOptions::default(),
                )?;
                let id = presentation.id.clone();
                self.presentations.push(presentation);
                self.mark(RECORD_PRESENTATION, &id);
                self.open_presentation(&id)?;
                LaunchOutcome {
                    item_id: item.id.clone(),
                    kind: item.kind,
                    presentation_id: Some(id),
                    generated: true,
                    media_path: None,
                    detail: format!("Generated slides for {}", content.reference_label()),
                }
            }
            Some(ServiceItemSource::Generate { .. }) => {
                let id = self.add_generated_presentation(&item.title, &item.detail, &item.notes)?;
                LaunchOutcome {
                    item_id: item.id.clone(),
                    kind: item.kind,
                    presentation_id: Some(id),
                    generated: true,
                    media_path: None,
                    detail: format!("Generated a title slide for {:?}", item.title),
                }
            }
            Some(ServiceItemSource::Media { path }) => {
                let id = self.create_media_item_presentation(&item.title, path, &item.notes)?;
                LaunchOutcome {
                    item_id: item.id.clone(),
                    kind: item.kind,
                    presentation_id: Some(id),
                    generated: true,
                    media_path: Some(path.clone()),
                    detail: format!("Created a media slide referencing {path}"),
                }
            }
            None => {
                let source = match item.kind {
                    ServiceItemKind::Song => "Song source is not linked to a library song",
                    ServiceItemKind::BiblePassage => "Bible item is not linked to a passage",
                    ServiceItemKind::Presentation => "Presentation item is not linked",
                    _ => "",
                };
                if item.kind == ServiceItemKind::Song
                    || item.kind == ServiceItemKind::BiblePassage
                    || item.kind == ServiceItemKind::Presentation
                {
                    return Err(ContentError::Empty(source.to_owned()));
                }
                let id = self.add_generated_presentation(&item.title, &item.detail, &item.notes)?;
                LaunchOutcome {
                    item_id: item.id.clone(),
                    kind: item.kind,
                    presentation_id: Some(id),
                    generated: true,
                    media_path: None,
                    detail: format!("Generated a slide for {:?}", item.title),
                }
            }
        };
        self.runtime.set_preview_item_background(item.background.clone());
        self.last_launch = Some(outcome.clone());
        Ok(outcome)
    }

    fn create_media_item_presentation(
        &mut self,
        title: &str,
        path: &str,
        notes: &str,
    ) -> Result<String, ContentError> {
        let theme = self
            .themes
            .first()
            .cloned()
            .unwrap_or_else(|| builtin_themes()[0].clone());
        let mut presentation = Presentation::new(title);
        presentation.theme_id = theme.id.clone();
        let mut slide = PresentationSlide::new(title.to_owned());
        let media = MediaBackground::from_source(
            path.to_owned(),
            Some(crate::media::infer_media_kind(path)),
        );
        slide.background = Background::Image {
            source: path.to_owned(),
            fit: ImageFit::Cover,
            overlay: None,
        };
        slide.background_media = Some(media);
        slide.notes = notes.to_owned();
        presentation.slides = vec![slide];
        presentation.validate()?;
        let id = presentation.id.clone();
        self.presentations.push(presentation);
        self.mark(RECORD_PRESENTATION, &id);
        self.open_presentation(&id)?;
        Ok(id)
    }

    // ---- Media library and service backgrounds --------------------------

    fn selected_service_item(&self) -> Option<&ServiceItem> {
        let service_id = self.selected_service_id.as_deref()?;
        let item_id = self.selected_item_id.as_deref()?;
        self.services
            .iter()
            .find(|service| service.id == service_id)?
            .items
            .iter()
            .find(|item| item.id == item_id)
    }

    fn refresh_runtime_preview_from_library(&self) -> Option<Presentation> {
        let id = self.runtime.preview_state().presentation_id.as_deref()?;
        self.presentations
            .iter()
            .find(|presentation| presentation.id == id)
            .cloned()
    }

    fn selected_item_background_matching_preview(&self) -> Option<MediaBackground> {
        let preview_id = self.runtime.preview_state().presentation_id.as_deref()?;
        let item = self.selected_service_item()?;
        let matches = matches!(
            &item.source,
            Some(ServiceItemSource::Presentation { presentation_id })
                if presentation_id == preview_id
        );
        matches.then(|| item.background.clone()).flatten()
    }

    /// All operator media-library assets.
    #[must_use]
    pub fn media_assets(&self) -> &[MediaAsset] {
        &self.media_assets
    }

    /// Add or update one media-library asset.
    ///
    /// # Errors
    ///
    /// Returns a validation error for an invalid identifier, name or source.
    pub fn install_media_asset(&mut self, asset: MediaAsset) -> Result<String, ContentError> {
        asset.validate()?;
        let id = asset.id.clone();
        if let Some(existing) = self.media_assets.iter_mut().find(|entry| entry.id == id) {
            *existing = asset;
        } else {
            self.media_assets.insert(0, asset);
        }
        self.mark(RECORD_MEDIA_ASSET, &id);
        self.mark_meta();
        Ok(id)
    }

    /// Delete one media-library asset and clear background layers pointing at it.
    ///
    /// # Errors
    ///
    /// Returns a not-found error when the asset does not exist.
    pub fn delete_media_asset(&mut self, id: &str) -> Result<(), ContentError> {
        let index = self
            .media_assets
            .iter()
            .position(|asset| asset.id == id)
            .ok_or_else(|| not_found(format!("media asset {id}")))?;
        let asset = self.media_assets.remove(index);
        self.mark_deleted(RECORD_MEDIA_ASSET, id);
        let source = asset.source.clone();
        if self
            .runtime
            .global_background()
            .is_some_and(|layer| layer.source == source)
        {
            self.runtime.set_global_background(None);
        }
        if self
            .runtime
            .preview_item_background()
            .is_some_and(|layer| layer.source == source)
        {
            self.runtime.set_preview_item_background(None);
        }
        if self
            .runtime
            .program_item_background()
            .is_some_and(|layer| layer.source == source)
        {
            self.runtime.set_program_item_background(None);
        }
        if self
            .runtime
            .preview_media()
            .is_some_and(|preview| preview.id == id || preview.source == source)
        {
            self.runtime.set_preview_media(None);
        }
        let mut changed_services = Vec::new();
        for service in &mut self.services {
            let mut changed = false;
            for item in &mut service.items {
                if item
                    .background
                    .as_ref()
                    .is_some_and(|layer| layer.source == source || layer.asset_id.as_deref() == Some(id))
                {
                    item.background = None;
                    changed = true;
                }
            }
            if changed {
                changed_services.push(service.id.clone());
            }
        }
        for service_id in changed_services {
            self.mark(RECORD_SERVICE, &service_id);
        }
        self.mark_meta();
        Ok(())
    }

    /// Apply or clear the service-wide background layer. Applying a layer
    /// clears item and decorative slide backgrounds (matching the original app's
    /// "Every slide" scope) while leaving textless foreground media untouched.
    ///
    /// # Errors
    ///
    /// Returns a validation error for an empty source.
    pub fn set_global_background(
        &mut self,
        background: Option<MediaBackground>,
    ) -> Result<(), ContentError> {
        if let Some(layer) = &background {
            layer.validate()?;
        }
        let mut changed_services = Vec::new();
        for service in &mut self.services {
            let mut changed = false;
            for item in &mut service.items {
                if item.background.take().is_some() {
                    changed = true;
                }
            }
            if changed {
                changed_services.push(service.id.clone());
            }
        }
        for service_id in changed_services {
            self.mark(RECORD_SERVICE, &service_id);
        }
        let mut changed_presentations = Vec::new();
        for presentation in &mut self.presentations {
            let mut changed = false;
            for slide in &mut presentation.slides {
                if slide_is_pure_media(slide) {
                    continue;
                }
                if !matches!(slide.background, Background::Theme)
                    || slide.background_media.is_some()
                {
                    slide.background = Background::Theme;
                    slide.background_media = None;
                    changed = true;
                }
            }
            if changed {
                changed_presentations.push(presentation.id.clone());
            }
        }
        for presentation_id in changed_presentations {
            self.mark(RECORD_PRESENTATION, &presentation_id);
        }
        self.runtime.set_global_background(background);
        self.runtime.set_preview_item_background(None);
        self.runtime.set_preview_media(None);
        self.runtime.clear_program_service_backgrounds();
        if let Some(preview) = self.refresh_runtime_preview_from_library() {
            let theme = self.theme_for_presentation(Some(&preview));
            let _ = self.runtime.refresh_preview(&preview, &theme);
        }
        self.mark_meta();
        Ok(())
    }

    /// Apply or clear the item-level background for the selected service item.
    ///
    /// # Errors
    ///
    /// Returns a validation or selection error.
    pub fn set_item_background(
        &mut self,
        item_id: Option<&str>,
        background: Option<MediaBackground>,
    ) -> Result<(), ContentError> {
        if let Some(layer) = &background {
            layer.validate()?;
        }
        let service_id = self.selected_service_id_required()?;
        let target_id = item_id
            .map(str::to_owned)
            .or_else(|| self.selected_item_id.clone())
            .ok_or_else(|| ContentError::Empty("no service item is selected".to_owned()))?;
        let preview_presentation_id = self.runtime.preview_state().presentation_id.clone();
        let mut linked_presentation_id = None;
        let mut changed = false;
        {
            let service = self
                .services
                .iter_mut()
                .find(|service| service.id == service_id)
                .ok_or_else(|| not_found(format!("service {service_id}")))?;
            let item = service
                .items
                .iter_mut()
                .find(|item| item.id == target_id)
                .ok_or_else(|| not_found(format!("service item {target_id}")))?;
            if let Some(ServiceItemSource::Presentation { presentation_id }) = &item.source {
                linked_presentation_id = Some(presentation_id.clone());
            }
            if item.background != background {
                item.background = background.clone();
                service.updated_at = now_utc();
                changed = true;
            }
        }
        if changed {
            self.mark(RECORD_SERVICE, &service_id);
        }
        if linked_presentation_id.is_none()
            && self.selected_item_id.as_deref() == Some(target_id.as_str())
        {
            linked_presentation_id = preview_presentation_id.clone();
        }
        if let Some(presentation_id) = linked_presentation_id {
            let mut presentation_changed = false;
            if let Some(presentation) = self
                .presentations
                .iter_mut()
                .find(|presentation| presentation.id == presentation_id)
            {
                for slide in &mut presentation.slides {
                    if slide_is_pure_media(slide) {
                        continue;
                    }
                    if !matches!(slide.background, Background::Theme)
                        || slide.background_media.is_some()
                    {
                        slide.background = Background::Theme;
                        slide.background_media = None;
                        presentation_changed = true;
                    }
                }
            }
            if presentation_changed {
                self.mark(RECORD_PRESENTATION, &presentation_id);
                if preview_presentation_id.as_deref() == Some(presentation_id.as_str())
                    && let Some(preview) = self
                        .presentations
                        .iter()
                        .find(|presentation| presentation.id == presentation_id)
                        .cloned()
                {
                    let theme = self.theme_for_presentation(Some(&preview));
                    let _ = self.runtime.refresh_preview(&preview, &theme);
                }
            }
            if self
                .runtime
                .program_state()
                .presentation_id
                .as_deref()
                == Some(presentation_id.as_str())
            {
                self.runtime.clear_program_service_backgrounds();
            }
        }
        if self.selected_item_id.as_deref() == Some(target_id.as_str()) {
            self.runtime.set_preview_item_background(background.clone());
            if self
                .runtime
                .program_state()
                .presentation_id
                .as_deref()
                .is_some_and(|program_id| preview_presentation_id.as_deref() == Some(program_id))
            {
                self.runtime.set_program_item_background(background);
            }
        }
        self.mark_meta();
        Ok(())
    }

    /// Apply or clear a media background on one slide (selected Preview slide
    /// when `slide_id` is omitted).
    ///
    /// # Errors
    ///
    /// Returns a validation or selection error.
    pub fn set_slide_media_background(
        &mut self,
        slide_id: Option<&str>,
        background: Option<MediaBackground>,
    ) -> Result<(), ContentError> {
        if let Some(layer) = &background {
            layer.validate()?;
        }
        let preview_presentation_id = self.runtime.preview_state().presentation_id.clone();
        let target_slide_id = slide_id
            .map(str::to_owned)
            .or_else(|| self.runtime.preview_state().slide_id.clone())
            .ok_or_else(|| ContentError::Empty("no slide is selected".to_owned()))?;
        let presentation_index = preview_presentation_id
            .as_deref()
            .and_then(|id| {
                self.presentations.iter().position(|presentation| {
                    presentation.id == id && presentation.slide(&target_slide_id).is_some()
                })
            })
            .or_else(|| {
                self.presentations
                    .iter()
                    .position(|presentation| presentation.slide(&target_slide_id).is_some())
            })
            .ok_or_else(|| not_found(format!("slide {target_slide_id}")))?;
        let (next_background, next_media) = match &background {
            Some(layer) => (
                Background::Image {
                    source: layer.source.clone(),
                    fit: ImageFit::Cover,
                    overlay: None,
                },
                Some(layer.clone()),
            ),
            None => (Background::Theme, None),
        };
        {
            let presentation = &mut self.presentations[presentation_index];
            let slide = presentation
                .slide_mut(&target_slide_id)
                .ok_or_else(|| not_found(format!("slide {target_slide_id}")))?;
            slide.background = next_background.clone();
            slide.background_media = next_media.clone();
            presentation.touch();
        }
        let presentation_id = self.presentations[presentation_index].id.clone();
        let updated = self.presentations[presentation_index].clone();
        self.mark(RECORD_PRESENTATION, &presentation_id);
        if preview_presentation_id.as_deref() == Some(presentation_id.as_str()) {
            let theme = self.theme_for_presentation(Some(&updated));
            self.runtime.refresh_preview(&updated, &theme)?;
        }
        if self
            .runtime
            .program_state()
            .presentation_id
            .as_deref()
            == Some(presentation_id.as_str())
        {
            self.runtime.update_program_slide_background(
                &presentation_id,
                &target_slide_id,
                next_background,
                next_media,
            );
        }
        self.mark_meta();
        Ok(())
    }

    /// Clear global, item and decorative slide backgrounds across the service.
    pub fn clear_all_backgrounds(&mut self) {
        self.runtime.set_global_background(None);
        self.runtime.set_preview_item_background(None);
        self.runtime.set_program_item_background(None);
        self.runtime.set_preview_media(None);
        let mut changed_services = Vec::new();
        for service in &mut self.services {
            let mut changed = false;
            for item in &mut service.items {
                if item.background.take().is_some() {
                    changed = true;
                }
            }
            if changed {
                changed_services.push(service.id.clone());
            }
        }
        for service_id in changed_services {
            self.mark(RECORD_SERVICE, &service_id);
        }
        let mut changed_presentations = Vec::new();
        for presentation in &mut self.presentations {
            let mut changed = false;
            for slide in &mut presentation.slides {
                if slide_is_pure_media(slide) {
                    continue;
                }
                if !matches!(slide.background, Background::Theme)
                    || slide.background_media.is_some()
                {
                    slide.background = Background::Theme;
                    slide.background_media = None;
                    changed = true;
                }
            }
            if changed {
                changed_presentations.push(presentation.id.clone());
            }
        }
        for presentation_id in changed_presentations {
            self.mark(RECORD_PRESENTATION, &presentation_id);
        }
        self.runtime.clear_program_service_backgrounds();
        if let Some(preview) = self.refresh_runtime_preview_from_library() {
            let theme = self.theme_for_presentation(Some(&preview));
            let _ = self.runtime.refresh_preview(&preview, &theme);
        }
        self.mark_meta();
    }

    /// Show or clear a media asset in Preview without taking it on air.
    ///
    /// # Errors
    ///
    /// Returns a not-found error for an unknown asset id.
    pub fn preview_media_asset(
        &mut self,
        asset_id: Option<&str>,
    ) -> Result<(), ContentError> {
        match asset_id {
            Some(id) => {
                let asset = self
                    .media_assets
                    .iter()
                    .find(|asset| asset.id == id)
                    .cloned()
                    .ok_or_else(|| not_found(format!("media asset {id}")))?;
                self.runtime.set_preview_media(Some(asset));
            }
            None => self.runtime.set_preview_media(None),
        }
        self.mark_meta();
        Ok(())
    }

    /// Add a media asset to the service as a textless foreground media slide.
    /// Optionally sends it live immediately (Present now).
    ///
    /// # Errors
    ///
    /// Returns a not-found, selection or validation error.
    pub fn add_media_asset_to_service(
        &mut self,
        asset_id: &str,
        after_item_id: Option<&str>,
        go_live: bool,
    ) -> Result<String, ContentError> {
        let asset = self
            .media_assets
            .iter()
            .find(|asset| asset.id == asset_id)
            .cloned()
            .ok_or_else(|| not_found(format!("media asset {asset_id}")))?;
        let _ = self.selected_service_id_required()?;
        let theme_id = self.active_theme().id;
        let mut presentation = Presentation::new(asset.name.clone());
        presentation.theme_id = theme_id;
        presentation.metadata.subtitle = asset.kind.label().to_owned();
        presentation.metadata.description = format!("Media asset {}", asset.source);
        presentation.metadata.tags = vec!["generated:media".to_owned(), "media".to_owned()];
        presentation.slides.clear();
        let mut slide = PresentationSlide::new(asset.name.clone());
        slide.background = Background::Image {
            source: asset.source.clone(),
            fit: ImageFit::Cover,
            overlay: None,
        };
        slide.background_media = Some(MediaBackground::from_asset(&asset));
        presentation.slides.push(slide);
        presentation.validate()?;
        let presentation_id = presentation.id.clone();
        self.presentations.push(presentation);
        self.mark(RECORD_PRESENTATION, &presentation_id);
        let mut item = ServiceItem::new(ServiceItemKind::Media, asset.name.clone());
        item.detail = format!("{} · {}", asset.kind.label(), asset.category.label());
        item.source = Some(ServiceItemSource::Presentation {
            presentation_id: presentation_id.clone(),
        });
        self.add_service_item(item, after_item_id)?;
        self.open_presentation(&presentation_id)?;
        self.runtime.set_preview_item_background(None);
        if go_live {
            self.runtime.send_preview_to_program()?;
        }
        self.mark_meta();
        Ok(presentation_id)
    }

    // ---- Preview / Program ----------------------------------------------

    /// Select a Preview slide and sync the editor's active slide when the same
    /// presentation is open there.
    ///
    /// # Errors
    ///
    /// Returns a not-found or selection error.
    pub fn select_preview_slide(&mut self, slide_id: &str) -> Result<(), ContentError> {
        self.runtime.select_preview_slide(slide_id)?;
        self.sync_runtime_themes();
        if let Some(editor) = &mut self.editor
            && self.runtime.preview_state().presentation_id.as_deref()
                == Some(editor.presentation().id.as_str())
            && editor.presentation().slide(slide_id).is_some()
        {
            let _ = editor.select_slide(slide_id, false);
        }
        self.mark_meta();
        Ok(())
    }

    /// Step Preview selection by a delta.
    ///
    /// # Errors
    ///
    /// Returns an empty-selection or end-of-deck error.
    pub fn step_preview(&mut self, delta: i32) -> Result<(), ContentError> {
        self.runtime.step_preview(delta)?;
        self.sync_runtime_themes();
        let slide_id = self
            .runtime
            .preview_state()
            .slide_id
            .clone()
            .ok_or_else(|| ContentError::Empty("no preview slide selected".to_owned()))?;
        if let Some(editor) = &mut self.editor
            && self.runtime.preview_state().presentation_id.as_deref()
                == Some(editor.presentation().id.as_str())
            && editor.presentation().slide(&slide_id).is_some()
        {
            let _ = editor.select_slide(&slide_id, false);
        }
        self.mark_meta();
        Ok(())
    }

    /// Send Preview to Program.
    ///
    /// # Errors
    ///
    /// Returns an empty-state error when Preview has no presentation.
    pub fn send_preview_to_program(&mut self) -> Result<(), ContentError> {
        self.runtime.send_preview_to_program()?;
        self.sync_runtime_themes();
        Ok(())
    }

    /// Advance Program.
    ///
    /// # Errors
    ///
    /// Returns an empty-state or end-of-deck error.
    pub fn program_next(&mut self) -> Result<(), ContentError> {
        self.runtime.program_next()?;
        self.sync_runtime_themes();
        Ok(())
    }

    /// Move Program backwards.
    ///
    /// # Errors
    ///
    /// Returns an empty-state or start-of-deck error.
    pub fn program_previous(&mut self) -> Result<(), ContentError> {
        self.runtime.program_previous()?;
        self.sync_runtime_themes();
        Ok(())
    }

    /// Switch Program directly by index.
    ///
    /// # Errors
    ///
    /// Returns an empty-state or out-of-range error.
    pub fn program_goto(&mut self, index: usize) -> Result<(), ContentError> {
        self.runtime.program_goto(index)?;
        self.sync_runtime_themes();
        Ok(())
    }

    /// Set or clear the Program transition override.
    ///
    /// # Errors
    ///
    /// Returns a validation error.
    pub fn set_transition_override(
        &mut self,
        transition: Option<Transition>,
    ) -> Result<(), ContentError> {
        self.runtime.set_transition_override(transition)
    }

    /// Black out or restore the audience output.
    pub fn set_program_black(&mut self, black: bool) {
        self.runtime.set_black(black);
    }

    /// Show or clear the church logo standby screen.
    pub fn set_program_logo(&mut self, logo: bool) {
        self.runtime.set_logo(logo);
        self.mark_meta();
    }

    /// Clear or restore the audience output.
    pub fn set_program_clear(&mut self, cleared: bool) {
        self.runtime.clear_output(cleared);
    }

    /// Restore normal audience output.
    pub fn restore_program_output(&mut self) {
        self.runtime.restore_output();
    }

    /// Fetch output plans from current Program state.
    #[must_use]
    pub fn output_plans(&self) -> Vec<OutputPlan> {
        self.outputs.output_plans(&self.runtime)
    }

    // ---- Outputs ---------------------------------------------------------

    /// Refresh detected displays and return connection events.
    pub fn refresh_displays(&mut self, displays: Vec<Display>) -> Vec<OutputEvent> {
        let events = self.outputs.refresh_displays(&displays);
        if !events.is_empty() {
            self.mark_meta();
        }
        events
    }

    /// Assign a display to an output role.
    ///
    /// # Errors
    ///
    /// Returns a not-found or validation error.
    pub fn assign_output(
        &mut self,
        display_id: &str,
        role: OutputRole,
        resolution: Option<OutputResolution>,
        aspect_ratio: AspectRatio,
        fullscreen: bool,
    ) -> Result<String, ContentError> {
        let id = self
            .outputs
            .assign(display_id, role, resolution, aspect_ratio, fullscreen)?;
        self.mark_meta();
        Ok(id)
    }

    /// Remove an assignment.
    ///
    /// # Errors
    ///
    /// Returns a not-found error.
    pub fn unassign_output(&mut self, assignment_id: &str) -> Result<(), ContentError> {
        self.outputs.unassign(assignment_id)?;
        self.mark_meta();
        Ok(())
    }

    /// Enable or disable an assignment.
    ///
    /// # Errors
    ///
    /// Returns a not-found error.
    pub fn set_output_enabled(
        &mut self,
        assignment_id: &str,
        enabled: bool,
    ) -> Result<(), ContentError> {
        self.outputs
            .set_assignment_enabled(assignment_id, enabled)?;
        self.mark_meta();
        Ok(())
    }

    /// Set the resolution override of an assignment.
    ///
    /// # Errors
    ///
    /// Returns a not-found or validation error.
    pub fn set_output_resolution(
        &mut self,
        assignment_id: &str,
        resolution: Option<OutputResolution>,
    ) -> Result<(), ContentError> {
        self.outputs
            .set_assignment_resolution(assignment_id, resolution)?;
        self.mark_meta();
        Ok(())
    }

    /// Set the aspect-ratio policy of an assignment.
    ///
    /// # Errors
    ///
    /// Returns a not-found or validation error.
    pub fn set_output_aspect(
        &mut self,
        assignment_id: &str,
        aspect_ratio: AspectRatio,
    ) -> Result<(), ContentError> {
        self.outputs
            .set_assignment_aspect_ratio(assignment_id, aspect_ratio)?;
        self.mark_meta();
        Ok(())
    }

    /// Set fullscreen policy of an assignment.
    ///
    /// # Errors
    ///
    /// Returns a not-found error.
    pub fn set_output_fullscreen(
        &mut self,
        assignment_id: &str,
        fullscreen: bool,
    ) -> Result<(), ContentError> {
        self.outputs
            .set_assignment_fullscreen(assignment_id, fullscreen)?;
        self.mark_meta();
        Ok(())
    }

    // ---- Project import/export ------------------------------------------

    /// Build the portable project document for all current content.
    ///
    /// # Errors
    ///
    /// Returns a validation or serialization error.
    pub fn project_file(&self) -> Result<ProjectFile, ContentError> {
        build_project_file(
            &self.presentations,
            &self.songs,
            &self.services,
            &self.themes,
            &self.service_templates,
            &self.bible.translations,
            env!("CARGO_PKG_VERSION"),
        )
    }

    /// Export one presentation document as native JSON.
    ///
    /// # Errors
    ///
    /// Returns a not-found or serialization error.
    pub fn export_presentation(&self, presentation_id: &str) -> Result<String, ContentError> {
        let presentation = self
            .presentations
            .iter()
            .find(|presentation| presentation.id == presentation_id)
            .ok_or_else(|| not_found(format!("presentation {presentation_id}")))?;
        Ok(serde_json::to_string_pretty(presentation)?)
    }

    /// Export one presentation document to a file.
    ///
    /// # Errors
    ///
    /// Returns a not-found, serialization or I/O error.
    pub fn export_presentation_to_path(
        &self,
        presentation_id: &str,
        path: &std::path::Path,
    ) -> Result<(), ContentError> {
        let json = self.export_presentation(presentation_id)?;
        std::fs::write(path, json)?;
        Ok(())
    }

    /// Import a native presentation JSON document. Identifier collisions are
    /// resolved by assigning a fresh presentation id; the imported document is
    /// validated before it enters the library.
    ///
    /// # Errors
    ///
    /// Returns a serialization, validation or conflict error.
    pub fn import_presentation(&mut self, json: &str) -> Result<String, ContentError> {
        let mut presentation: Presentation = serde_json::from_str(json)?;
        if presentation.format_version > crate::presentation::PRESENTATION_FORMAT_VERSION {
            return Err(ContentError::Unsupported(format!(
                "presentation format version {} is newer than supported version {}",
                presentation.format_version,
                crate::presentation::PRESENTATION_FORMAT_VERSION
            )));
        }
        presentation.validate()?;
        if presentation.id.trim().is_empty()
            || self
                .presentations
                .iter()
                .any(|existing| existing.id == presentation.id)
        {
            presentation.id = new_id("pres");
            presentation.metadata.title = format!("{} (imported)", presentation.metadata.title);
        }
        presentation.touch();
        let id = presentation.id.clone();
        self.presentations.push(presentation);
        self.mark(RECORD_PRESENTATION, &id);
        self.open_presentation(&id)?;
        Ok(id)
    }

    /// Import a native presentation JSON file.
    ///
    /// # Errors
    ///
    /// Returns an I/O, serialization or validation error.
    pub fn import_presentation_from_path(
        &mut self,
        path: &std::path::Path,
    ) -> Result<String, ContentError> {
        let json = std::fs::read_to_string(path)?;
        self.import_presentation(&json)
    }

    /// Export the workspace as pretty JSON.
    ///
    /// # Errors
    ///
    /// Returns a validation or serialization error.
    pub fn export_project(&self) -> Result<String, ContentError> {
        project_to_json(&self.project_file()?)
    }

    /// Export the workspace to a file.
    ///
    /// # Errors
    ///
    /// Returns a validation or I/O error.
    pub fn export_project_to_path(&self, path: &std::path::Path) -> Result<(), ContentError> {
        write_project_file(path, &self.project_file()?)
    }

    /// Import a project JSON document. The project is fully validated before
    /// any mutation; identifier conflicts are handled by `policy`.
    ///
    /// # Errors
    ///
    /// Returns unsupported, validation, licence or merge errors.
    pub fn import_project(
        &mut self,
        json: &str,
        policy: ImportPolicy,
    ) -> Result<ImportReport, ContentError> {
        let file = project_from_json(json)?;
        self.import_project_file(file, policy)
    }

    /// Import a project from a file.
    ///
    /// # Errors
    ///
    /// Returns an I/O, unsupported, validation or merge error.
    pub fn import_project_from_path(
        &mut self,
        path: &std::path::Path,
        policy: ImportPolicy,
    ) -> Result<ImportReport, ContentError> {
        let file = read_project_file(path)?;
        self.import_project_file(file, policy)
    }

    fn import_project_file(
        &mut self,
        file: ProjectFile,
        policy: ImportPolicy,
    ) -> Result<ImportReport, ContentError> {
        validate_project(&file)?;
        let mut report = ImportReport::default();
        for media in &file.project.media {
            if !std::path::Path::new(&media.path).exists() {
                report.warnings.push(format!(
                    "Media reference {:?} is not present at its recorded path; relink it in the editor.",
                    media.path
                ));
            }
        }
        // Themes first so presentations and their validation can refer to them.
        for theme in &file.project.themes {
            let existing = self.themes.iter().position(|own| own.id == theme.id);
            match existing {
                None => {
                    self.themes.push(theme.clone());
                    self.mark(RECORD_THEME, &theme.id);
                    report.themes_imported += 1;
                }
                Some(index) => match policy {
                    ImportPolicy::SkipExisting => {
                        report.themes_skipped += 1;
                    }
                    ImportPolicy::ReplaceExisting => {
                        if self.themes[index].builtin {
                            report.themes_skipped += 1;
                            report.warnings.push(format!(
                                "Built-in theme {:?} was kept unchanged.",
                                self.themes[index].name
                            ));
                        } else {
                            self.themes[index] = theme.clone();
                            self.mark(RECORD_THEME, &theme.id);
                            report.themes_imported += 1;
                        }
                    }
                },
            }
        }
        for presentation in &file.project.presentations {
            // The project validation guarantees the theme exists in the
            // package; if a built-in theme was skipped, an equal identifier
            // exists locally. If a custom theme was skipped, the local theme
            // shares the identifier and remains valid.
            let existing = self
                .presentations
                .iter()
                .position(|own| own.id == presentation.id);
            match existing {
                None => {
                    self.presentations.push(presentation.clone());
                    self.mark(RECORD_PRESENTATION, &presentation.id);
                    report.presentations_imported += 1;
                }
                Some(_) => match policy {
                    ImportPolicy::SkipExisting => report.presentations_skipped += 1,
                    ImportPolicy::ReplaceExisting => {
                        let index = self
                            .presentations
                            .iter()
                            .position(|own| own.id == presentation.id)
                            .expect("checked");
                        self.presentations[index] = presentation.clone();
                        self.mark(RECORD_PRESENTATION, &presentation.id);
                        report.presentations_imported += 1;
                    }
                },
            }
        }
        for song in &file.project.songs {
            let existing = self.songs.iter().position(|own| own.id == song.id);
            match existing {
                None => {
                    self.songs.push(song.clone());
                    self.mark(RECORD_SONG, &song.id);
                    report.songs_imported += 1;
                }
                Some(_) => match policy {
                    ImportPolicy::SkipExisting => report.songs_skipped += 1,
                    ImportPolicy::ReplaceExisting => {
                        let index = self
                            .songs
                            .iter()
                            .position(|own| own.id == song.id)
                            .expect("checked");
                        self.songs[index] = song.clone();
                        self.mark(RECORD_SONG, &song.id);
                        report.songs_imported += 1;
                    }
                },
            }
        }
        for template in &file.project.service_templates {
            let existing = self
                .service_templates
                .iter()
                .position(|own| own.id == template.id);
            match existing {
                None => {
                    self.service_templates.push(template.clone());
                    self.mark(RECORD_SERVICE_TEMPLATE, &template.id);
                    report.templates_imported += 1;
                }
                Some(index) => match policy {
                    ImportPolicy::SkipExisting => report.templates_skipped += 1,
                    ImportPolicy::ReplaceExisting => {
                        if self.service_templates[index].builtin {
                            report.templates_skipped += 1;
                        } else {
                            self.service_templates[index] = template.clone();
                            self.mark(RECORD_SERVICE_TEMPLATE, &template.id);
                            report.templates_imported += 1;
                        }
                    }
                },
            }
        }
        for translation in &file.project.bible_translations {
            if self
                .bible
                .translations
                .iter()
                .any(|own| own.id == translation.id)
            {
                report.translations_skipped += 1;
            } else {
                let package = BibleTranslationFile {
                    format: crate::bible::BIBLE_FORMAT.to_owned(),
                    format_version: crate::bible::BIBLE_FORMAT_VERSION,
                    exported_at: now_utc(),
                    translation: translation.clone(),
                };
                let json = serde_json::to_string(&package)?;
                self.install_bible_translation(&json)?;
                report.translations_installed += 1;
            }
        }
        for service in &file.project.services {
            let existing = self.services.iter().position(|own| own.id == service.id);
            match existing {
                None => {
                    // If any referenced object was skipped, the existing
                    // object with that id still satisfies the reference.
                    self.services.push(service.clone());
                    self.mark(RECORD_SERVICE, &service.id);
                    report.services_imported += 1;
                }
                Some(index) => match policy {
                    ImportPolicy::SkipExisting => report.services_skipped += 1,
                    ImportPolicy::ReplaceExisting => {
                        if self.services[index].title.trim().is_empty() {
                            report.services_skipped += 1;
                        } else {
                            self.services[index] = service.clone();
                            self.mark(RECORD_SERVICE, &service.id);
                            report.services_imported += 1;
                        }
                    }
                },
            }
        }
        for reference in &file.project.bible_references {
            if !self
                .bible
                .translations
                .iter()
                .any(|translation| translation.id == reference.passage.translation_id)
            {
                report.warnings.push(format!(
                    "Bible reference {} needs translation {} ({}) which is not redistributable and is not installed locally.",
                    reference.passage.reference(),
                    reference.translation_name,
                    reference.translation_abbreviation
                ));
            }
        }
        if report.presentations_imported > 0
            || report.songs_imported > 0
            || report.themes_imported > 0
        {
            self.selected_song_id = self
                .selected_song_id
                .clone()
                .filter(|id| self.songs.iter().any(|song| &song.id == id))
                .or_else(|| self.songs.first().map(|song| song.id.clone()));
            if self
                .selected_service_id
                .as_deref()
                .is_none_or(|id| !self.services.iter().any(|service| service.id == id))
            {
                self.selected_service_id = self.services.first().map(|service| service.id.clone());
            }
            self.selected_item_id = self
                .selected_service_id
                .as_deref()
                .and_then(|id| self.services.iter().find(|service| service.id == id))
                .and_then(|service| service.items.first())
                .map(|item| item.id.clone());
            self.mark_meta();
        }
        // Reopen the editor if its presentation was replaced or the editor was
        // empty, so Preview never displays stale slide data.
        if let Some(editor) = &self.editor {
            let id = editor.presentation().id.clone();
            if self.presentations.iter().any(|p| p.id == id) {
                let _ = self.open_presentation(&id);
            } else {
                self.editor = None;
                self.runtime.unload_preview();
            }
        } else if let Some(id) = self
            .presentations
            .first()
            .map(|presentation| presentation.id.clone())
        {
            let _ = self.open_presentation(&id);
        }
        Ok(report)
    }

    // ---- Persistence -----------------------------------------------------

    fn mark(&mut self, kind: &str, id: &str) {
        let key = (kind.to_owned(), id.to_owned());
        self.deleted.remove(&key);
        self.dirty.insert(key);
    }

    fn mark_deleted(&mut self, kind: &str, id: &str) {
        let key = (kind.to_owned(), id.to_owned());
        self.dirty.remove(&key);
        self.deleted.insert(key);
    }

    fn mark_meta(&mut self) {
        self.mark(RECORD_META, META_ID);
    }

    fn mark_all_dirty(&mut self) {
        self.deleted.clear();
        self.dirty.clear();
        for presentation in &self.presentations {
            self.dirty
                .insert((RECORD_PRESENTATION.to_owned(), presentation.id.clone()));
        }
        for song in &self.songs {
            self.dirty.insert((RECORD_SONG.to_owned(), song.id.clone()));
        }
        for service in &self.services {
            self.dirty
                .insert((RECORD_SERVICE.to_owned(), service.id.clone()));
        }
        for template in &self.service_templates {
            self.dirty
                .insert((RECORD_SERVICE_TEMPLATE.to_owned(), template.id.clone()));
        }
        for theme in &self.themes {
            self.dirty
                .insert((RECORD_THEME.to_owned(), theme.id.clone()));
        }
        for translation in &self.bible.translations {
            self.dirty
                .insert((RECORD_BIBLE_TRANSLATION.to_owned(), translation.id.clone()));
        }
        for asset in &self.media_assets {
            self.dirty
                .insert((RECORD_MEDIA_ASSET.to_owned(), asset.id.clone()));
        }
        self.mark_meta();
    }

    fn meta(&self) -> WorkspaceMeta {
        WorkspaceMeta {
            editor_presentation_id: self
                .editor
                .as_ref()
                .map(|editor| editor.presentation().id.clone()),
            editor_slide_id: self
                .editor
                .as_ref()
                .and_then(|editor| editor.active_slide_id().map(str::to_owned)),
            preview_presentation_id: self.runtime.preview_state().presentation_id.clone(),
            preview_slide_id: self.runtime.preview_state().slide_id.clone(),
            selected_song_id: self.selected_song_id.clone(),
            song_filter: self.song_filter.clone(),
            selected_service_id: self.selected_service_id.clone(),
            selected_item_id: self.selected_item_id.clone(),
            bible_active_translation_id: self.bible.active_translation_id.clone(),
            bible_selected_book: self.bible.selected_book.clone(),
            bible_selected_chapter: self.bible.selected_chapter,
            bible_selected_verse: self.bible.selected_verse,
            bible_selected_end_verse: self.bible.selected_end_verse,
            outputs: self.outputs.clone(),
            slide_settings: self.slide_settings.clone(),
            bible_whole_chapter: self.bible_whole_chapter,
            bible_parallel_enabled: self.bible_parallel_enabled,
            bible_parallel_translation_id: self.bible_parallel_translation_id.clone(),
            presentation_query: self.presentation_query.clone(),
            bundled_bible_seed_version: self.bundled_bible_seed_version,
            global_background: self.runtime.global_background().cloned(),
        }
    }

    /// Consume dirty markers and return the incremental persistence batch.
    ///
    /// # Errors
    ///
    /// Returns a serialization error if a record cannot be encoded.
    pub fn take_pending_changes(&mut self) -> Result<ContentChanges, ContentError> {
        let mut changes = ContentChanges::default();
        let dirty = std::mem::take(&mut self.dirty);
        for (kind, id) in dirty {
            let updated_at = now_utc();
            let data = match kind.as_str() {
                RECORD_PRESENTATION => {
                    let Some(object) = self.presentations.iter().find(|p| p.id == id) else {
                        continue;
                    };
                    serde_json::to_string(object)?
                }
                RECORD_SONG => {
                    let Some(object) = self.songs.iter().find(|song| song.id == id) else {
                        continue;
                    };
                    serde_json::to_string(object)?
                }
                RECORD_SERVICE => {
                    let Some(object) = self.services.iter().find(|service| service.id == id) else {
                        continue;
                    };
                    serde_json::to_string(object)?
                }
                RECORD_SERVICE_TEMPLATE => {
                    let Some(object) = self.service_templates.iter().find(|t| t.id == id) else {
                        continue;
                    };
                    serde_json::to_string(object)?
                }
                RECORD_THEME => {
                    let Some(object) = self.themes.iter().find(|theme| theme.id == id) else {
                        continue;
                    };
                    serde_json::to_string(object)?
                }
                RECORD_BIBLE_TRANSLATION => {
                    let Some(object) = self.bible.translations.iter().find(|t| t.id == id) else {
                        continue;
                    };
                    serde_json::to_string(object)?
                }
                RECORD_MEDIA_ASSET => {
                    let Some(asset) = self.media_assets.iter().find(|asset| asset.id == id) else {
                        continue;
                    };
                    serde_json::to_string(asset)?
                }
                RECORD_META => {
                    if id != META_ID {
                        continue;
                    }
                    serde_json::to_string(&self.meta())?
                }
                _ => continue,
            };
            changes.upserts.push(ContentRecord {
                kind,
                id,
                schema_version: CONTENT_SCHEMA_VERSION,
                data,
                updated_at,
            });
        }
        for (kind, id) in std::mem::take(&mut self.deleted) {
            changes.deletes.push((kind, id));
        }
        Ok(changes)
    }

    /// Mark everything dirty again, used after an external storage reset.
    pub fn mark_everything_dirty(&mut self) {
        self.mark_all_dirty();
    }
}

fn validate_workspace_collections(
    presentations: &[Presentation],
    songs: &[Song],
    services: &[Service],
    templates: &[ServiceTemplate],
    themes: &[Theme],
    translations: &[BibleTranslation],
) -> Result<(), ContentError> {
    let mut presentation_ids = HashSet::new();
    for presentation in presentations {
        presentation.validate()?;
        if !presentation_ids.insert(presentation.id.as_str()) {
            return Err(invalid(format!(
                "duplicate presentation id {}",
                presentation.id
            )));
        }
    }
    let mut song_ids = HashSet::new();
    for song in songs {
        song.validate()?;
        if !song_ids.insert(song.id.as_str()) {
            return Err(invalid(format!("duplicate song id {}", song.id)));
        }
    }
    let mut theme_ids = HashSet::new();
    for theme in themes {
        theme.validate()?;
        if !theme_ids.insert(theme.id.as_str()) {
            return Err(invalid(format!("duplicate theme id {}", theme.id)));
        }
    }
    for presentation in presentations {
        if !theme_ids.contains(presentation.theme_id.as_str()) {
            return Err(invalid(format!(
                "presentation {} references missing theme {}",
                presentation.id, presentation.theme_id
            )));
        }
    }
    let mut service_ids = HashSet::new();
    for service in services {
        service.validate()?;
        if !service_ids.insert(service.id.as_str()) {
            return Err(invalid(format!("duplicate service id {}", service.id)));
        }
        for item in &service.items {
            match (&item.kind, &item.source) {
                (ServiceItemKind::Song, Some(ServiceItemSource::Song { song_id, .. })) => {
                    if !song_ids.contains(song_id.as_str()) {
                        return Err(invalid(format!(
                            "service {} item {} references missing song {song_id}",
                            service.id, item.id
                        )));
                    }
                }
                (
                    ServiceItemKind::Presentation,
                    Some(ServiceItemSource::Presentation { presentation_id }),
                ) if !presentation_ids.contains(presentation_id.as_str()) => {
                    return Err(invalid(format!(
                        "service {} item {} references missing presentation {presentation_id}",
                        service.id, item.id
                    )));
                }
                _ => {}
            }
        }
    }
    let mut template_ids = HashSet::new();
    for template in templates {
        template.validate()?;
        if !template_ids.insert(template.id.as_str()) {
            return Err(invalid(format!(
                "duplicate service template id {}",
                template.id
            )));
        }
    }
    let mut translation_ids = HashSet::new();
    for translation in translations {
        translation.validate()?;
        if !translation_ids.insert(translation.id.as_str()) {
            return Err(invalid(format!(
                "duplicate Bible translation id {}",
                translation.id
            )));
        }
    }
    Ok(())
}

// Accessors needed by the read model; kept as inherent methods so the filter
// is always sourced from the same place that actions mutate.
impl ContentWorkspace {
    /// Set the song search text used by the library view.
    pub fn set_song_query(&mut self, query: impl Into<String>) {
        self.song_filter.query = query.into();
        self.mark_meta();
    }

    /// Replace the song filter.
    pub fn set_song_filter(&mut self, filter: SongFilter) {
        self.song_filter = filter;
        self.mark_meta();
    }

    /// Current song filter.
    #[must_use]
    pub fn song_filter(&self) -> SongFilter {
        self.song_filter.clone()
    }
}

// ---------------------------------------------------------------------------
// Seed helpers
// ---------------------------------------------------------------------------

fn seed_songs() -> Vec<Song> {
    let mut grace = Song::new("Amazing Grace", vec!["John Newton".to_owned()]);
    grace.id = "song-amazing-grace".to_owned();
    grace.artist = "John Newton".to_owned();
    grace.language = "English".to_owned();
    grace.categories = vec!["Grace".to_owned(), "Worship".to_owned()];
    grace.tags = vec!["public domain".to_owned()];
    grace.key = "G".to_owned();
    grace.copyright.notice = "Public Domain".to_owned();
    grace.copyright.year = "1779".to_owned();
    grace.copyright.license = "Public Domain".to_owned();
    let v1 = grace.add_section(
        SectionKind::Verse,
        None,
        "Amazing grace! how sweet the sound\nThat saved a wretch like me!\nI once was lost, but now am found,\nWas blind, but now I see.",
    );
    let v2 = grace.add_section(
        SectionKind::Verse,
        None,
        "'Twas grace that taught my heart to fear,\nAnd grace my fears relieved;\nHow precious did that grace appear\nThe hour I first believed!",
    );
    let v3 = grace.add_section(
        SectionKind::Verse,
        None,
        "Through many dangers, toils and snares,\nI have already come;\n'Tis grace hath brought me safe thus far,\nAnd grace will lead me home.",
    );
    let chorus = grace.add_section(
        SectionKind::Chorus,
        None,
        "Amazing grace! how sweet the sound\nThat saved a wretch like me!\nI was lost, but now am found,\nWas blind, but now I see.",
    );
    grace.arrangements.push(SongArrangement::new(
        "Three verses",
        vec![
            crate::song::ArrangementStep::new(v1.clone()),
            crate::song::ArrangementStep::new(v2),
            crate::song::ArrangementStep::new(v3.clone()),
        ],
    ));
    grace.arrangements.push(SongArrangement::new(
        "Verse and chorus",
        vec![
            crate::song::ArrangementStep::new(v1),
            crate::song::ArrangementStep::new(chorus),
            crate::song::ArrangementStep::new(v3),
        ],
    ));

    let mut holy = Song::new("Holy, Holy, Holy", vec!["Reginald Heber".to_owned()]);
    holy.id = "song-holy-holy-holy".to_owned();
    holy.artist = "Reginald Heber".to_owned();
    holy.language = "English".to_owned();
    holy.categories = vec!["Adoration".to_owned(), "Worship".to_owned()];
    holy.key = "D".to_owned();
    holy.copyright.notice = "Public Domain".to_owned();
    holy.copyright.year = "1826".to_owned();
    holy.copyright.license = "Public Domain".to_owned();
    holy.add_section(
        SectionKind::Verse,
        None,
        "Holy, holy, holy! Lord God Almighty!\nEarly in the morning our song shall rise to thee;\nHoly, holy, holy! merciful and mighty!\nGod in three Persons, blessed Trinity!",
    );
    holy.add_section(
        SectionKind::Verse,
        None,
        "Holy, holy, holy! all the saints adore thee,\nCasting down their golden crowns around the glassy sea;\nCherubim and seraphim falling down before thee,\nWhich wert, and art, and evermore shalt be.",
    );
    vec![grace, holy]
}

fn seed_presentations(themes: &[Theme]) -> Vec<Presentation> {
    let theme_id = themes
        .first()
        .map(|theme| theme.id.clone())
        .unwrap_or_else(|| "theme-modern-worship".to_owned());
    let theme = themes
        .first()
        .cloned()
        .unwrap_or_else(|| builtin_themes()[0].clone());

    let mut welcome = Presentation::new("Welcome");
    welcome.id = "pres-welcome".to_owned();
    welcome.theme_id = theme_id.clone();
    welcome.metadata.subtitle = "Sunday gathering".to_owned();
    welcome.metadata.author = "Live Psalm".to_owned();
    let mut second = PresentationSlide::new("Welcome to worship");
    second.background = Background::Theme;
    second.elements.push(Element::text(
        "Welcome to worship",
        Bounds::new(160.0, 260.0, 1600.0, 220.0),
        theme.title_style(),
    ));
    let mut body_style = theme.body_style();
    body_style.font_size = 48.0;
    second.elements.push(Element::text(
        "Grace and peace to you\nfrom God our Father",
        Bounds::new(160.0, 520.0, 1600.0, 320.0),
        body_style.clone(),
    ));
    for element in &mut second.elements {
        element.name = "Welcome".to_owned();
    }
    let mut third = PresentationSlide::new("Today's service");
    third.background = Background::Gradient {
        start: Color::rgb(31, 62, 86),
        end: Color::rgb(15, 32, 46),
        angle_degrees: 135.0,
    };
    third.elements.push(Element::text(
        "Today's service",
        Bounds::new(160.0, 220.0, 1600.0, 220.0),
        theme.title_style(),
    ));
    third.elements.push(Element::text(
        "Worship · Scripture · Sermon · Prayer",
        Bounds::new(160.0, 520.0, 1600.0, 220.0),
        body_style,
    ));
    third.transition = Transition {
        kind: crate::presentation::TransitionKind::SlideLeft,
        duration_ms: 350,
    };
    welcome.slides.push(second);
    welcome.slides.push(third);

    let mut sunday = Presentation::new("Sunday Worship");
    sunday.id = "pres-sunday".to_owned();
    sunday.theme_id = theme_id;
    sunday.metadata.subtitle = "Order of service".to_owned();
    sunday.metadata.author = "Live Psalm".to_owned();
    let mut scripture = PresentationSlide::new("Scripture");
    scripture.background = Background::Theme;
    scripture.elements.push(Element::text(
        "“For God so loved the world…”",
        Bounds::new(160.0, 300.0, 1600.0, 320.0),
        theme.title_style(),
    ));
    let mut note = PresentationSlide::new("Sermon notes");
    note.background = Background::Theme;
    note.elements.push(Element::text(
        "Sermon notes",
        Bounds::new(160.0, 240.0, 1600.0, 220.0),
        theme.title_style(),
    ));
    note.elements.push(Element::text(
        "Add your own points in the editor",
        Bounds::new(160.0, 540.0, 1600.0, 200.0),
        theme.body_style(),
    ));
    sunday.slides.push(scripture);
    sunday.slides.push(note);
    sunday.validate().expect("seed presentations are valid");
    vec![welcome, sunday]
}


pub(crate) fn restyle_generated_presentation(presentation: &mut Presentation, style: &SlideStyle) {
    let (top_pad, right_pad, bottom_pad, left_pad) = style.safe_margins.design_padding();
    let width = (1920.0 - left_pad - right_pad).max(120.0);
    let safe_height = (1080.0 - top_pad - bottom_pad).max(120.0);
    let top_visible = style.show_top_band;
    let bottom_visible = style.show_bottom_band;
    let grouped = style.band_placement == crate::presentation::BandPlacement::Grouped;
    // Screen-edge placement keeps the bars compact so the main text box uses
    // almost the full safe area, with only a small gutter between bands.
    const EDGE_GAP: f32 = 8.0;
    let edge_top_h = (style.top_band_size * 1.25).clamp(24.0, 151.2);
    let edge_bottom_h = (style.bottom_band_size * 1.25).clamp(24.0, 151.2);
    let edge_top_y = top_pad;
    let edge_bottom_y = 1080.0 - bottom_pad - edge_bottom_h;
    let edge_main_top = edge_top_y + if top_visible { edge_top_h + EDGE_GAP } else { 0.0 };
    let edge_main_bottom = edge_bottom_y - if bottom_visible { EDGE_GAP } else { 0.0 };
    let edge_main_y = edge_main_top;
    let edge_main_h = (edge_main_bottom - edge_main_top).max(100.0);
    let grouped_top_h = (style.top_band_size * 1.25).clamp(24.0, 151.2);
    let grouped_bottom_h = (style.bottom_band_size * 1.25).clamp(24.0, 151.2);
    const GROUPED_GAP: f32 = 18.0;
    for slide in &mut presentation.slides {
        slide.background = crate::presentation::Background::Theme;
        let main_content = slide
            .elements
            .iter()
            .find(|element| {
                element.is_text()
                    && !matches!(
                        element.name.to_ascii_lowercase().as_str(),
                        "song title" | "scripture reference" | "song footer" | "translation"
                    )
            })
            .and_then(|element| match &element.kind {
                crate::presentation::ElementKind::Text(text) => Some(text.content.as_str()),
                _ => None,
            })
            .unwrap_or("");
        let (top_bounds, main_bounds, bottom_bounds) = if grouped {
            // Electron clusters the visible top/main/bottom bands together with
            // an 18px row gap and aligns the stack using mainVerticalAlign.
            // The main box shrinks toward its content height (capped at 68% of
            // the safe area) and the bands hug it, instead of sitting at the
            // top and bottom edges of the safe area.
            let estimated_main_h = grouped_main_height(main_content, style, width);
            let available_main = (safe_height
                - if top_visible { grouped_top_h + GROUPED_GAP } else { 0.0 }
                - if bottom_visible { grouped_bottom_h + GROUPED_GAP } else { 0.0 })
            .max(100.0);
            let main_h = estimated_main_h.min(safe_height * 0.68).min(available_main).max(100.0);
            let used = main_h
                + if top_visible { grouped_top_h + GROUPED_GAP } else { 0.0 }
                + if bottom_visible { grouped_bottom_h + GROUPED_GAP } else { 0.0 };
            let start_y = match style.vertical_align {
                crate::presentation::VerticalAlign::Top => top_pad,
                crate::presentation::VerticalAlign::Middle => {
                    top_pad + ((safe_height - used).max(0.0) / 2.0)
                }
                crate::presentation::VerticalAlign::Bottom => {
                    (1080.0 - bottom_pad - used).max(top_pad)
                }
            };
            let top_y = start_y;
            let main_y = top_y + if top_visible { grouped_top_h + GROUPED_GAP } else { 0.0 };
            let bottom_y = main_y + main_h + if bottom_visible { GROUPED_GAP } else { 0.0 };
            (
                crate::presentation::Bounds::new(left_pad, top_y, width, grouped_top_h),
                crate::presentation::Bounds::new(left_pad, main_y, width, main_h),
                crate::presentation::Bounds::new(left_pad, bottom_y, width, grouped_bottom_h),
            )
        } else {
            (
                crate::presentation::Bounds::new(left_pad, edge_top_y, width, edge_top_h),
                crate::presentation::Bounds::new(left_pad, edge_main_y, width, edge_main_h),
                crate::presentation::Bounds::new(
                    left_pad,
                    edge_bottom_y,
                    width,
                    edge_bottom_h,
                ),
            )
        };
        for element in &mut slide.elements {
            if !element.is_text() {
                continue;
            }
            let name = element.name.to_ascii_lowercase();
            let (band_style, bounds, visible) = if name == "song title" || name == "scripture reference" {
                (style.top_band_style(), top_bounds, top_visible)
            } else if name == "song footer" || name == "translation" {
                (style.bottom_band_style(), bottom_bounds, bottom_visible)
            } else {
                (style.main_text_style(), main_bounds, true)
            };
            if let crate::presentation::ElementKind::Text(text) = &mut element.kind {
                text.style = band_style;
            }
            element.bounds = bounds;
            element.visible = visible;
        }
    }
}

/// Apply the theme-wide typography from the Global scope to text elements
/// while preserving each element's authored bounds and font size. This makes
/// the Type section (font family, style, colour, weight, alignment) take
/// effect on standard presentations immediately, matching Electron's shared
/// theme-driven band renderer.
fn apply_global_typography_to_presentation(presentation: &mut Presentation, style: &crate::slide_settings::SlideStyle) {
    let main = style.main_text_style();
    let top = style.top_band_style();
    let bottom = style.bottom_band_style();
    for slide in &mut presentation.slides {
        for element in &mut slide.elements {
            let ElementKind::Text(text) = &mut element.kind else {
                continue;
            };
            let name = element.name.to_ascii_lowercase();
            let band = if name == "song title" || name == "scripture reference" {
                &top
            } else if name == "song footer" || name == "translation" {
                &bottom
            } else {
                &main
            };
            text.style.font_family = band.font_family.clone();
            text.style.color = band.color;
            text.style.bold = band.bold;
            text.style.italic = band.italic;
            text.style.align = band.align;
            text.style.line_height = band.line_height;
            text.style.letter_spacing = band.letter_spacing;
            text.style.text_transform = band.text_transform;
            text.style.shadow = band.shadow.clone();
        }
    }
}

/// Estimate the natural height of projected main text using the same wrapped
/// line metrics assumed by the renderer. Grouped placement uses this to let the
/// top and bottom bands hug the main text instead of the safe-area edges.
fn grouped_main_height(content: &str, style: &SlideStyle, width: f32) -> f32 {
    let font_size = style.main_size.max(1.0);
    let average_glyph = (font_size * 0.56 + style.letter_spacing).max(font_size * 0.2);
    let chars_per_line = (width / average_glyph).floor().max(1.0);
    let lines: usize = content
        .split('\n')
        .map(|line| {
            let chars = line.chars().count() as f32;
            ((chars / chars_per_line).ceil() as usize).max(1)
        })
        .sum::<usize>()
        .max(1);
    let line_height = font_size * style.line_height;
    lines as f32 * line_height + 20.0
}


fn migrate_builtin_theme_catalog(
    themes: &mut Vec<Theme>,
    slide_settings: &mut SlideSettings,
    presentations: &mut [Presentation],
) {
    let builtin = builtin_themes();
    let builtin_ids: std::collections::HashSet<String> =
        builtin.iter().map(|theme| theme.id.clone()).collect();
    let legacy_map = [
        ("theme-midnight", "theme-modern-worship"),
        ("theme-slate", "theme-scripture-editorial"),
        ("theme-paper", "theme-classic-church"),
        ("theme-forest", "theme-upper-room"),
        ("theme-grace", "theme-midnight-prayer"),
        ("theme-aurora", "theme-youth"),
        ("theme-sunrise", "theme-sunrise-grace"),
        ("theme-parchment", "theme-classic-church"),
    ];
    let remap = |id: &str| -> String {
        legacy_map
            .iter()
            .find(|(old, _)| *old == id)
            .map(|(_, new)| (*new).to_owned())
            .unwrap_or_else(|| id.to_owned())
    };
    let active = remap(&slide_settings.active_theme_id);
    slide_settings.active_theme_id = active;
    let old_overrides = std::mem::take(&mut slide_settings.theme_overrides);
    for (theme_id, overrides) in old_overrides {
        slide_settings
            .theme_overrides
            .entry(remap(&theme_id))
            .or_insert(overrides);
    }
    for presentation in presentations.iter_mut() {
        presentation.theme_id = remap(&presentation.theme_id);
    }
    // Remove legacy built-in themes that are not part of the Electron catalogue,
    // preserving custom themes.
    themes.retain(|theme| !theme.builtin || builtin_ids.contains(&theme.id));
    for default in builtin {
        if !themes.iter().any(|theme| theme.id == default.id) {
            themes.push(default);
        }
    }
    // Keep the active theme valid.
    if !themes.iter().any(|theme| theme.id == slide_settings.active_theme_id)
        && let Some(first) = themes.first()
    {
        slide_settings.active_theme_id = first.id.clone();
    }
}
