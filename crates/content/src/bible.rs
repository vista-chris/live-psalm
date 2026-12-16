//! Offline Bible library with installed translations, passage selection,
//! searching, licence metadata and passage-to-slide formatting.
//!
//! Translations are plain local data. Nothing in this module performs network
//! access. Distribution of a translation through project export is gated on
//! its declared licence metadata; installed translations that are not
//! redistributable remain fully usable on the operator's own machine.

use std::collections::BTreeMap;
use std::sync::OnceLock;

use serde::{Deserialize, Serialize};

use crate::error::{ContentError, invalid, not_found};
use crate::presentation::{
    Background, Bounds, Element, Presentation, PresentationMetadata, PresentationSlide, Theme,
};

/// Bible exchange format identifier.
pub const BIBLE_FORMAT: &str = "live-psalm-bible";
/// Current Bible exchange version.
pub const BIBLE_FORMAT_VERSION: u32 = 1;

/// Canonical Protestant Bible book order used to order imported books.
pub const CANONICAL_BOOKS: [&str; 66] = [
    "Genesis",
    "Exodus",
    "Leviticus",
    "Numbers",
    "Deuteronomy",
    "Joshua",
    "Judges",
    "Ruth",
    "1 Samuel",
    "2 Samuel",
    "1 Kings",
    "2 Kings",
    "1 Chronicles",
    "2 Chronicles",
    "Ezra",
    "Nehemiah",
    "Esther",
    "Job",
    "Psalms",
    "Proverbs",
    "Ecclesiastes",
    "Song of Solomon",
    "Isaiah",
    "Jeremiah",
    "Lamentations",
    "Ezekiel",
    "Daniel",
    "Hosea",
    "Joel",
    "Amos",
    "Obadiah",
    "Jonah",
    "Micah",
    "Nahum",
    "Habakkuk",
    "Zephaniah",
    "Haggai",
    "Zechariah",
    "Malachi",
    "Matthew",
    "Mark",
    "Luke",
    "John",
    "Acts",
    "Romans",
    "1 Corinthians",
    "2 Corinthians",
    "Galatians",
    "Ephesians",
    "Philippians",
    "Colossians",
    "1 Thessalonians",
    "2 Thessalonians",
    "1 Timothy",
    "2 Timothy",
    "Titus",
    "Philemon",
    "Hebrews",
    "James",
    "1 Peter",
    "2 Peter",
    "1 John",
    "2 John",
    "3 John",
    "Jude",
    "Revelation",
];

/// Licence declaration for an installed translation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TranslationLicense {
    /// Human-readable licence name, such as "Public Domain".
    pub name: String,
    /// Whether the translation is in the public domain.
    pub public_domain: bool,
    /// Whether the rights holder permits redistribution in project exports.
    /// This is a declaration made by the translation package; the application
    /// cannot independently verify it.
    pub redistribution_allowed: bool,
    /// Attribution text required by the licence.
    pub attribution: String,
    /// Source URL or catalogue reference.
    pub source_url: String,
    /// Additional notes, such as territory restrictions.
    pub notes: String,
}

impl TranslationLicense {
    /// Validate that a licence declaration is meaningful enough to display.
    ///
    /// # Errors
    ///
    /// Returns [`ContentError::Invalid`] or [`ContentError::License`] when the
    /// licence name is empty or a redistribution permission contradicts a
    /// missing licence statement.
    pub fn validate(&self) -> Result<(), ContentError> {
        if self.name.trim().is_empty() {
            return Err(ContentError::License(
                "translation licence name must not be empty".to_owned(),
            ));
        }
        if !self.public_domain && self.name.trim().eq_ignore_ascii_case("public domain") {
            return Err(ContentError::License(
                "public_domain must be true when the licence is named Public Domain".to_owned(),
            ));
        }
        Ok(())
    }

    /// Whether the licence permits this build to include the text in an
    /// exported project package.
    ///
    /// A translation marked public domain is distributable unless the package
    /// explicitly declares a territorial restriction in its notes. Other
    /// translations are distributable only when the rights metadata grants it.
    #[must_use]
    pub fn may_redistribute(&self) -> bool {
        self.redistribution_allowed && !self.notes.to_lowercase().contains("not for redistribution")
    }
}

/// One Bible verse.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BibleVerse {
    /// Verse number.
    pub number: u16,
    /// Verse text.
    pub text: String,
}

/// One chapter.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BibleChapter {
    /// Chapter number.
    pub number: u16,
    /// Ordered verses.
    pub verses: Vec<BibleVerse>,
}

/// One book.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BibleBook {
    /// Canonical name.
    pub name: String,
    /// Ordered chapters.
    pub chapters: Vec<BibleChapter>,
}

/// An installed translation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BibleTranslation {
    /// Stable identifier.
    pub id: String,
    /// Abbreviation shown in selectors.
    pub abbreviation: String,
    /// Display name.
    pub name: String,
    /// Language name or code.
    pub language: String,
    /// Licence declaration.
    pub license: TranslationLicense,
    /// Whether the bundled text covers the complete canon. Sample/partial
    /// translations remain usable and are labelled accurately.
    pub complete: bool,
    /// Books in canonical order.
    pub books: Vec<BibleBook>,
}

impl BibleTranslation {
    /// Validate structure, identifiers and licence metadata.
    ///
    /// # Errors
    ///
    /// Returns a licence or validation error.
    pub fn validate(&self) -> Result<(), ContentError> {
        if self.id.trim().is_empty() {
            return Err(invalid("translation id must not be empty"));
        }
        if self.name.trim().is_empty() || self.abbreviation.trim().is_empty() {
            return Err(invalid(
                "translation name and abbreviation must not be empty",
            ));
        }
        if self.language.trim().is_empty() {
            return Err(invalid("translation language must not be empty"));
        }
        if self.books.is_empty() {
            return Err(invalid("translation must contain at least one book"));
        }
        self.license.validate()?;
        let mut book_names = std::collections::HashSet::new();
        for book in &self.books {
            if book.name.trim().is_empty() || !book_names.insert(book.name.as_str()) {
                return Err(invalid(
                    "translation contains an empty or duplicate book name",
                ));
            }
            if book.chapters.is_empty() {
                return Err(invalid(format!("book {} has no chapters", book.name)));
            }
            let mut chapter_numbers = std::collections::HashSet::new();
            for chapter in &book.chapters {
                if chapter.number == 0 || !chapter_numbers.insert(chapter.number) {
                    return Err(invalid(format!(
                        "book {} contains an invalid or duplicate chapter number",
                        book.name
                    )));
                }
                if chapter.verses.is_empty() {
                    return Err(invalid(format!(
                        "{} {} has no verses",
                        book.name, chapter.number
                    )));
                }
                let mut verse_numbers = std::collections::HashSet::new();
                for verse in &chapter.verses {
                    if verse.number == 0 || !verse_numbers.insert(verse.number) {
                        return Err(invalid(format!(
                            "{} {} contains an invalid or duplicate verse number",
                            book.name, chapter.number
                        )));
                    }
                    if verse.text.trim().is_empty() {
                        return Err(invalid(format!(
                            "{} {}:{} has empty text",
                            book.name, chapter.number, verse.number
                        )));
                    }
                }
            }
        }
        Ok(())
    }

    /// Find a book by name. Matching is case-insensitive.
    #[must_use]
    pub fn book(&self, name: &str) -> Option<&BibleBook> {
        self.books
            .iter()
            .find(|book| book.name.eq_ignore_ascii_case(name.trim()))
    }

    /// Find a chapter.
    #[must_use]
    pub fn chapter(&self, book: &str, chapter: u16) -> Option<&BibleChapter> {
        self.book(book)?
            .chapters
            .iter()
            .find(|entry| entry.number == chapter)
    }

    /// Find a verse.
    #[must_use]
    pub fn verse(&self, book: &str, chapter: u16, verse: u16) -> Option<&BibleVerse> {
        self.chapter(book, chapter)?
            .verses
            .iter()
            .find(|entry| entry.number == verse)
    }
}

/// A selected passage: translation, book, chapter and inclusive verse range.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BiblePassage {
    /// Translation identifier.
    pub translation_id: String,
    /// Book name.
    pub book: String,
    /// Chapter number.
    pub chapter: u16,
    /// First verse.
    pub start_verse: u16,
    /// Last verse, inclusive.
    pub end_verse: u16,
}

impl BiblePassage {
    /// Human-readable reference, for example `John 3:16-18`.
    #[must_use]
    pub fn reference(&self) -> String {
        if self.start_verse == self.end_verse {
            format!("{} {}:{}", self.book, self.chapter, self.start_verse)
        } else {
            format!(
                "{} {}:{}-{}",
                self.book, self.chapter, self.start_verse, self.end_verse
            )
        }
    }
}

/// Resolved passage text.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PassageContent {
    /// The validated selection.
    pub passage: BiblePassage,
    /// Translation name.
    pub translation_name: String,
    /// Translation abbreviation.
    pub translation_abbreviation: String,
    /// Licence attribution to display with the passage.
    pub attribution: String,
    /// Verses in order.
    pub verses: Vec<BibleVerse>,
}

impl PassageContent {
    /// Reference with translation abbreviation.
    #[must_use]
    pub fn reference_label(&self) -> String {
        format!(
            "{} ({})",
            self.passage.reference(),
            self.translation_abbreviation
        )
    }

    /// Verses joined into one string. Verse numbers are optional.
    #[must_use]
    pub fn text(&self, include_numbers: bool) -> String {
        self.verses
            .iter()
            .map(|verse| {
                if include_numbers {
                    format!("{} {}", verse.number, verse.text)
                } else {
                    verse.text.clone()
                }
            })
            .collect::<Vec<_>>()
            .join(" ")
    }
}

/// A search hit.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BibleSearchHit {
    /// Translation identifier.
    pub translation_id: String,
    /// Translation abbreviation.
    pub translation_abbreviation: String,
    /// Book.
    pub book: String,
    /// Chapter.
    pub chapter: u16,
    /// Verse.
    pub verse: u16,
    /// Verse text.
    pub text: String,
}

/// Bible search scope.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum BibleSearchScope {
    /// Search the active translation only.
    #[default]
    ActiveTranslation,
    /// Search every installed translation.
    AllTranslations,
}

/// Formatting options for passage-to-slide conversion.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BibleFormatOptions {
    /// Maximum verses per slide before a new slide starts. At least one.
    pub max_verses_per_slide: usize,
    /// Maximum approximate characters per slide before a new slide starts.
    pub max_characters_per_slide: usize,
    /// Include verse numbers in body text.
    pub include_verse_numbers: bool,
    /// Add a title slide containing the reference.
    pub include_reference_slide: bool,
    /// Include the licence attribution and translation name on the title slide.
    pub include_attribution: bool,
}

impl Default for BibleFormatOptions {
    fn default() -> Self {
        Self {
            // Original Bible conversion creates one slide per verse. The
            // extra options remain for callers that want grouped study
            // slides, but the defaults match the service workflow.
            max_verses_per_slide: 1,
            max_characters_per_slide: 2_000,
            include_verse_numbers: false,
            include_reference_slide: false,
            include_attribution: false,
        }
    }
}

impl BibleFormatOptions {
    /// Validate option bounds.
    ///
    /// # Errors
    ///
    /// Returns [`ContentError::Invalid`] for zero limits.
    pub fn validate(&self) -> Result<(), ContentError> {
        if self.max_verses_per_slide == 0 {
            return Err(invalid("max_verses_per_slide must be at least 1"));
        }
        if self.max_characters_per_slide < 10 {
            return Err(invalid("max_characters_per_slide must be at least 10"));
        }
        Ok(())
    }
}

/// Installed Bible library and current selection.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct BibleLibrary {
    /// Installed translations.
    pub translations: Vec<BibleTranslation>,
    /// Active translation identifier.
    pub active_translation_id: Option<String>,
    /// Selected book.
    pub selected_book: Option<String>,
    /// Selected chapter.
    pub selected_chapter: Option<u16>,
    /// Selected first verse.
    pub selected_verse: Option<u16>,
    /// Selected last verse (inclusive).
    pub selected_end_verse: Option<u16>,
}

impl BibleLibrary {
    /// Create a library from installed translations, selecting the first
    /// translation and its first passage.
    ///
    /// # Errors
    ///
    /// Returns a validation error for empty or duplicate translation ids.
    pub fn new(translations: Vec<BibleTranslation>) -> Result<Self, ContentError> {
        validate_translations(&translations)?;
        let mut library = Self {
            translations,
            ..Self::default()
        };
        if let Some(first_id) = library.translations.first().map(|entry| entry.id.clone()) {
            library.select_translation(&first_id)?;
        }
        Ok(library)
    }

    /// Active translation.
    #[must_use]
    pub fn active_translation(&self) -> Option<&BibleTranslation> {
        let id = self.active_translation_id.as_deref()?;
        self.translations.iter().find(|entry| entry.id == id)
    }

    /// Switch translation while preserving the passage when the target
    /// translation contains it; otherwise select the nearest available
    /// passage in the same book, then the first book.
    ///
    /// # Errors
    ///
    /// Returns [`ContentError::NotFound`] for an unknown translation.
    pub fn select_translation(&mut self, translation_id: &str) -> Result<(), ContentError> {
        if !self
            .translations
            .iter()
            .any(|translation| translation.id == translation_id)
        {
            return Err(not_found(format!("Bible translation {translation_id}")));
        }
        let previous = (
            self.selected_book.clone(),
            self.selected_chapter,
            self.selected_verse,
            self.selected_end_verse,
        );
        self.active_translation_id = Some(translation_id.to_owned());
        let translation = self
            .active_translation()
            .cloned()
            .expect("translation was just validated");
        let target = previous
            .0
            .as_deref()
            .and_then(|book| translation.book(book))
            .and_then(|book| {
                let chapter_number = previous.1?;
                let chapter = book
                    .chapters
                    .iter()
                    .find(|chapter| chapter.number == chapter_number)
                    .or_else(|| book.chapters.first())?;
                let start = previous
                    .2
                    .filter(|verse| chapter.verses.iter().any(|entry| entry.number == *verse))
                    .or_else(|| chapter.verses.first().map(|entry| entry.number))?;
                let end = previous
                    .3
                    .filter(|verse| chapter.verses.iter().any(|entry| entry.number == *verse))
                    .filter(|verse| *verse >= start)
                    .unwrap_or(start);
                Some((book.name.clone(), chapter.number, start, end))
            })
            .or_else(|| {
                translation.books.first().and_then(|book| {
                    let chapter = book.chapters.first()?;
                    let verse = chapter.verses.first()?.number;
                    Some((book.name.clone(), chapter.number, verse, verse))
                })
            });
        match target {
            Some((book, chapter, start, end)) => {
                self.selected_book = Some(book);
                self.selected_chapter = Some(chapter);
                self.selected_verse = Some(start);
                self.selected_end_verse = Some(end);
            }
            None => {
                self.selected_book = None;
                self.selected_chapter = None;
                self.selected_verse = None;
                self.selected_end_verse = None;
            }
        }
        Ok(())
    }

    /// Set a passage selection. `translation_id`, `book`, `chapter` and
    /// `end_verse` are optional; omitted values keep their current value.
    /// When `verse` is supplied without `end_verse`, the end verse becomes the
    /// same verse. Selecting a new book/chapter moves to its first verse.
    ///
    /// # Errors
    ///
    /// Returns a validation error for an unknown translation, book, chapter or
    /// verse, or an inverted verse range.
    pub fn select_passage(
        &mut self,
        translation_id: Option<&str>,
        book: Option<&str>,
        chapter: Option<u16>,
        verse: Option<u16>,
        end_verse: Option<u16>,
    ) -> Result<(), ContentError> {
        if let Some(id) = translation_id {
            self.select_translation(id)?;
        }
        let Some(translation) = self.active_translation().cloned() else {
            return Err(ContentError::Empty(
                "no Bible translation is installed".to_owned(),
            ));
        };
        if let Some(book_name) = book {
            let target_book = translation
                .book(book_name)
                .ok_or_else(|| not_found(format!("Bible book {book_name}")))?;
            self.selected_book = Some(target_book.name.clone());
            let first_chapter = target_book
                .chapters
                .first()
                .ok_or_else(|| invalid("selected book has no chapters"))?;
            self.selected_chapter = Some(first_chapter.number);
            let first_verse = first_chapter
                .verses
                .first()
                .map(|entry| entry.number)
                .ok_or_else(|| invalid("selected chapter has no verses"))?;
            self.selected_verse = Some(first_verse);
            self.selected_end_verse = Some(first_verse);
        }
        if let Some(chapter_number) = chapter {
            let book_name = self
                .selected_book
                .clone()
                .ok_or_else(|| invalid("select a book before selecting a chapter"))?;
            let target_chapter = translation
                .chapter(&book_name, chapter_number)
                .ok_or_else(|| not_found(format!("{} chapter {chapter_number}", book_name)))?;
            self.selected_chapter = Some(target_chapter.number);
            let first_verse = target_chapter
                .verses
                .first()
                .map(|entry| entry.number)
                .ok_or_else(|| invalid("selected chapter has no verses"))?;
            self.selected_verse = Some(first_verse);
            self.selected_end_verse = Some(first_verse);
        }
        if let Some(verse_number) = verse {
            let (book_name, chapter_number) = match (&self.selected_book, self.selected_chapter) {
                (Some(book), Some(chapter)) => (book.clone(), chapter),
                _ => return Err(invalid("select a chapter before selecting a verse")),
            };
            let target_chapter = translation
                .chapter(&book_name, chapter_number)
                .ok_or_else(|| not_found(format!("{} chapter {chapter_number}", book_name)))?;
            if !target_chapter
                .verses
                .iter()
                .any(|entry| entry.number == verse_number)
            {
                return Err(not_found(format!(
                    "verse {verse_number} is not in {book_name} {chapter_number}"
                )));
            }
            self.selected_verse = Some(verse_number);
            // A plain verse selection collapses any existing range unless an
            // explicit end verse is also supplied below.
            self.selected_end_verse = Some(verse_number);
        }
        if let Some(end) = end_verse {
            let start = self
                .selected_verse
                .ok_or_else(|| invalid("select a start verse before selecting an end verse"))?;
            if end < start {
                return Err(invalid("end verse must not precede start verse"));
            }
            let (book_name, chapter_number) = match (&self.selected_book, self.selected_chapter) {
                (Some(book), Some(chapter)) => (book.clone(), chapter),
                _ => return Err(invalid("select a chapter before selecting a verse range")),
            };
            let target_chapter = translation
                .chapter(&book_name, chapter_number)
                .ok_or_else(|| not_found(format!("{} chapter {chapter_number}", book_name)))?;
            if !target_chapter
                .verses
                .iter()
                .any(|entry| entry.number == end)
            {
                return Err(not_found(format!(
                    "verse {end} is not in {book_name} {chapter_number}"
                )));
            }
            self.selected_end_verse = Some(end);
        }
        Ok(())
    }

    /// Current selection as a validated passage.
    #[must_use]
    pub fn selected_passage(&self) -> Option<BiblePassage> {
        let translation_id = self.active_translation_id.clone()?;
        let book = self.selected_book.clone()?;
        let chapter = self.selected_chapter?;
        let start_verse = self.selected_verse?;
        let end_verse = self
            .selected_end_verse
            .unwrap_or(start_verse)
            .max(start_verse);
        Some(BiblePassage {
            translation_id,
            book,
            chapter,
            start_verse,
            end_verse,
        })
    }

    /// Resolve the active selection to verse text.
    ///
    /// # Errors
    ///
    /// Returns a not-found or validation error when the selection is absent or
    /// stale.
    pub fn selected_content(&self) -> Result<PassageContent, ContentError> {
        let passage = self
            .selected_passage()
            .ok_or_else(|| ContentError::Empty("no Bible passage is selected".to_owned()))?;
        self.passage_content(&passage)
    }

    /// Resolve an explicit passage.
    ///
    /// # Errors
    ///
    /// Returns a not-found or validation error.
    pub fn passage_content(&self, passage: &BiblePassage) -> Result<PassageContent, ContentError> {
        let translation = self
            .translations
            .iter()
            .find(|entry| entry.id == passage.translation_id)
            .ok_or_else(|| not_found(format!("Bible translation {}", passage.translation_id)))?;
        if passage.start_verse == 0 || passage.end_verse < passage.start_verse {
            return Err(invalid("invalid verse range"));
        }
        let chapter = translation
            .chapter(&passage.book, passage.chapter)
            .ok_or_else(|| not_found(format!("{} chapter {}", passage.book, passage.chapter)))?;
        let mut verses = Vec::new();
        for verse in &chapter.verses {
            if verse.number < passage.start_verse {
                continue;
            }
            if verse.number > passage.end_verse {
                break;
            }
            verses.push(verse.clone());
        }
        if verses.is_empty() {
            return Err(not_found(format!(
                "passage {} is not present in {}",
                passage.reference(),
                translation.abbreviation
            )));
        }
        let expected = passage.end_verse - passage.start_verse + 1;
        if verses.len() != expected as usize {
            return Err(invalid(format!(
                "passage {} is not continuous in {}",
                passage.reference(),
                translation.abbreviation
            )));
        }
        Ok(PassageContent {
            passage: passage.clone(),
            translation_name: translation.name.clone(),
            translation_abbreviation: translation.abbreviation.clone(),
            attribution: translation.license.attribution.clone(),
            verses,
        })
    }

    /// Human-readable current reference.
    #[must_use]
    pub fn reference_label(&self) -> String {
        let Some(translation) = self.active_translation() else {
            return "No translation installed".to_owned();
        };
        match str_parse_selection(self) {
            Some(label) => format!("{label} · {}", translation.abbreviation),
            None => format!("{} · no passage selected", translation.abbreviation),
        }
    }

    /// Search the active translation or every installed translation.
    ///
    /// # Errors
    ///
    /// Returns an empty-state error when the scope has no translation.
    pub fn search(
        &self,
        query: &str,
        scope: BibleSearchScope,
        limit: usize,
    ) -> Result<Vec<BibleSearchHit>, ContentError> {
        let needle = query.trim().to_lowercase();
        if needle.is_empty() {
            return Ok(Vec::new());
        }
        let translations: Vec<&BibleTranslation> = match scope {
            BibleSearchScope::ActiveTranslation => {
                vec![self.active_translation().ok_or_else(|| {
                    ContentError::Empty("no Bible translation is installed".to_owned())
                })?]
            }
            BibleSearchScope::AllTranslations => self.translations.iter().collect(),
        };
        let mut hits = Vec::new();
        for translation in translations {
            for book in &translation.books {
                for chapter in &book.chapters {
                    for verse in &chapter.verses {
                        if verse.text.to_lowercase().contains(&needle) {
                            hits.push(BibleSearchHit {
                                translation_id: translation.id.clone(),
                                translation_abbreviation: translation.abbreviation.clone(),
                                book: book.name.clone(),
                                chapter: chapter.number,
                                verse: verse.number,
                                text: verse.text.clone(),
                            });
                            if hits.len() >= limit {
                                return Ok(hits);
                            }
                        }
                    }
                }
            }
        }
        Ok(hits)
    }

    /// Install a translation package JSON. Existing ids are rejected rather
    /// than silently overwritten.
    ///
    /// # Errors
    ///
    /// Returns unsupported, licence or validation errors, or a conflict when
    /// the translation id is already installed.
    pub fn install_translation(&mut self, json: &str) -> Result<String, ContentError> {
        let package: BibleTranslationFile = serde_json::from_str(json)?;
        if package.format != BIBLE_FORMAT {
            return Err(ContentError::Unsupported(format!(
                "expected Bible format {BIBLE_FORMAT:?}, found {:?}",
                package.format
            )));
        }
        if package.format_version > BIBLE_FORMAT_VERSION {
            return Err(ContentError::Unsupported(format!(
                "Bible package version {} is newer than supported version {BIBLE_FORMAT_VERSION}",
                package.format_version
            )));
        }
        package.translation.validate()?;
        if self
            .translations
            .iter()
            .any(|entry| entry.id == package.translation.id)
        {
            return Err(ContentError::Conflict(format!(
                "Bible translation {} is already installed",
                package.translation.id
            )));
        }
        let id = package.translation.id.clone();
        self.translations.push(package.translation);
        if self.active_translation_id.is_none() {
            self.select_translation(&id)?;
        }
        Ok(id)
    }

    /// Remove a translation. Installing it again later is possible from its
    /// package. The active selection moves to the first remaining translation.
    ///
    /// # Errors
    ///
    /// Returns a not-found error.
    pub fn uninstall_translation(&mut self, translation_id: &str) -> Result<(), ContentError> {
        let Some(index) = self
            .translations
            .iter()
            .position(|entry| entry.id == translation_id)
        else {
            return Err(not_found(format!("Bible translation {translation_id}")));
        };
        self.translations.remove(index);
        if self.active_translation_id.as_deref() == Some(translation_id) {
            self.active_translation_id = None;
            self.selected_book = None;
            self.selected_chapter = None;
            self.selected_verse = None;
            self.selected_end_verse = None;
            if let Some(next) = self.translations.first().map(|entry| entry.id.clone()) {
                self.select_translation(&next)?;
            }
        }
        Ok(())
    }

    /// Export one translation for portability, refusing to export text whose
    /// licence metadata forbids redistribution.
    ///
    /// # Errors
    ///
    /// Returns a not-found, licence or serialization error.
    pub fn export_translation(&self, translation_id: &str) -> Result<String, ContentError> {
        let translation = self
            .translations
            .iter()
            .find(|entry| entry.id == translation_id)
            .ok_or_else(|| not_found(format!("Bible translation {translation_id}")))?;
        if !translation.license.may_redistribute() {
            return Err(ContentError::License(format!(
                "{} ({}) does not permit redistribution in exported packages",
                translation.name, translation.abbreviation
            )));
        }
        let file = BibleTranslationFile {
            format: BIBLE_FORMAT.to_owned(),
            format_version: BIBLE_FORMAT_VERSION,
            exported_at: crate::presentation::now_utc(),
            translation: translation.clone(),
        };
        Ok(serde_json::to_string_pretty(&file)?)
    }

    /// Convert the active selection into a presentation.
    ///
    /// # Errors
    ///
    /// Returns an empty-selection, validation or formatting error.
    pub fn passage_to_presentation(
        &self,
        theme: &Theme,
        options: &BibleFormatOptions,
    ) -> Result<Presentation, ContentError> {
        let content = self.selected_content()?;
        passage_content_to_presentation(&content, theme, options)
    }
}

/// Build a presentation from resolved passage content using the default
/// Bible slide style for the supplied theme.
///
/// # Errors
///
/// Returns a validation error for invalid options, theme or generated content.
pub fn passage_content_to_presentation(
    content: &PassageContent,
    theme: &Theme,
    options: &BibleFormatOptions,
) -> Result<Presentation, ContentError> {
    let style = crate::slide_settings::SlideStyle::for_theme(
        theme,
        crate::slide_settings::SlideSettingsScope::Bible,
    );
    passage_content_to_presentation_with_style(content, None, theme, &style, options)
}

/// Build a presentation from resolved passage content using resolved Slide
/// Settings and an optional parallel translation.
///
/// The original app's service slides use one slide per verse with a top
/// reference band, the verse in the main band and the translation in the
/// bottom band. These defaults are preserved. `options` can request grouped
/// verses or an extra reference slide for study use, but the application's
/// default Bible workflow uses the original per-verse layout.
///
/// # Errors
///
/// Returns a validation error for invalid options, theme or generated content.
pub fn passage_content_to_presentation_with_style(
    content: &PassageContent,
    parallel: Option<&PassageContent>,
    theme: &Theme,
    style: &crate::slide_settings::SlideStyle,
    options: &BibleFormatOptions,
) -> Result<Presentation, ContentError> {
    options.validate()?;
    theme.validate()?;
    let title = content.reference_label();
    let mut presentation = Presentation::new(title.clone());
    presentation.theme_id = theme.id.clone();
    let mut tags = vec![
        "bible".to_owned(),
        content.translation_abbreviation.clone(),
        "generated:bible".to_owned(),
    ];
    if let Some(parallel) = parallel {
        tags.push(format!("parallel:{}", parallel.translation_abbreviation));
    }
    presentation.metadata = PresentationMetadata {
        title: title.clone(),
        subtitle: content.translation_name.clone(),
        author: "Scripture".to_owned(),
        description: format!(
            "Bible passage {} from {}",
            content.passage.reference(),
            content.translation_name
        ),
        language: theme_language(&content.translation_abbreviation),
        tags,
    };
    presentation.slides.clear();

    if options.include_reference_slide {
        let mut slide = PresentationSlide::new(title.clone());
        slide.background = Background::Theme;
        let mut title_style = style.top_band_style();
        title_style.font_size = (style.main_size * 0.75).max(36.0);
        slide.elements.push(Element::text(
            title.to_uppercase(),
            Bounds::new(160.0, 260.0, 1600.0, 230.0),
            title_style,
        ));
        let mut subtitle_style = style.bottom_band_style();
        subtitle_style.font_size = (style.bottom_band_size * 1.2).max(22.0);
        let mut subtitle = content.translation_name.clone();
        if let Some(parallel) = parallel {
            subtitle.push_str(" · ");
            subtitle.push_str(&parallel.translation_name);
        }
        if options.include_attribution && !content.attribution.trim().is_empty() {
            subtitle.push('\n');
            subtitle.push_str(content.attribution.trim());
        }
        slide.elements.push(Element::text(
            subtitle,
            Bounds::new(160.0, 560.0, 1600.0, 180.0),
            subtitle_style,
        ));
        presentation.slides.push(slide);
    }

    // Group verses into slides, respecting both verse and character limits.
    let mut chunks: Vec<Vec<&BibleVerse>> = Vec::new();
    let mut current: Vec<&BibleVerse> = Vec::new();
    let mut chars = 0usize;
    for verse in &content.verses {
        let addition = verse.text.chars().count() + 4;
        let would_exceed_verses = current.len() >= options.max_verses_per_slide;
        let would_exceed_chars =
            !current.is_empty() && chars + addition > options.max_characters_per_slide;
        if would_exceed_verses || would_exceed_chars {
            chunks.push(std::mem::take(&mut current));
            chars = 0;
        }
        current.push(verse);
        chars += addition;
    }
    if !current.is_empty() {
        chunks.push(current);
    }

    let top_style = style.top_band_style();
    let main_style = style.main_text_style();
    let bottom_style = style.bottom_band_style();
    let parallel_abbreviation = parallel.map(|parallel| parallel.translation_abbreviation.clone());
    let parallel_verses = parallel.map(|parallel| &parallel.verses);
    let parallel_by_number: std::collections::HashMap<u16, &str> = parallel_verses
        .map(|verses| {
            verses
                .iter()
                .map(|verse| (verse.number, verse.text.as_str()))
                .collect()
        })
        .unwrap_or_default();
    let range_reference = content.passage.reference().to_uppercase();

    for (index, chunk) in chunks.iter().enumerate() {
        let mut slide = PresentationSlide::new(if chunks.len() > 1 {
            format!("{} · {}", content.passage.reference(), index + 1)
        } else {
            content.passage.reference()
        });
        slide.background = Background::Theme;
        if style.show_top_band {
            let top_text = if chunk.len() == 1 {
                format!(
                    "{} {}:{}",
                    content.passage.book, content.passage.chapter, chunk[0].number
                )
            } else {
                format!(
                    "{} {}:{}-{}",
                    content.passage.book,
                    content.passage.chapter,
                    chunk.first().map_or(1, |verse| verse.number),
                    chunk.last().map_or(1, |verse| verse.number)
                )
            };
            let mut top = Element::text(
                top_text.to_uppercase(),
                Bounds::new(80.0, 28.0, 1760.0, 150.0),
                top_style.clone(),
            );
            top.name = "Scripture reference".to_owned();
            slide.elements.push(top);
        }
        let mut main_text = String::new();
        for (position, verse) in chunk.iter().enumerate() {
            if position > 0 {
                main_text.push('\n');
            }
            if options.include_verse_numbers {
                main_text.push_str(&format!("{} ", verse.number));
            }
            main_text.push_str(&verse.text);
            if let Some(parallel_text) = parallel_by_number.get(&verse.number) {
                let abbreviation = parallel_abbreviation.as_deref().unwrap_or("Parallel");
                main_text.push_str(&format!("\n\n[{abbreviation}] {parallel_text}"));
            }
        }
        let mut element = Element::text(
            style.transform_main(&main_text),
            Bounds::new(72.0, 196.0, 1776.0, 700.0),
            main_style.clone(),
        );
        element.name = content.passage.reference();
        slide.elements.push(element);
        if style.show_bottom_band {
            let mut footer = format!(
                "{} ({})",
                content.translation_name, content.translation_abbreviation
            );
            if let Some(parallel) = parallel {
                footer.push_str(&format!(
                    " + {} ({})",
                    parallel.translation_name, parallel.translation_abbreviation
                ));
            }
            let mut bottom = Element::text(
                footer.to_uppercase(),
                Bounds::new(80.0, 914.0, 1760.0, 136.0),
                bottom_style.clone(),
            );
            bottom.name = "Translation".to_owned();
            slide.elements.push(bottom);
        }
        slide.notes = format!(
            "{} · {} · {}",
            range_reference,
            content.reference_label(),
            content.translation_name
        );
        presentation.slides.push(slide);
    }
    if presentation.slides.is_empty() {
        return Err(ContentError::Empty(
            "selected passage produced no slides".to_owned(),
        ));
    }
    presentation.touch();
    presentation.validate()?;
    Ok(presentation)
}

fn theme_language(abbreviation: &str) -> String {
    if abbreviation.eq_ignore_ascii_case("sw") {
        "sw".to_owned()
    } else {
        "en".to_owned()
    }
}

fn str_parse_selection(library: &BibleLibrary) -> Option<String> {
    let book = library.selected_book.as_ref()?;
    let chapter = library.selected_chapter?;
    let start = library.selected_verse?;
    let end = library.selected_end_verse.unwrap_or(start).max(start);
    Some(if start == end {
        format!("{book} {chapter}:{start}")
    } else {
        format!("{book} {chapter}:{start}-{end}")
    })
}

/// Parse helper exposed for callers that want a reference label without
/// constructing a presentation.
impl BibleLibrary {
    /// Current reference without translation abbreviation.
    #[must_use]
    pub fn selected_reference(&self) -> Option<String> {
        str_parse_selection(self)
    }
}

/// Portable Bible package.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BibleTranslationFile {
    /// Format identifier.
    pub format: String,
    /// Format version.
    pub format_version: u32,
    /// Export timestamp.
    pub exported_at: String,
    /// Translation payload.
    pub translation: BibleTranslation,
}

/// Validate a set of translations and unique ids.
///
/// # Errors
///
/// Returns a validation error.
pub fn validate_translations(translations: &[BibleTranslation]) -> Result<(), ContentError> {
    let mut ids = std::collections::HashSet::new();
    for translation in translations {
        translation.validate()?;
        if !ids.insert(translation.id.as_str()) {
            return Err(invalid(format!(
                "duplicate Bible translation id {}",
                translation.id
            )));
        }
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// Bundled public-domain translations
// ---------------------------------------------------------------------------

/// Legacy corpus JSON shape used by the bundled public-domain assets.
#[derive(Deserialize)]
struct BundledBible {
    id: String,
    name: String,
    abbreviation: String,
    books: BTreeMap<String, BTreeMap<String, BTreeMap<String, String>>>,
}

fn bundled_translation(
    json: &str,
    language: &str,
    source_url: &str,
) -> Result<BibleTranslation, ContentError> {
    let parsed: BundledBible = serde_json::from_str(json)?;
    let mut by_name: BTreeMap<String, BibleBook> = BTreeMap::new();
    for (book_name, chapters) in parsed.books {
        let mut chapter_list: Vec<BibleChapter> = chapters
            .into_iter()
            .map(|(chapter_number, verses)| {
                let chapter_number: u16 = chapter_number
                    .parse()
                    .map_err(|_| invalid(format!("invalid chapter number {chapter_number}")))?;
                let mut verse_list: Vec<BibleVerse> = verses
                    .into_iter()
                    .map(|(number, text)| {
                        let number: u16 = number
                            .parse()
                            .map_err(|_| invalid(format!("invalid verse number {number}")))?;
                        Ok(BibleVerse { number, text })
                    })
                    .collect::<Result<Vec<_>, ContentError>>()?;
                verse_list.sort_by_key(|verse| verse.number);
                Ok(BibleChapter {
                    number: chapter_number,
                    verses: verse_list,
                })
            })
            .collect::<Result<Vec<_>, ContentError>>()?;
        chapter_list.sort_by_key(|chapter| chapter.number);
        by_name.insert(
            book_name.clone(),
            BibleBook {
                name: book_name,
                chapters: chapter_list,
            },
        );
    }
    let canonical_name = parsed.name.clone();
    let mut books: Vec<BibleBook> = CANONICAL_BOOKS
        .iter()
        .filter_map(|name| by_name.remove(*name))
        .collect();
    books.extend(by_name.into_values());
    let translation = BibleTranslation {
        id: parsed.id,
        abbreviation: parsed.abbreviation,
        name: parsed.name,
        language: language.to_owned(),
        license: TranslationLicense {
            name: "Public Domain".to_owned(),
            public_domain: true,
            redistribution_allowed: true,
            attribution: format!("{} (public domain). Source: {}", canonical_name, source_url),
            source_url: source_url.to_owned(),
            notes: String::new(),
        },
        complete: true,
        books,
    };
    translation.validate()?;
    Ok(translation)
}

/// Bundled public-domain translations (ASV and BSB).
///
/// The corpus is parsed once per process. These are full 66-book texts
/// redistributed under their public-domain status. Their licence metadata and
/// source URLs are stored with each installed translation.
///
/// # Errors
///
/// Returns a validation error if the embedded assets are malformed.
pub fn bundled_translations() -> Result<Vec<BibleTranslation>, ContentError> {
    static CACHE: OnceLock<Result<Vec<BibleTranslation>, ContentError>> = OnceLock::new();
    CACHE
        .get_or_init(|| {
            let asv = bundled_translation(
                include_str!("../assets/bible/asv.json"),
                "English",
                "https://ebible.org/asv/",
            )?;
            let bsb = bundled_translation(
                include_str!("../assets/bible/bsb.json"),
                "English",
                "https://bereanbible.com/",
            )?;
            Ok(vec![asv, bsb])
        })
        .clone()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::presentation::builtin_themes;

    fn small_translation() -> BibleTranslation {
        BibleTranslation {
            id: "bible-test".to_owned(),
            abbreviation: "TST".to_owned(),
            name: "Test Translation".to_owned(),
            language: "English".to_owned(),
            license: TranslationLicense {
                name: "Public Domain".to_owned(),
                public_domain: true,
                redistribution_allowed: true,
                attribution: "Test Translation (public domain)".to_owned(),
                source_url: "https://example.invalid/test".to_owned(),
                notes: String::new(),
            },
            complete: false,
            books: vec![
                BibleBook {
                    name: "John".to_owned(),
                    chapters: vec![BibleChapter {
                        number: 3,
                        verses: vec![
                            BibleVerse {
                                number: 16,
                                text: "For God so loved the world.".to_owned(),
                            },
                            BibleVerse {
                                number: 17,
                                text: "For God sent not his Son.".to_owned(),
                            },
                            BibleVerse {
                                number: 18,
                                text: "He that believeth is not condemned.".to_owned(),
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
                                text: "The Lord is my shepherd.".to_owned(),
                            },
                            BibleVerse {
                                number: 2,
                                text: "He maketh me to lie down.".to_owned(),
                            },
                        ],
                    }],
                },
            ],
        }
    }

    #[test]
    fn passage_selection_and_ranges_validate() {
        let mut library = BibleLibrary::new(vec![small_translation()]).expect("library");
        assert_eq!(library.selected_reference().as_deref(), Some("John 3:16"));
        library
            .select_passage(None, None, None, Some(16), Some(17))
            .expect("range");
        let content = library.selected_content().expect("content");
        assert_eq!(content.verses.len(), 2);
        assert_eq!(content.reference_label(), "John 3:16-17 (TST)");
        assert!(content.text(true).contains("16 For God"));
        assert!(
            library
                .select_passage(None, Some("Psalms"), None, None, None)
                .is_ok()
        );
        assert_eq!(library.selected_reference().as_deref(), Some("Psalms 23:1"));
        assert!(
            library
                .select_passage(None, None, None, Some(1), Some(99))
                .is_err()
        );
        assert!(
            library
                .select_passage(None, Some("Missing"), None, None, None)
                .is_err()
        );
    }

    #[test]
    fn switching_translations_preserves_or_falls_back() {
        let mut other = small_translation();
        other.id = "bible-other".to_owned();
        other.abbreviation = "OTH".to_owned();
        other.books.retain(|book| book.name == "Psalms");
        let mut library = BibleLibrary::new(vec![small_translation(), other]).expect("library");
        library
            .select_passage(None, None, None, Some(17), None)
            .expect("select");
        // John does not exist in the other translation: fall back to Psalms.
        library.select_translation("bible-other").expect("switch");
        assert_eq!(library.selected_book.as_deref(), Some("Psalms"));
        assert_eq!(library.selected_chapter, Some(23));
        // Switching back keeps the fallback passage because it exists.
        library
            .select_translation("bible-test")
            .expect("switch back");
        assert_eq!(library.selected_reference().as_deref(), Some("Psalms 23:1"));
    }

    #[test]
    fn search_scopes_and_limit() {
        let mut other = small_translation();
        other.id = "bible-other".to_owned();
        other.abbreviation = "OTH".to_owned();
        other.books[0].chapters[0].verses[1].text = "For God so loved the world again.".to_owned();
        let library = BibleLibrary::new(vec![small_translation(), other]).expect("library");
        let active = library
            .search("loved", BibleSearchScope::ActiveTranslation, 10)
            .expect("search");
        assert_eq!(active.len(), 1);
        let all = library
            .search("loved", BibleSearchScope::AllTranslations, 10)
            .expect("search all");
        assert_eq!(all.len(), 3);
        let limited = library
            .search("the", BibleSearchScope::AllTranslations, 2)
            .expect("search limited");
        assert_eq!(limited.len(), 2);
    }

    #[test]
    fn passage_formatting_creates_reference_and_chunk_slides() {
        let mut library = BibleLibrary::new(vec![small_translation()]).expect("library");
        library
            .select_passage(None, None, None, Some(16), Some(18))
            .expect("range");
        let theme = &builtin_themes()[0];
        let options = BibleFormatOptions {
            max_verses_per_slide: 2,
            ..BibleFormatOptions::default()
        };
        let presentation = library
            .passage_to_presentation(theme, &options)
            .expect("presentation");
        // Default conversion has no reference title slide. The explicit
        // max_verses_per_slide=2 grouping produces two slides for three verses.
        assert_eq!(presentation.slides.len(), 2);
        assert_eq!(presentation.metadata.title, "John 3:16-18 (TST)");
        assert!(
            presentation.slides[0]
                .elements
                .iter()
                .filter_map(|element| match &element.kind {
                    crate::presentation::ElementKind::Text(text) => Some(text.content.as_str()),
                    _ => None,
                })
                .any(|content| content.to_lowercase().contains("test translation"))
        );
        let main = presentation.slides[0]
            .elements
            .iter()
            .find(|element| element.name == "John 3:16-18")
            .expect("main band");
        let crate::presentation::ElementKind::Text(text) = &main.kind else {
            panic!("main band must be text");
        };
        assert!(text.content.contains("For God"));
        assert!(!presentation.slides[0].notes.is_empty());
    }

    #[test]
    fn licence_restrictions_gate_export() {
        let restricted = BibleTranslation {
            license: TranslationLicense {
                name: "Proprietary permission".to_owned(),
                public_domain: false,
                redistribution_allowed: false,
                attribution: "Used by permission".to_owned(),
                source_url: String::new(),
                notes: String::new(),
            },
            ..small_translation()
        };
        let library = BibleLibrary::new(vec![restricted]).expect("library");
        assert!(matches!(
            library.export_translation("bible-test"),
            Err(ContentError::License(_))
        ));
        let public = BibleLibrary::new(vec![small_translation()]).expect("library");
        let json = public.export_translation("bible-test").expect("export");
        assert!(json.contains(BIBLE_FORMAT));
    }

    #[test]
    fn import_rejects_bad_package_and_duplicates() {
        let mut library = BibleLibrary::new(vec![small_translation()]).expect("library");
        let package = BibleTranslationFile {
            format: BIBLE_FORMAT.to_owned(),
            format_version: BIBLE_FORMAT_VERSION,
            exported_at: crate::presentation::now_utc(),
            translation: {
                let mut t = small_translation();
                t.id = "bible-imported".to_owned();
                t
            },
        };
        let json = serde_json::to_string(&package).expect("json");
        assert_eq!(
            library.install_translation(&json).expect("install"),
            "bible-imported"
        );
        assert_eq!(library.translations.len(), 2);
        assert!(matches!(
            library.install_translation(&json),
            Err(ContentError::Conflict(_))
        ));
        let bad = json.replace(BIBLE_FORMAT, "wrong");
        assert!(matches!(
            library.install_translation(&bad),
            Err(ContentError::Unsupported(_))
        ));
    }

    #[test]
    fn bundled_public_domain_translations_load_complete_canon() {
        let translations = bundled_translations().expect("bundled");
        assert!(translations.len() >= 2);
        for translation in translations {
            assert_eq!(translation.books.len(), 66, "{}", translation.name);
            assert!(translation.license.public_domain);
            assert!(translation.license.may_redistribute());
            assert!(translation.books.iter().any(|book| book.name == "John"));
            assert!(translation.verse("John", 3, 16).is_some());
        }
    }
}
