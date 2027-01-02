//! Versioned portable project format and validation.
//!
//! A project package is a self-contained JSON document with presentations,
//! songs, services, themes, media references, service templates and permitted
//! Bible data. Text from translations whose licence metadata forbids
//! redistribution is never written into an export; only the passage reference
//! remains so the receiving installation can resolve it locally.

use std::collections::{BTreeSet, HashSet};

use serde::{Deserialize, Serialize};

use crate::bible::{BiblePassage, BibleTranslation, PassageContent};
use crate::error::{ContentError, invalid};
use crate::presentation::{
    Background, ElementKind, PRESENTATION_FORMAT_VERSION, Presentation, Theme,
};
use crate::service::{Service, ServiceItemKind, ServiceItemSource, ServiceTemplate};
use crate::song::{Song, validate_songs};

/// Portable project format identifier.
pub const PROJECT_FORMAT: &str = "live-psalm-project";
/// Current portable project format version.
pub const PROJECT_FORMAT_VERSION: u32 = 1;

/// Kind of a media reference recorded in a project.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MediaKind {
    /// Still image.
    Image,
    /// Video.
    Video,
}

/// A media file referenced by project content. Media bytes are not embedded
/// in the project document; the reference records where the file is expected.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct MediaReference {
    /// Local or application-relative path.
    pub path: String,
    /// Media kind.
    pub kind: MediaKind,
    /// Human-readable label.
    pub label: String,
}

impl MediaReference {
    /// Build a media reference.
    #[must_use]
    pub fn new(path: impl Into<String>, kind: MediaKind, label: impl Into<String>) -> Self {
        Self {
            path: path.into(),
            kind,
            label: label.into(),
        }
    }
}

/// Bible reference recorded in a project.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProjectBibleReference {
    /// Passage selection.
    pub passage: BiblePassage,
    /// Translation name for operator context.
    pub translation_name: String,
    /// Translation abbreviation.
    pub translation_abbreviation: String,
    /// Whether the full translation text is included elsewhere in the package.
    pub translation_included: bool,
    /// Verses included only when the licence permits redistribution. For
    /// restricted translations this is `None` and only the reference travels.
    pub verses: Option<Vec<crate::bible::BibleVerse>>,
}

/// Translation omitted from an export for licence reasons.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OmittedTranslation {
    /// Translation identifier.
    pub translation_id: String,
    /// Translation name.
    pub translation_name: String,
    /// Translation abbreviation.
    pub translation_abbreviation: String,
    /// Licence name.
    pub license: String,
    /// Reason the translation was omitted.
    pub reason: String,
}

/// Project content payload.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct ProjectPackage {
    /// Presentation documents.
    pub presentations: Vec<Presentation>,
    /// Songs.
    pub songs: Vec<Song>,
    /// Service plans.
    pub services: Vec<Service>,
    /// Themes.
    pub themes: Vec<Theme>,
    /// Custom and built-in service templates.
    pub service_templates: Vec<ServiceTemplate>,
    /// Media references discovered in presentation content.
    pub media: Vec<MediaReference>,
    /// Bible references used by service plans.
    pub bible_references: Vec<ProjectBibleReference>,
    /// Redistributable translations included in full.
    pub bible_translations: Vec<BibleTranslation>,
    /// Translations omitted from the package for licence reasons.
    pub omitted_translations: Vec<OmittedTranslation>,
}

/// Complete portable project file.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ProjectFile {
    /// Format identifier; must equal [`PROJECT_FORMAT`].
    pub format: String,
    /// Format version.
    pub format_version: u32,
    /// Export timestamp.
    pub exported_at: String,
    /// Application version that produced the export.
    pub app_version: String,
    /// Content payload.
    pub project: ProjectPackage,
}

/// How an import handles objects whose identifier already exists.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ImportPolicy {
    /// Keep the existing object and skip the incoming one.
    SkipExisting,
    /// Replace the existing object with the incoming one.
    ReplaceExisting,
}

/// Counts and warnings produced by an import.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct ImportReport {
    /// Presentations imported.
    pub presentations_imported: usize,
    /// Presentations skipped due to identifier conflicts.
    pub presentations_skipped: usize,
    /// Songs imported.
    pub songs_imported: usize,
    /// Songs skipped.
    pub songs_skipped: usize,
    /// Services imported.
    pub services_imported: usize,
    /// Services skipped.
    pub services_skipped: usize,
    /// Themes imported.
    pub themes_imported: usize,
    /// Themes skipped.
    pub themes_skipped: usize,
    /// Service templates imported.
    pub templates_imported: usize,
    /// Service templates skipped.
    pub templates_skipped: usize,
    /// Translations installed from the package.
    pub translations_installed: usize,
    /// Translations skipped because they were already installed.
    pub translations_skipped: usize,
    /// Non-fatal warnings, such as media files not present on disk.
    pub warnings: Vec<String>,
}

/// Extract and deduplicate media references from presentations.
#[must_use]
pub fn collect_media_references(presentations: &[Presentation]) -> Vec<MediaReference> {
    let mut references = BTreeSet::new();
    for presentation in presentations {
        for slide in &presentation.slides {
            if let Background::Image { source, .. } = &slide.background
                && !source.trim().is_empty()
            {
                references.insert(MediaReference::new(
                    source.clone(),
                    MediaKind::Image,
                    format!("Background · {}", presentation.metadata.title),
                ));
            }
            for element in &slide.elements {
                match &element.kind {
                    ElementKind::Image(image) => {
                        references.insert(MediaReference::new(
                            image.source.clone(),
                            MediaKind::Image,
                            format!("{} · {}", element.name, presentation.metadata.title),
                        ));
                    }
                    ElementKind::Video(video) => {
                        references.insert(MediaReference::new(
                            video.source.clone(),
                            MediaKind::Video,
                            format!("{} · {}", element.name, presentation.metadata.title),
                        ));
                        if let Some(poster) = &video.poster
                            && !poster.trim().is_empty()
                        {
                            references.insert(MediaReference::new(
                                poster.clone(),
                                MediaKind::Image,
                                format!("Poster · {}", presentation.metadata.title),
                            ));
                        }
                    }
                    ElementKind::Text(_) | ElementKind::Shape(_) => {}
                }
            }
        }
    }
    references.into_iter().collect()
}

/// Collect Bible references used by services and annotate them with passage
/// text only when the translation licence permits redistribution.
///
/// # Errors
///
/// Returns a validation error when built-in content is malformed.
pub fn collect_bible_references(
    services: &[Service],
    translations: &[BibleTranslation],
) -> Vec<ProjectBibleReference> {
    let mut seen: BTreeSet<(String, String, u16, u16, u16)> = BTreeSet::new();
    let mut references = Vec::new();
    for service in services {
        for item in &service.items {
            let Some(ServiceItemSource::Bible { passage }) = &item.source else {
                continue;
            };
            let key = (
                passage.translation_id.clone(),
                passage.book.clone(),
                passage.chapter,
                passage.start_verse,
                passage.end_verse,
            );
            if !seen.insert(key) {
                continue;
            }
            let translation = translations
                .iter()
                .find(|translation| translation.id == passage.translation_id);
            let Some(translation) = translation else {
                references.push(ProjectBibleReference {
                    passage: passage.clone(),
                    translation_name: "Unavailable translation".to_owned(),
                    translation_abbreviation: "?".to_owned(),
                    translation_included: false,
                    verses: None,
                });
                continue;
            };
            let distributable = translation.license.may_redistribute();
            let verses = if distributable {
                translation
                    .chapter(&passage.book, passage.chapter)
                    .map(|chapter| {
                        chapter
                            .verses
                            .iter()
                            .filter(|verse| {
                                verse.number >= passage.start_verse
                                    && verse.number <= passage.end_verse
                            })
                            .cloned()
                            .collect::<Vec<_>>()
                    })
                    .filter(|verses| !verses.is_empty())
            } else {
                None
            };
            references.push(ProjectBibleReference {
                passage: passage.clone(),
                translation_name: translation.name.clone(),
                translation_abbreviation: translation.abbreviation.clone(),
                translation_included: distributable,
                verses,
            });
        }
    }
    references
}

/// Build a project file from content collections. Translations are partitioned
/// by licence: redistributable packages are included in full, restricted ones
/// are listed in `omitted_translations` with a reason.
///
/// # Errors
///
/// Returns a validation or serialization error.
pub fn build_project_file(
    presentations: &[Presentation],
    songs: &[Song],
    services: &[Service],
    themes: &[Theme],
    service_templates: &[ServiceTemplate],
    translations: &[BibleTranslation],
    app_version: &str,
) -> Result<ProjectFile, ContentError> {
    let mut included = Vec::new();
    let mut omitted = Vec::new();
    for translation in translations {
        if translation.license.may_redistribute() {
            included.push(translation.clone());
        } else {
            omitted.push(OmittedTranslation {
                translation_id: translation.id.clone(),
                translation_name: translation.name.clone(),
                translation_abbreviation: translation.abbreviation.clone(),
                license: translation.license.name.clone(),
                reason: "The translation's licence metadata does not permit redistribution."
                    .to_owned(),
            });
        }
    }
    let package = ProjectPackage {
        presentations: presentations.to_vec(),
        songs: songs.to_vec(),
        services: services.to_vec(),
        themes: themes.to_vec(),
        service_templates: service_templates.to_vec(),
        media: collect_media_references(presentations),
        bible_references: collect_bible_references(services, translations),
        bible_translations: included,
        omitted_translations: omitted,
    };
    let file = ProjectFile {
        format: PROJECT_FORMAT.to_owned(),
        format_version: PROJECT_FORMAT_VERSION,
        exported_at: crate::presentation::now_utc(),
        app_version: app_version.to_owned(),
        project: package,
    };
    validate_project(&file)?;
    Ok(file)
}

/// Serialize a validated project file to pretty JSON.
///
/// # Errors
///
/// Returns a validation or serialization error.
pub fn project_to_json(file: &ProjectFile) -> Result<String, ContentError> {
    validate_project(file)?;
    Ok(serde_json::to_string_pretty(file)?)
}

/// Parse and validate a project JSON document.
///
/// # Errors
///
/// Returns unsupported format/version errors or validation errors.
pub fn project_from_json(json: &str) -> Result<ProjectFile, ContentError> {
    let file: ProjectFile = serde_json::from_str(json).map_err(|error| {
        ContentError::Unsupported(format!("project file is not readable: {error}"))
    })?;
    validate_project(&file)?;
    Ok(file)
}

/// Write a project file to disk atomically through a temporary sibling.
///
/// # Errors
///
/// Returns a validation or I/O error.
pub fn write_project_file(path: &std::path::Path, file: &ProjectFile) -> Result<(), ContentError> {
    let json = project_to_json(file)?;
    if let Some(parent) = path.parent()
        && !parent.as_os_str().is_empty()
    {
        std::fs::create_dir_all(parent)?;
    }
    let temporary = path.with_extension(format!(
        "{}.tmp",
        path.extension()
            .and_then(|value| value.to_str())
            .unwrap_or("project")
    ));
    std::fs::write(&temporary, json)?;
    std::fs::rename(&temporary, path)?;
    Ok(())
}

/// Read and validate a project file from disk.
///
/// # Errors
///
/// Returns an I/O, unsupported or validation error.
pub fn read_project_file(path: &std::path::Path) -> Result<ProjectFile, ContentError> {
    let json = std::fs::read_to_string(path)?;
    project_from_json(&json)
}

/// Validate a project file and all of its content.
///
/// # Errors
///
/// Returns [`ContentError::Unsupported`] for a wrong format/version and
/// [`ContentError::Invalid`] for any structural or reference violation.
pub fn validate_project(file: &ProjectFile) -> Result<(), ContentError> {
    if file.format != PROJECT_FORMAT {
        return Err(ContentError::Unsupported(format!(
            "expected project format {PROJECT_FORMAT:?}, found {:?}",
            file.format
        )));
    }
    if file.format_version == 0 || file.format_version > PROJECT_FORMAT_VERSION {
        return Err(ContentError::Unsupported(format!(
            "project format version {} is newer than supported version {PROJECT_FORMAT_VERSION}",
            file.format_version
        )));
    }
    let project = &file.project;
    let mut presentation_ids = HashSet::new();
    for presentation in &project.presentations {
        presentation.validate()?;
        if presentation.format_version > PRESENTATION_FORMAT_VERSION {
            return Err(ContentError::Unsupported(format!(
                "presentation {} uses format version {}",
                presentation.id, presentation.format_version
            )));
        }
        if !presentation_ids.insert(presentation.id.as_str()) {
            return Err(invalid(format!(
                "project contains duplicate presentation id {}",
                presentation.id
            )));
        }
    }
    validate_songs(&project.songs)?;
    let song_ids: HashSet<&str> = project.songs.iter().map(|song| song.id.as_str()).collect();

    let mut theme_ids = HashSet::new();
    for theme in &project.themes {
        theme.validate()?;
        if !theme_ids.insert(theme.id.as_str()) {
            return Err(invalid(format!(
                "project contains duplicate theme id {}",
                theme.id
            )));
        }
    }
    for presentation in &project.presentations {
        if !theme_ids.contains(presentation.theme_id.as_str()) {
            return Err(invalid(format!(
                "presentation {} references theme {} that is not in the project",
                presentation.id, presentation.theme_id
            )));
        }
    }

    let mut service_ids = HashSet::new();
    for service in &project.services {
        service.validate()?;
        if !service_ids.insert(service.id.as_str()) {
            return Err(invalid(format!(
                "project contains duplicate service id {}",
                service.id
            )));
        }
        for item in &service.items {
            match (&item.kind, &item.source) {
                (
                    ServiceItemKind::Song,
                    Some(ServiceItemSource::Song {
                        song_id,
                        arrangement_id,
                    }),
                ) => {
                    if !song_ids.contains(song_id.as_str()) {
                        return Err(invalid(format!(
                            "service {} item {} references missing song {song_id}",
                            service.id, item.id
                        )));
                    }
                    if let Some(arrangement_id) = arrangement_id {
                        let song = project
                            .songs
                            .iter()
                            .find(|song| &song.id == song_id)
                            .expect("song id checked above");
                        if !song
                            .arrangements
                            .iter()
                            .any(|arrangement| &arrangement.id == arrangement_id)
                        {
                            return Err(invalid(format!(
                                "service {} item {} references missing arrangement {arrangement_id}",
                                service.id, item.id
                            )));
                        }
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
    for template in &project.service_templates {
        template.validate()?;
        if !template_ids.insert(template.id.as_str()) {
            return Err(invalid(format!(
                "project contains duplicate service template id {}",
                template.id
            )));
        }
    }

    let mut translation_ids = HashSet::new();
    for translation in &project.bible_translations {
        translation.validate()?;
        if !translation.license.may_redistribute() {
            return Err(ContentError::License(format!(
                "translation {} is marked as not redistributable but is present in a project package",
                translation.id
            )));
        }
        if !translation_ids.insert(translation.id.as_str()) {
            return Err(invalid(format!(
                "project contains duplicate translation id {}",
                translation.id
            )));
        }
    }

    let mut media_paths = HashSet::new();
    for media in &project.media {
        if media.path.trim().is_empty() {
            return Err(invalid("project media references must have a path"));
        }
        if !media_paths.insert((media.kind, media.path.as_str())) {
            return Err(invalid(format!(
                "project contains duplicate media reference {}",
                media.path
            )));
        }
    }

    for reference in &project.bible_references {
        if reference.passage.start_verse == 0
            || reference.passage.end_verse < reference.passage.start_verse
        {
            return Err(invalid("project contains an invalid Bible reference range"));
        }
        if reference.verses.is_some() && !reference.translation_included {
            // A restricted translation may never carry verse text.
            return Err(ContentError::License(format!(
                "Bible reference {} carries text for a translation that is not included",
                reference.passage.reference()
            )));
        }
    }
    Ok(())
}

/// Resolve a Bible reference from a project package back into content, using
/// the package's included translations or the local library.
///
/// # Errors
///
/// Returns a not-found error when neither the project nor the local library
/// provides the translation.
pub fn resolve_project_reference<'a>(
    reference: &'a ProjectBibleReference,
    package: &'a ProjectPackage,
    local: &'a [BibleTranslation],
) -> Result<PassageContent, ContentError> {
    let translation = package
        .bible_translations
        .iter()
        .find(|translation| translation.id == reference.passage.translation_id)
        .or_else(|| {
            local
                .iter()
                .find(|translation| translation.id == reference.passage.translation_id)
        })
        .ok_or_else(|| {
            crate::error::not_found(format!(
                "Bible translation {}",
                reference.passage.translation_id
            ))
        })?;
    let chapter = translation
        .chapter(&reference.passage.book, reference.passage.chapter)
        .ok_or_else(|| {
            crate::error::not_found(format!(
                "{} chapter {}",
                reference.passage.book, reference.passage.chapter
            ))
        })?;
    let verses: Vec<_> = chapter
        .verses
        .iter()
        .filter(|verse| {
            verse.number >= reference.passage.start_verse
                && verse.number <= reference.passage.end_verse
        })
        .cloned()
        .collect();
    if verses.is_empty() {
        return Err(invalid("Bible reference is not present in the translation"));
    }
    Ok(PassageContent {
        passage: reference.passage.clone(),
        translation_name: translation.name.clone(),
        translation_abbreviation: translation.abbreviation.clone(),
        attribution: translation.license.attribution.clone(),
        verses,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bible::{BibleLibrary, TranslationLicense};
    use crate::presentation::builtin_themes;
    use crate::service::{ServiceItem, ServiceTemplateItem, builtin_service_templates};
    use crate::song::SectionKind;

    fn project() -> ProjectFile {
        let theme = builtin_themes()[0].clone();
        let mut presentation = Presentation::new("Welcome");
        presentation.theme_id = theme.id.clone();
        let mut slide = crate::presentation::PresentationSlide::new("Welcome image");
        slide.elements.push(crate::presentation::Element::image(
            "media/welcome.png",
            crate::presentation::Bounds::new(100.0, 100.0, 400.0, 400.0),
            crate::presentation::ImageFit::Contain,
        ));
        presentation.slides.push(slide);
        let mut song = Song::new("Grace", vec!["Public Domain".to_owned()]);
        song.add_section(SectionKind::Verse, None, "Amazing grace");
        let translation = crate::bible::bundled_translations()
            .expect("bundled")
            .into_iter()
            .find(|translation| translation.id == "bible-eng-asv")
            .expect("ASV bundled");
        let passage = BiblePassage {
            translation_id: translation.id.clone(),
            book: "John".to_owned(),
            chapter: 3,
            start_verse: 16,
            end_verse: 16,
        };
        let service = {
            let mut service = Service::new("Sunday");
            service.insert_item(ServiceItem::song(song.id.clone(), "Grace", None), None);
            service.insert_item(
                ServiceItem::bible(passage, translation.abbreviation.clone()),
                None,
            );
            service.insert_item(
                ServiceItem::presentation(presentation.id.clone(), "Welcome"),
                None,
            );
            service
        };
        build_project_file(
            &[presentation],
            &[song],
            &[service],
            &[theme],
            &builtin_service_templates(),
            &[translation],
            "0.1.0",
        )
        .expect("project")
    }

    #[test]
    fn project_round_trip_preserves_content_and_media() {
        let file = project();
        let json = project_to_json(&file).expect("json");
        let restored = project_from_json(&json).expect("restore");
        assert_eq!(restored, file);
        assert!(
            restored
                .project
                .media
                .iter()
                .any(|media| media.path == "media/welcome.png")
        );
        assert_eq!(restored.project.bible_references.len(), 1);
        assert!(restored.project.bible_references[0].verses.is_some());
    }

    #[test]
    fn restricted_translations_are_omitted_and_references_have_no_text() {
        let mut translation = crate::bible::bundled_translations()
            .expect("bundled")
            .into_iter()
            .next()
            .expect("translation");
        translation.license = TranslationLicense {
            name: "Used by permission".to_owned(),
            public_domain: false,
            redistribution_allowed: false,
            attribution: "Used by permission".to_owned(),
            source_url: String::new(),
            notes: "Not for redistribution".to_owned(),
        };
        let mut service = Service::new("Restricted");
        let passage = BiblePassage {
            translation_id: translation.id.clone(),
            book: "John".to_owned(),
            chapter: 3,
            start_verse: 16,
            end_verse: 17,
        };
        service.insert_item(ServiceItem::bible(passage, "Restricted"), None);
        let file = build_project_file(
            &[],
            &[],
            &[service],
            &builtin_themes(),
            &[],
            &[translation.clone()],
            "0.1.0",
        )
        .expect("project");
        assert!(file.project.bible_translations.is_empty());
        assert_eq!(file.project.omitted_translations.len(), 1);
        assert!(file.project.bible_references[0].verses.is_none());
        assert!(!file.project.bible_references[0].translation_included);
        // A package that smuggles text for a restricted translation fails.
        let mut tampered = file.clone();
        tampered.project.bible_references[0].verses = Some(vec![crate::bible::BibleVerse {
            number: 16,
            text: "text".to_owned(),
        }]);
        assert!(matches!(
            validate_project(&tampered),
            Err(ContentError::License(_))
        ));
    }

    #[test]
    fn invalid_references_and_formats_are_rejected() {
        let mut file = project();
        file.format = "other".to_owned();
        assert!(matches!(
            validate_project(&file),
            Err(ContentError::Unsupported(_))
        ));
        let mut file = project();
        file.format_version = 99;
        assert!(matches!(
            validate_project(&file),
            Err(ContentError::Unsupported(_))
        ));
        let mut file = project();
        file.project.presentations[0].theme_id = "missing".to_owned();
        assert!(validate_project(&file).is_err());
        let mut file = project();
        file.project.services[0].items[0].source = Some(ServiceItemSource::Song {
            song_id: "missing".to_owned(),
            arrangement_id: None,
        });
        assert!(validate_project(&file).is_err());
        let mut file = project();
        file.project.themes.clear();
        assert!(validate_project(&file).is_err());
    }

    #[test]
    fn project_file_io_round_trip() {
        let directory =
            std::env::temp_dir().join(format!("live-psalm-project-{}", std::process::id()));
        std::fs::create_dir_all(&directory).expect("dir");
        let path = directory.join("portable.psalm");
        let file = project();
        write_project_file(&path, &file).expect("write");
        let restored = read_project_file(&path).expect("read");
        assert_eq!(restored, file);
        let _ = std::fs::remove_file(&path);
        let _ = std::fs::remove_dir(&directory);
    }

    #[test]
    fn template_items_validate_without_service_plan() {
        let template = ServiceTemplate {
            id: "t".to_owned(),
            name: "T".to_owned(),
            description: String::new(),
            items: vec![ServiceTemplateItem::new(
                crate::service::ServiceItemKind::Prayer,
                "Pray",
                5,
            )],
            builtin: false,
        };
        template.validate().expect("valid");
    }

    #[test]
    fn bible_library_round_trip_reference_resolution() {
        let translations = crate::bible::bundled_translations().expect("bundled");
        let library = BibleLibrary::new(translations.clone()).expect("library");
        let asv = translations
            .iter()
            .find(|translation| translation.id == "bible-eng-asv")
            .expect("ASV");
        let passage = BiblePassage {
            translation_id: asv.id.clone(),
            book: "John".to_owned(),
            chapter: 3,
            start_verse: 16,
            end_verse: 16,
        };
        let content = library.passage_content(&passage).expect("content");
        assert!(content.verses[0].text.to_lowercase().contains("god"));
    }
}
