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

/// Old Testament books in canonical order (39 books).
pub const OLD_TESTAMENT_BOOKS: [&str; 39] = [
    "Genesis", "Exodus", "Leviticus", "Numbers", "Deuteronomy", "Joshua", "Judges", "Ruth",
    "1 Samuel", "2 Samuel", "1 Kings", "2 Kings", "1 Chronicles", "2 Chronicles", "Ezra",
    "Nehemiah", "Esther", "Job", "Psalms", "Proverbs", "Ecclesiastes", "Song of Solomon",
    "Isaiah", "Jeremiah", "Lamentations", "Ezekiel", "Daniel", "Hosea", "Joel", "Amos",
    "Obadiah", "Jonah", "Micah", "Nahum", "Habakkuk", "Zephaniah", "Haggai", "Zechariah",
    "Malachi",
];

/// New Testament books in canonical order (27 books).
pub const NEW_TESTAMENT_BOOKS: [&str; 27] = [
    "Matthew", "Mark", "Luke", "John", "Acts", "Romans", "1 Corinthians", "2 Corinthians",
    "Galatians", "Ephesians", "Philippians", "Colossians", "1 Thessalonians",
    "2 Thessalonians", "1 Timothy", "2 Timothy", "Titus", "Philemon", "Hebrews", "James",
    "1 Peter", "2 Peter", "1 John", "2 John", "3 John", "Jude", "Revelation",
];

/// Canonical chapter count for each of the 66 books, mirroring the legacy
/// inline Bible browser.
#[must_use]
pub fn chapter_count(book: &str) -> u16 {
    match book {
        "Genesis" => 50,
        "Exodus" => 40,
        "Leviticus" => 27,
        "Numbers" => 36,
        "Deuteronomy" => 34,
        "Joshua" => 24,
        "Judges" => 21,
        "Ruth" => 4,
        "1 Samuel" => 31,
        "2 Samuel" => 24,
        "1 Kings" => 22,
        "2 Kings" => 25,
        "1 Chronicles" => 29,
        "2 Chronicles" => 36,
        "Ezra" => 10,
        "Nehemiah" => 13,
        "Esther" => 10,
        "Job" => 42,
        "Psalms" | "Psalm" => 150,
        "Proverbs" => 31,
        "Ecclesiastes" => 12,
        "Song of Solomon" => 8,
        "Isaiah" => 66,
        "Jeremiah" => 52,
        "Lamentations" => 5,
        "Ezekiel" => 48,
        "Daniel" => 12,
        "Hosea" => 14,
        "Joel" => 3,
        "Amos" => 9,
        "Obadiah" => 1,
        "Jonah" => 4,
        "Micah" => 7,
        "Nahum" => 3,
        "Habakkuk" => 3,
        "Zephaniah" => 3,
        "Haggai" => 2,
        "Zechariah" => 14,
        "Malachi" => 4,
        "Matthew" => 28,
        "Mark" => 16,
        "Luke" => 24,
        "John" => 21,
        "Acts" => 28,
        "Romans" => 16,
        "1 Corinthians" => 16,
        "2 Corinthians" => 13,
        "Galatians" => 6,
        "Ephesians" => 6,
        "Philippians" => 4,
        "Colossians" => 4,
        "1 Thessalonians" => 5,
        "2 Thessalonians" => 3,
        "1 Timothy" => 6,
        "2 Timothy" => 4,
        "Titus" => 3,
        "Philemon" => 1,
        "Hebrews" => 13,
        "James" => 5,
        "1 Peter" => 5,
        "2 Peter" => 3,
        "1 John" => 5,
        "2 John" => 1,
        "3 John" => 1,
        "Jude" => 1,
        "Revelation" => 22,
        _ => 1,
    }
}

/// Whether a book belongs to the New Testament.
#[must_use]
pub fn is_new_testament_book(book: &str) -> bool {
    NEW_TESTAMENT_BOOKS
        .iter()
        .any(|candidate| candidate.eq_ignore_ascii_case(book.trim()))
}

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

/// Distribution status of a catalogue translation.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BibleCatalogStatus {
    /// Text is verified for redistribution and ships with the application.
    Bundled,
    /// Catalogue entry only; the operator may install a locally licensed copy.
    LocalOnly,
}

impl BibleCatalogStatus {
    /// Operator-facing label.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Bundled => "Bundled",
            Self::LocalOnly => "Local-only",
        }
    }

    /// Whether a bundled copy is available from this build.
    #[must_use]
    pub const fn is_bundled(self) -> bool {
        matches!(self, Self::Bundled)
    }
}

/// One verified entry in the manifest-driven Bible catalogue.
///
/// The catalogue mirrors the 14 translations from the legacy application's
/// `manifest.json`. Only translations whose licence permits redistribution and
/// whose text has been verified are bundled; the remaining entries document
/// the translation and its licensing so operators can install a locally
/// licensed copy without the application silently shipping restricted text.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BibleCatalogEntry {
    /// Stable identifier matching the legacy manifest and translation packages.
    pub id: String,
    /// Display name.
    pub name: String,
    /// Abbreviation shown in selectors.
    pub abbreviation: String,
    /// Language label.
    pub language: String,
    /// Legacy manifest file name.
    pub file_name: String,
    /// Licence declaration.
    pub license: TranslationLicense,
    /// Packaging status.
    pub status: BibleCatalogStatus,
}

impl BibleCatalogEntry {
    /// Whether this build can bundle the translation text.
    #[must_use]
    pub fn bundled(&self) -> bool {
        self.status.is_bundled()
    }

    /// Whether the licence permits redistribution in exports.
    #[must_use]
    pub fn redistributable(&self) -> bool {
        self.license.may_redistribute()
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
        if needle.is_empty() || limit == 0 {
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
            // 1. Passage reference pattern, for example `John 3:16`,
            // `1 John 4:8` or `Psalm 23:1-6` (mirrors the legacy search).
            if let Some((book, chapter, start_verse, end_verse)) =
                parse_reference_query(&needle, translation)
                && let Some(target) = translation.book(&book)
                && let Some(target_chapter) = target
                    .chapters
                    .iter()
                    .find(|entry| entry.number == chapter)
            {
                for verse in &target_chapter.verses {
                    if verse.number < start_verse || verse.number > end_verse {
                        continue;
                    }
                    hits.push(search_hit(translation, &target.name, chapter, verse));
                    if hits.len() >= limit {
                        return Ok(hits);
                    }
                }
                if !hits.is_empty() {
                    return Ok(hits);
                }
            }

            // 2. Keyword search across verse text and localized/canonical
            // references, returning at most `limit` hits.
            for book in &translation.books {
                let localized = crate::bible_language::localized_book_name(
                    &book.name,
                    &translation.id,
                    &translation.name,
                    &translation.abbreviation,
                );
                for chapter in &book.chapters {
                    for verse in &chapter.verses {
                        let full_ref = format!(
                            "{} {}:{} {} {}:{}",
                            book.name, chapter.number, verse.number, localized, chapter.number, verse.number
                        )
                        .to_lowercase();
                        if verse.text.to_lowercase().contains(&needle)
                            || full_ref.contains(&needle)
                        {
                            hits.push(search_hit(translation, &book.name, chapter.number, verse));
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
        self.install_translation_value(package.translation)
    }

    /// Validate and install an already-parsed translation value.
    ///
    /// # Errors
    ///
    /// Returns a validation or conflict error.
    pub fn install_translation_value(
        &mut self,
        translation: BibleTranslation,
    ) -> Result<String, ContentError> {
        translation.validate()?;
        if self
            .translations
            .iter()
            .any(|entry| entry.id == translation.id)
        {
            return Err(ContentError::Conflict(format!(
                "Bible translation {} is already installed",
                translation.id
            )));
        }
        let id = translation.id.clone();
        self.translations.push(translation);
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

fn search_hit(
    translation: &BibleTranslation,
    book: &str,
    chapter: u16,
    verse: &BibleVerse,
) -> BibleSearchHit {
    BibleSearchHit {
        translation_id: translation.id.clone(),
        translation_abbreviation: translation.abbreviation.clone(),
        book: book.to_owned(),
        chapter,
        verse: verse.number,
        text: verse.text.clone(),
    }
}

/// Parse a passage-reference search query such as `John 3:16` or
/// `Psalm 23:1-6`. Returns the canonical book, chapter and inclusive verse
/// range.
fn parse_reference_query(
    query: &str,
    translation: &BibleTranslation,
) -> Option<(String, u16, u16, u16)> {
    let trimmed = query.trim();
    let mut candidate = trimmed;
    let mut split = None;
    while let Some((left, right)) = candidate.rsplit_once(char::is_whitespace) {
        let left = left.trim();
        let right = right.trim();
        if !left.is_empty() && parse_chapter_verses(right).is_some() {
            split = Some((left, parse_chapter_verses(right)?));
            break;
        }
        candidate = left;
    }
    let (raw_book, (chapter, start_verse, end_verse)) = split?;
    let canonical = crate::bible_language::canonical_book_name(
        raw_book,
        &translation.id,
        &translation.name,
        &translation.abbreviation,
    );
    let normalized = crate::bible_language::normalize_book_name(&canonical);
    let raw_lower = raw_book.to_lowercase();
    let matched = translation
        .books
        .iter()
        .find(|book| {
            let localized = crate::bible_language::localized_book_name(
                &book.name,
                &translation.id,
                &translation.name,
                &translation.abbreviation,
            );
            book.name.eq_ignore_ascii_case(&normalized)
                || book.name.eq_ignore_ascii_case(raw_book)
                || localized.eq_ignore_ascii_case(raw_book)
                || book.name.to_lowercase().starts_with(&raw_lower)
        })
        .map(|book| book.name.clone())
        .or_else(|| {
            CANONICAL_BOOKS
                .iter()
                .any(|book| book.eq_ignore_ascii_case(&normalized))
                .then_some(normalized)
        })?;
    Some((matched, chapter, start_verse, end_verse))
}

fn parse_chapter_verses(token: &str) -> Option<(u16, u16, u16)> {
    let (chapter_part, verse_part) = match token.split_once(':') {
        Some((chapter, verses)) => (chapter, Some(verses)),
        None => (token, None),
    };
    if chapter_part.is_empty() || !chapter_part.chars().all(|c| c.is_ascii_digit()) {
        return None;
    }
    let chapter: u16 = chapter_part.parse().ok()?;
    let (start_verse, end_verse) = match verse_part {
        Some(verses) => {
            let (start, end) = verses
                .split_once(['-', '–'])
                .map_or((verses, verses), |(start, end)| (start, end));
            if start.is_empty() || !start.chars().all(|c| c.is_ascii_digit()) {
                return None;
            }
            if !end.is_empty() && !end.chars().all(|c| c.is_ascii_digit()) {
                return None;
            }
            let start: u16 = start.parse().ok()?;
            let end: u16 = end.parse().unwrap_or(start);
            (start, end.max(start))
        }
        None => (1, u16::MAX),
    };
    Some((chapter, start_verse, end_verse))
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
            main_text,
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
    crate::workspace::restyle_generated_presentation(&mut presentation, style);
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
// Template catalogue and bundled public-domain translations
// ---------------------------------------------------------------------------

/// Legacy corpus JSON shape used by the bundled public-domain assets.
#[derive(Deserialize)]
struct BundledBible {
    id: String,
    name: String,
    abbreviation: String,
    books: BTreeMap<String, BTreeMap<String, BTreeMap<String, String>>>,
}

fn bundled_licensed_license(holder: &str, source_url: &str) -> TranslationLicense {
    TranslationLicense {
        name: "Bundled offline (licensed)".to_owned(),
        public_domain: false,
        redistribution_allowed: false,
        attribution: holder.to_owned(),
        source_url: source_url.to_owned(),
        notes: "Bundled offline with the application. Redistribution/export is disabled by the licence declaration.".to_owned(),
    }
}

fn catalog_entry(
    id: &str,
    name: &str,
    abbreviation: &str,
    language: &str,
    file_name: &str,
    license: TranslationLicense,
    status: BibleCatalogStatus,
) -> BibleCatalogEntry {
    BibleCatalogEntry {
        id: id.to_owned(),
        name: name.to_owned(),
        abbreviation: abbreviation.to_owned(),
        language: language.to_owned(),
        file_name: file_name.to_owned(),
        license,
        status,
    }
}

fn build_bible_catalog() -> Vec<BibleCatalogEntry> {
    let asv_license = TranslationLicense {
        name: "Public Domain".to_owned(),
        public_domain: true,
        redistribution_allowed: true,
        attribution: "American Standard Version (public domain). Source: https://ebible.org/asv/"
            .to_owned(),
        source_url: "https://ebible.org/asv/".to_owned(),
        notes: "Verified public-domain full canon; bundled for offline use.".to_owned(),
    };
    let kjv_license = TranslationLicense {
        name: "Public domain outside the United Kingdom (Crown copyright in the UK)".to_owned(),
        public_domain: false,
        redistribution_allowed: false,
        attribution: "King James Version. Public domain in most jurisdictions; Crown copyright applies in the United Kingdom.".to_owned(),
        source_url: String::new(),
        notes: "Bundled offline with the application. Export/redistribution is disabled because distribution terms vary by jurisdiction.".to_owned(),
    };
    vec![
        catalog_entry(
            "bible-swahili-suv",
            "Biblia Takatifu (SUV - Swahili Union Version)",
            "SUV",
            "Swahili",
            "swahili-suv.json",
            bundled_licensed_license(
                "Swahili Union Version © Bible Society of Tanzania.",
                "https://www.biblesociety.or.tz/",
            ),
            BibleCatalogStatus::Bundled,
        ),
        catalog_entry(
            "bible-swahili-rsuv",
            "Biblia Habari Njema (RSUV - Swahili)",
            "RSUV",
            "Swahili",
            "swahili-rsuv.json",
            bundled_licensed_license(
                "Biblia Habari Njema © Bible Society of Tanzania / United Bible Societies.",
                "https://www.biblesociety.or.tz/",
            ),
            BibleCatalogStatus::Bundled,
        ),
        catalog_entry(
            "bible-eng-amp",
            "Amplified Bible",
            "AMP",
            "English",
            "eng-amp.json",
            bundled_licensed_license(
                "Amplified Bible © The Lockman Foundation.",
                "https://www.lockman.org/",
            ),
            BibleCatalogStatus::Bundled,
        ),
        catalog_entry(
            "bible-eng-niv",
            "New International Version",
            "NIV",
            "English",
            "eng-niv.json",
            bundled_licensed_license(
                "New International Version © Biblica, Inc.",
                "https://www.biblica.com/",
            ),
            BibleCatalogStatus::Bundled,
        ),
        catalog_entry(
            "bible-eng-nkjv",
            "New King James Version",
            "NKJV",
            "English",
            "eng-nkjv.json",
            bundled_licensed_license(
                "New King James Version © Thomas Nelson.",
                "https://www.thomasnelson.com/",
            ),
            BibleCatalogStatus::Bundled,
        ),
        catalog_entry(
            "bible-eng-esv",
            "English Standard Version",
            "ESV",
            "English",
            "eng-esv.json",
            bundled_licensed_license(
                "English Standard Version © Crossway.",
                "https://www.crossway.org/",
            ),
            BibleCatalogStatus::Bundled,
        ),
        catalog_entry(
            "bible-eng-nlt",
            "New Living Translation",
            "NLT",
            "English",
            "eng-nlt.json",
            bundled_licensed_license(
                "New Living Translation © Tyndale House Foundation.",
                "https://www.tyndale.com/",
            ),
            BibleCatalogStatus::Bundled,
        ),
        catalog_entry(
            "bible-eng-kjv",
            "King James Version",
            "KJV",
            "English",
            "eng-kjv.json",
            kjv_license,
            BibleCatalogStatus::Bundled,
        ),
        catalog_entry(
            "bible-eng-nasb",
            "New American Standard Bible",
            "NASB",
            "English",
            "eng-nasb.json",
            bundled_licensed_license(
                "New American Standard Bible © The Lockman Foundation.",
                "https://www.lockman.org/",
            ),
            BibleCatalogStatus::Bundled,
        ),
        catalog_entry(
            "bible-eng-tpt",
            "The Passion Translation",
            "TPT",
            "English",
            "eng-tpt.json",
            bundled_licensed_license(
                "The Passion Translation © BroadStreet Publishing.",
                "https://www.broadstreetpublishing.com/",
            ),
            BibleCatalogStatus::Bundled,
        ),
        catalog_entry(
            "bible-eng-gnt",
            "Good News Translation",
            "GNT",
            "English",
            "eng-gnt.json",
            bundled_licensed_license(
                "Good News Translation © American Bible Society.",
                "https://www.americanbible.org/",
            ),
            BibleCatalogStatus::Bundled,
        ),
        catalog_entry(
            "bible-eng-asv",
            "American Standard Version",
            "ASV",
            "English",
            "eng-asv.json",
            asv_license,
            BibleCatalogStatus::Bundled,
        ),
        catalog_entry(
            "bible-eng-rsv",
            "Revised Standard Version",
            "RSV",
            "English",
            "eng-rsv.json",
            bundled_licensed_license(
                "Revised Standard Version © National Council of the Churches of Christ in the USA.",
                "https://www.ncccusa.org/",
            ),
            BibleCatalogStatus::Bundled,
        ),
        catalog_entry(
            "bible-eng-tlb",
            "The Living Bible",
            "TLB",
            "English",
            "eng-tlb.json",
            bundled_licensed_license(
                "The Living Bible © Tyndale House Foundation.",
                "https://www.tyndale.com/",
            ),
            BibleCatalogStatus::Bundled,
        ),
    ]
}

/// The verified 14-entry Bible catalogue from the legacy manifest.
///
/// Only entries with [`BibleCatalogStatus::Bundled`] ship text with this
/// build. Every other entry is a local-only catalogue record carrying licence
/// metadata so operators can import a licensed copy deliberately.
#[must_use]
pub fn bible_catalog() -> &'static [BibleCatalogEntry] {
    static CATALOG: OnceLock<Vec<BibleCatalogEntry>> = OnceLock::new();
    CATALOG.get_or_init(build_bible_catalog)
}

/// Look up one catalogue entry by identifier.
#[must_use]
pub fn bible_catalog_entry(id: &str) -> Option<&'static BibleCatalogEntry> {
    bible_catalog().iter().find(|entry| entry.id == id)
}

fn parse_bundled_translation(
    json: &str,
    language: &str,
    license: TranslationLicense,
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
        license,
        complete: true,
        books,
    };
    translation.validate()?;
    Ok(translation)
}

/// Bundled offline translations matching the Electron manifest's 14 default
/// versions (12 English plus 2 Swahili).
///
/// The corpus is parsed once per process. All fourteen manifest translations
/// are installed by default and available offline. Licence metadata remains
/// attached so exports stay gated for rights-restricted texts.
///
/// # Errors
///
/// Returns a validation error if the embedded assets are malformed.
pub fn bundled_translations() -> Result<Vec<BibleTranslation>, ContentError> {
    static CACHE: OnceLock<Result<Vec<BibleTranslation>, ContentError>> = OnceLock::new();
    CACHE
        .get_or_init(|| {
            let assets = [
                ("bible-swahili-suv", include_str!("../assets/bible/swahili-suv.json"), "Swahili"),
                ("bible-swahili-rsuv", include_str!("../assets/bible/swahili-rsuv.json"), "Swahili"),
                ("bible-eng-amp", include_str!("../assets/bible/eng-amp.json"), "English"),
                ("bible-eng-niv", include_str!("../assets/bible/eng-niv.json"), "English"),
                ("bible-eng-nkjv", include_str!("../assets/bible/eng-nkjv.json"), "English"),
                ("bible-eng-esv", include_str!("../assets/bible/eng-esv.json"), "English"),
                ("bible-eng-nlt", include_str!("../assets/bible/eng-nlt.json"), "English"),
                ("bible-eng-kjv", include_str!("../assets/bible/eng-kjv.json"), "English"),
                ("bible-eng-nasb", include_str!("../assets/bible/eng-nasb.json"), "English"),
                ("bible-eng-tpt", include_str!("../assets/bible/eng-tpt.json"), "English"),
                ("bible-eng-gnt", include_str!("../assets/bible/eng-gnt.json"), "English"),
                ("bible-eng-asv", include_str!("../assets/bible/eng-asv.json"), "English"),
                ("bible-eng-rsv", include_str!("../assets/bible/eng-rsv.json"), "English"),
                ("bible-eng-tlb", include_str!("../assets/bible/eng-tlb.json"), "English"),
            ];
            let mut translations = Vec::with_capacity(assets.len());
            for (id, json, language) in assets {
                let license = bible_catalog_entry(id)
                    .map(|entry| entry.license.clone())
                    .ok_or_else(|| invalid(format!("missing bundled licence metadata for {id}")))?;
                translations.push(parse_bundled_translation(json, language, license)?);
            }
            Ok(translations)
        })
        .clone()
}

/// Whether this build ships the translation text for `id`.
///
/// All 14 manifest catalogue entries are bundled; custom imports are not.
#[must_use]
pub fn is_bundled_translation_id(id: &str) -> bool {
    bible_catalog_entry(id).is_some_and(BibleCatalogEntry::bundled)
}

/// Find one bundled translation by identifier.
///
/// # Errors
///
/// Returns a validation error if the embedded assets are malformed.
pub fn bundled_translation_by_id(id: &str) -> Result<Option<BibleTranslation>, ContentError> {
    Ok(bundled_translations()?
        .into_iter()
        .find(|translation| translation.id == id))
}

/// Licence metadata attached to locally imported custom translations whose
/// redistribution terms were not supplied. They are usable on this machine
/// only; project export is blocked until a verified package replaces them.
fn custom_import_license() -> TranslationLicense {
    TranslationLicense {
        name: "Local import — licence not supplied".to_owned(),
        public_domain: false,
        redistribution_allowed: false,
        attribution: "Imported locally by the operator; licence and attribution were not supplied."
            .to_owned(),
        source_url: String::new(),
        notes: "Local-only custom translation. Redistribution/export is disabled unless a verified package is installed.".to_owned(),
    }
}

/// Clean a file name into a default translation name.
#[must_use]
pub fn clean_import_file_stem(file_name: &str) -> String {
    let base = std::path::Path::new(file_name)
        .file_stem()
        .and_then(|stem| stem.to_str())
        .unwrap_or(file_name);
    base.replace(['_', '-'], " ").trim().to_owned()
}

/// Parse JSON or XML Bible content using the legacy import rules.
///
/// Supports `live-psalm-bible` packages, raw `{ translation, abbreviation,
/// books }` JSON, raw book-map JSON and Zefania/OpenSong/generic XML. Custom
/// translations receive local-only licence metadata and are never silently
/// marked redistributable.
///
/// # Errors
///
/// Returns an unsupported, invalid or serialization error when the content
/// cannot be parsed into a valid translation.
pub fn parse_bible_import_content(
    content: &str,
    file_name: &str,
    name_override: &str,
    abbreviation_override: &str,
) -> Result<BibleTranslation, ContentError> {
    let clean_content = content.trim_start_matches('\u{feff}').trim();
    let file_stem = clean_import_file_stem(file_name);
    let fallback_name = if file_stem.is_empty() {
        "Imported XML Bible".to_owned()
    } else {
        file_stem
    };
    if clean_content.starts_with('<') {
        let abbr_fallback = if abbreviation_override.trim().is_empty() {
            let derived: String = name_override
                .trim()
                .chars()
                .take(4)
                .collect::<String>()
                .to_uppercase();
            if derived.is_empty() {
                fallback_name
                    .chars()
                    .take(4)
                    .collect::<String>()
                    .to_uppercase()
            } else {
                derived
            }
        } else {
            abbreviation_override.trim().to_owned()
        };
        return parse_xml_bible(clean_content, name_override.trim(), &abbr_fallback, &fallback_name);
    }
    let value: serde_json::Value = serde_json::from_str(clean_content)?;
    if value.get("format").and_then(serde_json::Value::as_str) == Some(BIBLE_FORMAT) {
        let package: BibleTranslationFile = serde_json::from_value(value)?;
        package.translation.validate()?;
        return Ok(package.translation);
    }
    parse_legacy_json_bible(&value, &fallback_name, name_override, abbreviation_override)
}

fn parse_legacy_json_bible(
    value: &serde_json::Value,
    file_stem: &str,
    name_override: &str,
    abbreviation_override: &str,
) -> Result<BibleTranslation, ContentError> {
    let object = value
        .as_object()
        .ok_or_else(|| invalid("Bible JSON must be an object of books or a translation object"))?;
    let name = if !name_override.trim().is_empty() {
        name_override.trim().to_owned()
    } else {
        object
            .get("translation")
            .and_then(serde_json::Value::as_str)
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(ToOwned::to_owned)
            .unwrap_or_else(|| file_stem.to_owned())
    };
    let abbreviation = if !abbreviation_override.trim().is_empty() {
        abbreviation_override.trim().to_owned()
    } else {
        object
            .get("abbreviation")
            .and_then(serde_json::Value::as_str)
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(ToOwned::to_owned)
            .unwrap_or_else(|| "CUSTOM".to_owned())
    };
    let books_value = object.get("books").unwrap_or(value);
    let books_object = books_value
        .as_object()
        .ok_or_else(|| invalid("Bible JSON books must be an object keyed by book name"))?;
    let mut books = Vec::new();
    for (book_name, chapters_value) in books_object {
        let chapters_object = chapters_value.as_object().ok_or_else(|| {
            invalid(format!("Bible JSON book {book_name} must be an object of chapters"))
        })?;
        let mut chapters = Vec::new();
        for (chapter_key, verses_value) in chapters_object {
            let chapter_number: u16 = chapter_key
                .trim()
                .parse()
                .map_err(|_| invalid(format!("invalid chapter number {chapter_key} in {book_name}")))?;
            let verses_object = verses_value.as_object().ok_or_else(|| {
                invalid(format!(
                    "Bible JSON {book_name} {chapter_number} must be an object of verses"
                ))
            })?;
            let mut verses = Vec::new();
            for (verse_key, text_value) in verses_object {
                let verse_number: u16 = verse_key
                    .trim()
                    .parse()
                    .map_err(|_| invalid(format!("invalid verse number {verse_key} in {book_name} {chapter_number}")))?;
                let text = match text_value {
                    serde_json::Value::String(text) => text.trim().to_owned(),
                    serde_json::Value::Number(number) => number.to_string(),
                    _ => String::new(),
                };
                if !text.is_empty() {
                    verses.push(BibleVerse {
                        number: verse_number,
                        text,
                    });
                }
            }
            verses.sort_by_key(|verse| verse.number);
            if !verses.is_empty() {
                chapters.push(BibleChapter {
                    number: chapter_number,
                    verses,
                });
            }
        }
        chapters.sort_by_key(|chapter| chapter.number);
        if !chapters.is_empty() {
            books.push(BibleBook {
                name: crate::bible_language::normalize_book_name(book_name),
                chapters,
            });
        }
    }
    if books.is_empty() {
        return Err(invalid("Bible JSON contains no books or verses"));
    }
    books.sort_by_key(|book| {
        CANONICAL_BOOKS
            .iter()
            .position(|name| name.eq_ignore_ascii_case(&book.name))
            .unwrap_or(usize::MAX)
    });
    let complete = books.len() == 66;
    let translation = BibleTranslation {
        id: crate::presentation::new_id("bible"),
        abbreviation,
        name,
        language: String::new(),
        license: custom_import_license(),
        complete,
        books,
    };
    let mut translation = translation;
    if translation.language.trim().is_empty() {
        translation.language = crate::bible_language::bible_language_group(
            &translation.name,
            &translation.abbreviation,
            &translation.id,
        )
        .label()
        .to_owned();
    }
    translation.validate()?;
    Ok(translation)
}

#[derive(Debug, Default)]
struct XmlNode {
    name: String,
    attrs: BTreeMap<String, String>,
    text: String,
    children: Vec<XmlNode>,
}

impl XmlNode {
    fn attr(&self, names: &[&str]) -> Option<&str> {
        names
            .iter()
            .find_map(|name| self.attrs.get(*name).map(String::as_str))
            .filter(|value| !value.trim().is_empty())
    }

    fn full_text(&self) -> String {
        let mut text = self.text.clone();
        for child in &self.children {
            text.push(' ');
            text.push_str(&child.full_text());
        }
        text.split_whitespace().collect::<Vec<_>>().join(" ")
    }

    fn is_book(&self) -> bool {
        matches!(self.name.as_str(), "B" | "BIBLEBOOK" | "BOOK")
            || (self.name == "DIV"
                && self
                    .attrs
                    .get("type")
                    .is_some_and(|value| value.eq_ignore_ascii_case("book")))
    }

    fn is_chapter(&self) -> bool {
        matches!(self.name.as_str(), "CHAPTER" | "C")
            || (self.name == "DIV"
                && self
                    .attrs
                    .get("type")
                    .is_some_and(|value| value.eq_ignore_ascii_case("chapter")))
    }

    fn is_verse(&self) -> bool {
        matches!(self.name.as_str(), "VERS" | "V" | "VERSE")
    }

    fn collect_descendants<'a>(&'a self, output: &mut Vec<&'a XmlNode>) {
        for child in &self.children {
            output.push(child);
            child.collect_descendants(output);
        }
    }
}

fn escape_bare_ampersands(xml: &str) -> String {
    let mut result = String::with_capacity(xml.len());
    let bytes = xml.as_bytes();
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] == b'&' {
            let rest = &xml[index + 1..];
            let mut escaped = false;
            if let Some(semicolon) = rest.find(';') {
                let entity = &rest[..semicolon];
                if matches!(entity, "amp" | "lt" | "gt" | "quot" | "apos")
                    || entity
                        .strip_prefix('#')
                        .is_some_and(|number| {
                            number
                                .strip_prefix(['x', 'X'])
                                .map_or_else(
                                    || !number.is_empty() && number.chars().all(|c| c.is_ascii_digit()),
                                    |hex| !hex.is_empty() && hex.chars().all(|c| c.is_ascii_hexdigit()),
                                )
                        })
                {
                    escaped = true;
                }
            }
            if !escaped {
                result.push_str("&amp;");
                index += 1;
                continue;
            }
        }
        let ch = xml[index..].chars().next().expect("valid char boundary");
        result.push(ch);
        index += ch.len_utf8();
    }
    result
}

fn parse_xml_tree(xml: &str) -> Result<XmlNode, ContentError> {
    use quick_xml::XmlVersion;
    use quick_xml::events::Event;
    use quick_xml::reader::Reader;

    let cleaned = escape_bare_ampersands(xml.trim_start_matches('\u{feff}').trim());
    let mut reader = Reader::from_str(&cleaned);
    reader.config_mut().allow_dangling_amp = true;
    reader.config_mut().expand_empty_elements = true;
    let mut stack: Vec<XmlNode> = Vec::new();
    let mut root: Option<XmlNode> = None;
    loop {
        let event = reader.read_event().map_err(|error| {
            invalid(format!("XML parse error: {error}"))
        })?;
        match event {
            Event::Start(start) => {
                let name = String::from_utf8_lossy(start.local_name().as_ref())
                    .to_ascii_uppercase();
                let mut attrs = BTreeMap::new();
                for attribute in start.attributes().with_checks(false) {
                    let attribute = attribute.map_err(|error| {
                        invalid(format!("XML attribute error: {error}"))
                    })?;
                    let key = String::from_utf8_lossy(attribute.key.local_name().as_ref())
                        .to_ascii_lowercase();
                    let value = attribute
                        .normalized_value(XmlVersion::Implicit1_0)
                        .map(|value| value.into_owned())
                        .unwrap_or_default();
                    attrs.insert(key, value);
                }
                stack.push(XmlNode {
                    name,
                    attrs,
                    text: String::new(),
                    children: Vec::new(),
                });
            }
            Event::End(_) => {
                if let Some(node) = stack.pop() {
                    if let Some(parent) = stack.last_mut() {
                        parent.children.push(node);
                    } else if root.is_none() {
                        root = Some(node);
                    }
                }
            }
            Event::Empty(start) => {
                let name = String::from_utf8_lossy(start.local_name().as_ref())
                    .to_ascii_uppercase();
                let mut attrs = BTreeMap::new();
                for attribute in start.attributes().with_checks(false) {
                    let attribute = attribute.map_err(|error| {
                        invalid(format!("XML attribute error: {error}"))
                    })?;
                    let key = String::from_utf8_lossy(attribute.key.local_name().as_ref())
                        .to_ascii_lowercase();
                    let value = attribute
                        .normalized_value(XmlVersion::Implicit1_0)
                        .map(|value| value.into_owned())
                        .unwrap_or_default();
                    attrs.insert(key, value);
                }
                let node = XmlNode {
                    name,
                    attrs,
                    text: String::new(),
                    children: Vec::new(),
                };
                if let Some(parent) = stack.last_mut() {
                    parent.children.push(node);
                } else if root.is_none() {
                    root = Some(node);
                }
            }
            Event::Text(text) => {
                let value = text
                    .xml10_content()
                    .map(|value| value.into_owned())
                    .unwrap_or_default();
                if let Some(current) = stack.last_mut() {
                    current.text.push_str(&value);
                }
            }
            Event::CData(data) => {
                let value = String::from_utf8_lossy(data.as_ref()).into_owned();
                if let Some(current) = stack.last_mut() {
                    current.text.push_str(&value);
                }
            }
            Event::GeneralRef(reference) => {
                let resolved = if let Ok(Some(ch)) = reference.resolve_char_ref() {
                    Some(ch.to_string())
                } else {
                    match reference.decode().ok().as_deref() {
                        Some("amp") => Some("&".to_owned()),
                        Some("lt") => Some("<".to_owned()),
                        Some("gt") => Some(">".to_owned()),
                        Some("quot") => Some("\"".to_owned()),
                        Some("apos") => Some("'".to_owned()),
                        _ => None,
                    }
                };
                if let (Some(value), Some(current)) = (resolved, stack.last_mut()) {
                    current.text.push_str(&value);
                }
            }
            Event::Eof => break,
            _ => {}
        }
    }
    while let Some(node) = stack.pop() {
        if let Some(parent) = stack.last_mut() {
            parent.children.push(node);
        } else if root.is_none() {
            root = Some(node);
        }
    }
    root.ok_or_else(|| invalid("XML Bible contains no root element"))
}

fn xml_attr_number(node: &XmlNode, names: &[&str], default: u16) -> u16 {
    let Some(raw) = node.attr(names) else {
        return default;
    };
    let digits: String = raw.chars().filter(char::is_ascii_digit).collect();
    digits.parse().unwrap_or(default).max(1)
}

/// Parse Zefania, OpenSong or generic XML Bible datasets, mirroring the legacy
/// `ImporterService.parseXmlBible` structure with two extraction stages.
///
/// # Errors
///
/// Returns an invalid error when the XML is malformed or yields no verses.
pub fn parse_xml_bible(
    xml: &str,
    fallback_name: &str,
    fallback_abbr: &str,
    file_stem: &str,
) -> Result<BibleTranslation, ContentError> {
    let root = parse_xml_tree(xml)?;
    let root_name = root.attr(&["biblename", "name", "translation", "title"]);
    let root_abbr = root.attr(&["abbreviation", "abbr", "id"]);
    let name = if !fallback_name.trim().is_empty() && fallback_name.trim() != "Imported XML Bible" {
        fallback_name.trim().to_owned()
    } else if let Some(value) = root_name {
        value.to_owned()
    } else if !file_stem.trim().is_empty() {
        file_stem.trim().to_owned()
    } else {
        "Imported XML Bible".to_owned()
    };
    let abbreviation = if !fallback_abbr.trim().is_empty() && fallback_abbr.trim() != "XML" {
        fallback_abbr.trim().to_owned()
    } else if let Some(value) = root_abbr {
        value.to_owned()
    } else if !fallback_abbr.trim().is_empty() {
        fallback_abbr.trim().to_owned()
    } else {
        "XML".to_owned()
    };

    let mut all_nodes = Vec::new();
    root.collect_descendants(&mut all_nodes);
    let mut books: BTreeMap<String, BTreeMap<u16, BTreeMap<u16, String>>> = BTreeMap::new();

    // Stage 1: book container nodes -> chapters -> verses.
    for book_node in all_nodes.iter().copied().filter(|node| node.is_book()) {
        let raw_book = book_node
            .attr(&["bname", "name", "n", "bsname", "osisid", "id"])
            .or_else(|| book_node.attr(&["bnumber", "number", "num"]))
            .unwrap_or("");
        let book_name = crate::bible_language::normalize_book_name(raw_book);
        if book_name.is_empty() {
            continue;
        }
        let mut descendants = Vec::new();
        book_node.collect_descendants(&mut descendants);
        for chapter_node in descendants.iter().copied().filter(|node| node.is_chapter()) {
            let chapter_number = xml_attr_number(
                chapter_node,
                &["cnumber", "number", "n", "num", "c"],
                1,
            );
            let mut chapter_descendants = Vec::new();
            chapter_node.collect_descendants(&mut chapter_descendants);
            for verse_node in chapter_descendants
                .iter()
                .copied()
                .filter(|node| node.is_verse())
            {
                let verse_number = xml_attr_number(
                    verse_node,
                    &["vnumber", "number", "n", "num", "v"],
                    1,
                );
                let text = verse_node.full_text();
                if !text.is_empty() {
                    books
                        .entry(book_name.clone())
                        .or_default()
                        .entry(chapter_number)
                        .or_default()
                        .insert(verse_number, text);
                }
            }
        }
    }

    // Stage 2: flat verse nodes or OSIS verse tags. Track ancestors so verses
    // without explicit book/chapter attributes still resolve correctly.
    if books.is_empty() {
        fn walk<'a>(
            node: &'a XmlNode,
            ancestors: &mut Vec<(&'a str, String)>,
            books: &mut BTreeMap<String, BTreeMap<u16, BTreeMap<u16, String>>>,
        ) {
            if node.is_verse() {
                let mut raw_book = node
                    .attr(&["b", "book", "bname"])
                    .map(ToOwned::to_owned);
                let mut chapter_attr = node
                    .attr(&["c", "chapter"])
                    .map(ToOwned::to_owned);
                let mut verse_attr = node
                    .attr(&["v", "verse", "vnumber", "number", "n"])
                    .map(ToOwned::to_owned);
                if let Some(osis_id) = node.attr(&["osisid"]) {
                    let parts: Vec<&str> = osis_id.split('.').collect();
                    if parts.len() >= 3 {
                        if raw_book.is_none() {
                            raw_book = Some(parts[0].to_owned());
                        }
                        if chapter_attr.is_none() {
                            chapter_attr = Some(parts[1].to_owned());
                        }
                        if verse_attr.is_none() {
                            verse_attr = Some(parts[2].to_owned());
                        }
                    }
                }
                if raw_book.is_none() || chapter_attr.is_none() {
                    for (tag, attrs) in ancestors.iter().rev() {
                        if chapter_attr.is_none() && matches!(*tag, "CHAPTER" | "C") {
                            if let Some(value) = attrs.split('\u{1f}').next() {
                                chapter_attr = (!value.is_empty()).then(|| value.to_owned());
                            }
                        }
                        if raw_book.is_none() && matches!(*tag, "B" | "BIBLEBOOK" | "BOOK") {
                            let mut values = attrs.split('\u{1f}');
                            raw_book = values.next().filter(|v| !v.is_empty()).map(ToOwned::to_owned)
                                .or_else(|| values.next().filter(|v| !v.is_empty()).map(ToOwned::to_owned));
                        }
                    }
                }
                let book_name = crate::bible_language::normalize_book_name(raw_book.as_deref().unwrap_or(""));
                let chapter_number = chapter_attr
                    .as_deref()
                    .map(|raw| {
                        let digits: String = raw.chars().filter(char::is_ascii_digit).collect();
                        digits.parse::<u16>().unwrap_or(1).max(1)
                    })
                    .unwrap_or(1);
                let verse_number = verse_attr
                    .as_deref()
                    .map(|raw| {
                        let digits: String = raw.chars().filter(char::is_ascii_digit).collect();
                        digits.parse::<u16>().unwrap_or(1).max(1)
                    })
                    .unwrap_or(1);
                let text = node.full_text();
                if !book_name.is_empty() && !text.is_empty() {
                    books
                        .entry(book_name)
                        .or_default()
                        .entry(chapter_number)
                        .or_default()
                        .insert(verse_number, text);
                }
            }
            let attrs_summary = if node.is_chapter() {
                node.attr(&["cnumber", "number", "n", "num", "c"])
                    .unwrap_or("1")
                    .to_owned()
            } else if node.is_book() {
                let primary = node
                    .attr(&["bname", "name", "n", "bsname", "osisid", "id"])
                    .unwrap_or("");
                let fallback = node
                    .attr(&["bnumber", "number", "num"])
                    .unwrap_or("");
                format!("{primary}\u{1f}{fallback}")
            } else {
                String::new()
            };
            let push_ancestor = node.is_chapter() || node.is_book();
            if push_ancestor {
                ancestors.push((node.name.as_str(), attrs_summary));
            }
            for child in &node.children {
                walk(child, ancestors, books);
            }
            if push_ancestor {
                ancestors.pop();
            }
        }
        let mut ancestors = Vec::new();
        walk(&root, &mut ancestors, &mut books);
    }

    if books.is_empty() {
        return Err(invalid(
            "Could not extract books/verses from the XML Bible file.",
        ));
    }

    let mut book_list = Vec::new();
    for (book_name, chapters) in books {
        let chapter_list = chapters
            .into_iter()
            .map(|(number, verses)| BibleChapter {
                number,
                verses: verses
                    .into_iter()
                    .map(|(number, text)| BibleVerse { number, text })
                    .collect(),
            })
            .collect();
        book_list.push(BibleBook {
            name: book_name,
            chapters: chapter_list,
        });
    }
    book_list.sort_by_key(|book| {
        CANONICAL_BOOKS
            .iter()
            .position(|name| name.eq_ignore_ascii_case(&book.name))
            .unwrap_or(usize::MAX)
    });
    let complete = book_list.len() == 66;
    let language = crate::bible_language::bible_language_group(
        &name,
        &abbreviation,
        "",
    )
    .label()
    .to_owned();
    let translation = BibleTranslation {
        id: crate::presentation::new_id("bible"),
        abbreviation,
        name,
        language,
        license: custom_import_license(),
        complete,
        books: book_list,
    };
    translation.validate()?;
    Ok(translation)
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
    fn bundled_manifest_translations_load_complete_canon() {
        let translations = bundled_translations().expect("bundled");
        assert_eq!(translations.len(), 14);
        for translation in &translations {
            assert_eq!(translation.books.len(), 66, "{}", translation.name);
            assert!(translation.books.iter().any(|book| book.name == "John"));
            assert!(translation.verse("John", 3, 16).is_some());
        }
        let asv = translations
            .iter()
            .find(|translation| translation.id == "bible-eng-asv")
            .expect("ASV");
        assert!(asv.license.public_domain);
        assert!(asv.license.may_redistribute());
        let niv = translations
            .iter()
            .find(|translation| translation.id == "bible-eng-niv")
            .expect("NIV");
        assert!(!niv.license.may_redistribute());
        let suv = translations
            .iter()
            .find(|translation| translation.id == "bible-swahili-suv")
            .expect("SUV");
        assert_eq!(suv.language, "Swahili");
    }

    #[test]
    fn catalog_matches_legacy_manifest_and_license_status() {
        let catalog = bible_catalog();
        assert_eq!(catalog.len(), 14);
        let ids: Vec<&str> = catalog.iter().map(|entry| entry.id.as_str()).collect();
        for expected in [
            "bible-swahili-suv",
            "bible-swahili-rsuv",
            "bible-eng-amp",
            "bible-eng-niv",
            "bible-eng-nkjv",
            "bible-eng-esv",
            "bible-eng-nlt",
            "bible-eng-kjv",
            "bible-eng-nasb",
            "bible-eng-tpt",
            "bible-eng-gnt",
            "bible-eng-asv",
            "bible-eng-rsv",
            "bible-eng-tlb",
        ] {
            assert!(ids.contains(&expected), "missing catalog id {expected}");
        }
        let mut unique = std::collections::HashSet::new();
        for entry in catalog {
            assert!(unique.insert(entry.id.as_str()));
            entry.license.validate().expect("catalog license validates");
            assert!(entry.bundled(), "{} must be bundled offline", entry.id);
            if entry.id == "bible-eng-asv" {
                assert!(entry.redistributable());
            } else {
                assert!(!entry.redistributable(), "{} export must be gated", entry.id);
            }
            if entry.id.starts_with("bible-swahili-") {
                assert_eq!(entry.language, "Swahili");
            } else {
                assert_eq!(entry.language, "English");
            }
        }
        assert!(bible_catalog_entry("bible-eng-asv").is_some());
        assert!(bible_catalog_entry("bible-eng-missing").is_none());
        let bundled_ids: Vec<String> = bundled_translations()
            .expect("bundled")
            .into_iter()
            .map(|translation| translation.id)
            .collect();
        let catalog_ids: Vec<String> = catalog.iter().map(|entry| entry.id.clone()).collect();
        assert_eq!(bundled_ids, catalog_ids);
    }
}
