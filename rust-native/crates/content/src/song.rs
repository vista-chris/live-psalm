//! Song library: songs, sections, arrangements, search and song-to-slide
//! conversion.

use serde::{Deserialize, Serialize};

use crate::error::{ContentError, invalid, not_found};
use crate::presentation::{
    Background, Bounds, Element, Presentation, PresentationMetadata, PresentationSlide, Theme,
    new_id,
};

/// Song collection exchange format identifier.
pub const SONG_COLLECTION_FORMAT: &str = "live-psalm-songs";
/// Current song collection exchange version.
pub const SONG_COLLECTION_VERSION: u32 = 1;

/// Lyric section kind.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SectionKind {
    /// Verse.
    Verse,
    /// Chorus.
    Chorus,
    /// Bridge.
    Bridge,
    /// Pre-chorus.
    PreChorus,
    /// Intro.
    Intro,
    /// Instrumental/interlude.
    Interlude,
    /// Tag or vamp.
    Tag,
    /// Ending.
    Ending,
}

impl SectionKind {
    /// All kinds in selector order.
    pub const ALL: [Self; 8] = [
        Self::Verse,
        Self::Chorus,
        Self::Bridge,
        Self::PreChorus,
        Self::Intro,
        Self::Interlude,
        Self::Tag,
        Self::Ending,
    ];

    /// Operator-facing label.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Verse => "Verse",
            Self::Chorus => "Chorus",
            Self::Bridge => "Bridge",
            Self::PreChorus => "Pre-Chorus",
            Self::Intro => "Intro",
            Self::Interlude => "Interlude",
            Self::Tag => "Tag",
            Self::Ending => "Ending",
        }
    }

    /// Stable identifier.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Verse => "verse",
            Self::Chorus => "chorus",
            Self::Bridge => "bridge",
            Self::PreChorus => "pre_chorus",
            Self::Intro => "intro",
            Self::Interlude => "interlude",
            Self::Tag => "tag",
            Self::Ending => "ending",
        }
    }

    /// Parse a stable identifier.
    #[must_use]
    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "verse" => Some(Self::Verse),
            "chorus" => Some(Self::Chorus),
            "bridge" => Some(Self::Bridge),
            "pre_chorus" => Some(Self::PreChorus),
            "intro" => Some(Self::Intro),
            "interlude" => Some(Self::Interlude),
            "tag" => Some(Self::Tag),
            "ending" => Some(Self::Ending),
            _ => None,
        }
    }
}

/// A lyric section. Label defaults to the kind and index.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SongSection {
    /// Stable section identifier.
    pub id: String,
    /// Section kind.
    pub kind: SectionKind,
    /// Display label, such as "Verse 1".
    pub label: String,
    /// Lyrics, including newlines. Blank lines separate stanzas.
    pub lyrics: String,
    /// Optional chord chart text.
    pub chords: Option<String>,
}

impl SongSection {
    /// Build a section with a generated identifier.
    #[must_use]
    pub fn new(kind: SectionKind, label: impl Into<String>, lyrics: impl Into<String>) -> Self {
        Self {
            id: new_id("sec"),
            kind,
            label: label.into(),
            lyrics: lyrics.into(),
            chords: None,
        }
    }
}

/// One step in an arrangement.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ArrangementStep {
    /// Section identifier.
    pub section_id: String,
    /// Number of consecutive repeats (at least one).
    pub repeat: u8,
}

impl ArrangementStep {
    /// Build a step.
    #[must_use]
    pub fn new(section_id: impl Into<String>) -> Self {
        Self {
            section_id: section_id.into(),
            repeat: 1,
        }
    }
}

/// Named song arrangement: an ordered sequence of sections with repeats.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SongArrangement {
    /// Stable arrangement identifier.
    pub id: String,
    /// Display name, such as "Default" or "Easter Sunday".
    pub name: String,
    /// Ordered steps.
    pub steps: Vec<ArrangementStep>,
}

impl SongArrangement {
    /// Build an arrangement.
    #[must_use]
    pub fn new(name: impl Into<String>, steps: Vec<ArrangementStep>) -> Self {
        Self {
            id: new_id("arr"),
            name: name.into(),
            steps,
        }
    }
}

/// Copyright and licensing metadata.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct CopyrightInfo {
    /// Copyright notice as printed by the publisher.
    pub notice: String,
    /// Publisher or rights holder.
    pub publisher: String,
    /// Year or range of years.
    pub year: String,
    /// CCLI song number, when applicable. Stored as text to preserve leading
    /// zeroes and non-numeric identifiers.
    pub ccli_number: Option<String>,
    /// Licence or permission note supplied by the operator.
    pub license: String,
}

/// A song in the library.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Song {
    /// Stable song identifier.
    pub id: String,
    /// Song title.
    pub title: String,
    /// Performing artist or band shown in projected footer bands.
    #[serde(default)]
    pub artist: String,
    /// Authors, translators and arrangers.
    pub authors: Vec<String>,
    /// Copyright metadata.
    pub copyright: CopyrightInfo,
    /// Language code or name.
    pub language: String,
    /// Categories used for filtering.
    pub categories: Vec<String>,
    /// Free-form tags.
    pub tags: Vec<String>,
    /// Musical key, if known.
    pub key: String,
    /// Tempo in beats per minute, if known.
    pub tempo_bpm: Option<u16>,
    /// Ordered lyric sections.
    pub sections: Vec<SongSection>,
    /// Named arrangements. At least one is maintained for a valid song.
    pub arrangements: Vec<SongArrangement>,
    /// Default arrangement identifier.
    pub default_arrangement_id: Option<String>,
    /// Creation timestamp.
    pub created_at: String,
    /// Modification timestamp.
    pub updated_at: String,
}

impl Song {
    /// Create a song with a default arrangement over its sections.
    #[must_use]
    pub fn new(title: impl Into<String>, authors: Vec<String>) -> Self {
        let now = crate::presentation::now_utc();
        Self {
            id: new_id("song"),
            title: title.into(),
            artist: String::new(),
            authors,
            copyright: CopyrightInfo::default(),
            language: "en".to_owned(),
            categories: Vec::new(),
            tags: Vec::new(),
            key: String::new(),
            tempo_bpm: None,
            sections: Vec::new(),
            arrangements: Vec::new(),
            default_arrangement_id: None,
            created_at: now.clone(),
            updated_at: now,
        }
    }

    /// Parse the original app's plain-text lyric format into a song.
    ///
    /// The original editor accepted a raw text area and recognised section
    /// headings (`Verse 1`, `Chorus`, `Bridge`, `Pre-Chorus`, `Tag`,
    /// `Outro`/`Ending`) by prefix. Two or more lyric lines followed by a blank
    /// line close a section and start the next verse. This function preserves
    /// those rules, while retaining our typed section kinds and arrangements.
    #[must_use]
    pub fn from_plain_lyrics(
        title: impl Into<String>,
        artist: impl Into<String>,
        author: impl Into<String>,
        raw_lyrics: &str,
    ) -> Self {
        let title = title.into();
        let artist = artist.into();
        let author = author.into();
        let authors = if author.trim().is_empty() {
            vec!["Traditional".to_owned()]
        } else {
            vec![author.trim().to_owned()]
        };
        let mut song = Self::new(title, authors);
        song.artist = if artist.trim().is_empty() {
            "Unknown Artist".to_owned()
        } else {
            artist.trim().to_owned()
        };
        song.sections = parse_plain_lyrics_sections(raw_lyrics);
        song.ensure_arrangements();
        song
    }

    /// Serialise the current sections to the plain-text format accepted by
    /// [`Song::from_plain_lyrics`], for the editor's lyric textarea.
    #[must_use]
    pub fn to_plain_lyrics(&self) -> String {
        self.sections
            .iter()
            .map(|section| format!("{}\n{}", section.label, section.lyrics))
            .collect::<Vec<_>>()
            .join("\n\n")
    }

    /// Replace the lyric sections from plain text while preserving metadata,
    /// section identifiers (when the label and kind still match) and named
    /// arrangements.
    ///
    /// # Errors
    ///
    /// Returns a validation error if the parsed result is invalid.
    pub fn set_plain_lyrics(&mut self, raw_lyrics: &str) -> Result<(), ContentError> {
        let parsed = parse_plain_lyrics_sections(raw_lyrics);
        let mut old_sections = std::mem::take(&mut self.sections);
        let mut sections = Vec::with_capacity(parsed.len());
        for mut section in parsed {
            if let Some(position) = old_sections
                .iter()
                .position(|old| old.kind == section.kind && old.label == section.label)
            {
                let old = old_sections.remove(position);
                section.id = old.id;
                section.chords = old.chords;
            }
            sections.push(section);
        }
        self.sections = sections;
        // Keep the default arrangement in lyric order so newly edited songs
        // convert in the order the operator wrote. Named arrangements retain
        // their remaining valid steps.
        if let Some(default_id) = self.default_arrangement_id.clone() {
            let steps = self
                .sections
                .iter()
                .map(|section| ArrangementStep::new(section.id.clone()))
                .collect();
            if let Some(default) = self
                .arrangements
                .iter_mut()
                .find(|arrangement| arrangement.id == default_id)
            {
                default.steps = steps;
            }
        }
        self.ensure_arrangements();
        self.validate()
    }

    /// Add a section and return its identifier.
    pub fn add_section(
        &mut self,
        kind: SectionKind,
        label: Option<String>,
        lyrics: impl Into<String>,
    ) -> String {
        let count = self
            .sections
            .iter()
            .filter(|section| section.kind == kind)
            .count()
            + 1;
        let label = label.unwrap_or_else(|| format!("{} {count}", kind.label()));
        let section = SongSection::new(kind, label, lyrics);
        let id = section.id.clone();
        self.sections.push(section);
        self.ensure_arrangements();
        id
    }

    /// Ensure a default arrangement covering all sections exists and remains
    /// valid after section changes.
    pub fn ensure_arrangements(&mut self) {
        let default = self.default_arrangement_id.as_deref();
        let exists = default
            .and_then(|id| {
                self.arrangements
                    .iter()
                    .find(|arrangement| arrangement.id == id)
            })
            .is_some();
        if !exists {
            let steps = self
                .sections
                .iter()
                .map(|section| ArrangementStep::new(section.id.clone()))
                .collect();
            let arrangement = SongArrangement::new("Default", steps);
            self.default_arrangement_id = Some(arrangement.id.clone());
            self.arrangements.push(arrangement);
        } else if let Some(arrangement) = self.arrangements.iter_mut().find(|arrangement| {
            Some(arrangement.id.as_str()) == self.default_arrangement_id.as_deref()
        }) {
            // Add newly added sections to the default arrangement, and remove
            // steps that point to removed sections. Operator-defined extra
            // arrangements are left untouched except for dangling steps.
            let known: std::collections::HashSet<&str> = self
                .sections
                .iter()
                .map(|section| section.id.as_str())
                .collect();
            let in_arrangement: std::collections::HashSet<String> = arrangement
                .steps
                .iter()
                .map(|step| step.section_id.clone())
                .collect();
            arrangement
                .steps
                .retain(|step| known.contains(step.section_id.as_str()));
            for section in &self.sections {
                if !in_arrangement.contains(&section.id) {
                    arrangement
                        .steps
                        .push(ArrangementStep::new(section.id.clone()));
                }
            }
        }
        for arrangement in &mut self.arrangements {
            if Some(arrangement.id.as_str()) != self.default_arrangement_id.as_deref() {
                let known: std::collections::HashSet<&str> = self
                    .sections
                    .iter()
                    .map(|section| section.id.as_str())
                    .collect();
                arrangement
                    .steps
                    .retain(|step| known.contains(step.section_id.as_str()));
            }
        }
        self.updated_at = crate::presentation::now_utc();
    }

    /// Resolve an arrangement to its sections, expanding repeats.
    ///
    /// # Errors
    ///
    /// Returns [`ContentError::NotFound`] for an unknown arrangement or section
    /// reference.
    pub fn expand_arrangement(
        &self,
        arrangement_id: &str,
    ) -> Result<Vec<&SongSection>, ContentError> {
        let arrangement = self
            .arrangements
            .iter()
            .find(|arrangement| arrangement.id == arrangement_id)
            .ok_or_else(|| not_found(format!("arrangement {arrangement_id}")))?;
        let mut sections = Vec::new();
        for step in &arrangement.steps {
            let section = self
                .sections
                .iter()
                .find(|section| section.id == step.section_id)
                .ok_or_else(|| not_found(format!("song section {}", step.section_id)))?;
            for _ in 0..u32::from(step.repeat.max(1)) {
                sections.push(section);
            }
        }
        Ok(sections)
    }

    /// Sections in default arrangement order. Falls back to declaration order
    /// when no valid default arrangement exists.
    #[must_use]
    pub fn ordered_sections(&self) -> Vec<&SongSection> {
        self.default_arrangement_id
            .as_deref()
            .and_then(|id| self.expand_arrangement(id).ok())
            .filter(|sections| !sections.is_empty())
            .unwrap_or_else(|| self.sections.iter().collect())
    }

    /// Validate this song.
    ///
    /// # Errors
    ///
    /// Returns [`ContentError::Invalid`] with the first violation.
    pub fn validate(&self) -> Result<(), ContentError> {
        if self.id.trim().is_empty() {
            return Err(invalid("song id must not be empty"));
        }
        if self.title.trim().is_empty() {
            return Err(invalid("song title must not be empty"));
        }
        if self.authors.iter().all(|author| author.trim().is_empty()) {
            return Err(invalid("song must list at least one author"));
        }
        if let Some(tempo) = self.tempo_bpm
            && !(20..=400).contains(&tempo)
        {
            return Err(invalid("song tempo must be between 20 and 400 bpm"));
        }
        if self.sections.is_empty() {
            return Err(invalid("song must contain at least one section"));
        }
        let mut section_ids = std::collections::HashSet::new();
        for section in &self.sections {
            if section.id.trim().is_empty() {
                return Err(invalid("song section id must not be empty"));
            }
            if section.lyrics.trim().is_empty() {
                return Err(invalid(format!(
                    "song section {} has no lyrics",
                    section.label
                )));
            }
            if !section_ids.insert(section.id.as_str()) {
                return Err(invalid(format!(
                    "song contains duplicate section id {}",
                    section.id
                )));
            }
        }
        let mut arrangement_ids = std::collections::HashSet::new();
        for arrangement in &self.arrangements {
            if arrangement.name.trim().is_empty() {
                return Err(invalid("arrangement name must not be empty"));
            }
            if !arrangement_ids.insert(arrangement.id.as_str()) {
                return Err(invalid(format!(
                    "song contains duplicate arrangement id {}",
                    arrangement.id
                )));
            }
            for step in &arrangement.steps {
                if !section_ids.contains(step.section_id.as_str()) {
                    return Err(invalid(format!(
                        "arrangement {} references missing section {}",
                        arrangement.id, step.section_id
                    )));
                }
                if step.repeat == 0 {
                    return Err(invalid("arrangement repeat must be at least one"));
                }
            }
        }
        if let Some(default) = &self.default_arrangement_id
            && !self
                .arrangements
                .iter()
                .any(|arrangement| &arrangement.id == default)
        {
            return Err(invalid("default arrangement does not exist"));
        }
        Ok(())
    }

    /// Touching helper used after metadata changes.
    pub fn touch(&mut self) {
        self.updated_at = crate::presentation::now_utc();
    }

    /// Convert this song into a presentation using the supplied theme and the
    /// default song-slide style for that theme.
    ///
    /// # Errors
    ///
    /// Returns a validation error when the song or generated presentation is
    /// invalid.
    pub fn to_presentation(&self, theme: &Theme) -> Result<Presentation, ContentError> {
        let style = crate::slide_settings::SlideStyle::for_theme(
            theme,
            crate::slide_settings::SlideSettingsScope::Songs,
        );
        self.to_presentation_with_style(theme, &style, self.default_arrangement_id.as_deref())
    }

    /// Convert a specific arrangement, or declaration order when `None`.
    ///
    /// # Errors
    ///
    /// Returns a validation error when the song or generated presentation is
    /// invalid.
    pub fn to_presentation_with_arrangement(
        &self,
        theme: &Theme,
        arrangement_id: Option<&str>,
    ) -> Result<Presentation, ContentError> {
        let style = crate::slide_settings::SlideStyle::for_theme(
            theme,
            crate::slide_settings::SlideSettingsScope::Songs,
        );
        self.to_presentation_with_style(theme, &style, arrangement_id)
    }

    /// Convert the song using resolved Slide Settings. The result matches the
    /// original app's service-slide behaviour: one slide per group of four
    /// lyric lines, a top band with the song title, the main lyric band and a
    /// bottom band with the artist and section label. No extra title slide is
    /// inserted; the service item itself provides the song title.
    ///
    /// # Errors
    ///
    /// Returns a validation error when the song or generated presentation is
    /// invalid.
    pub fn to_presentation_with_style(
        &self,
        theme: &Theme,
        style: &crate::slide_settings::SlideStyle,
        arrangement_id: Option<&str>,
    ) -> Result<Presentation, ContentError> {
        self.validate()?;
        theme.validate()?;
        let sections: Vec<&SongSection> = match arrangement_id {
            Some(id) => self.expand_arrangement(id)?,
            None => self.ordered_sections(),
        };

        let mut presentation = Presentation::new(self.title.clone());
        presentation.metadata = PresentationMetadata {
            title: self.title.clone(),
            subtitle: self.artist.clone(),
            author: self.authors.join(", "),
            description: format!("Generated from the song {:?}", self.title),
            language: self.language.clone(),
            tags: self
                .categories
                .iter()
                .chain(self.tags.iter())
                .cloned()
                .chain(std::iter::once("generated:song".to_owned()))
                .collect(),
        };
        presentation.theme_id = theme.id.clone();
        if self.default_arrangement_id.is_none() {
            presentation.settings.default_transition = crate::presentation::Transition::default();
        }
        // The default Presentation::new slide is only a placeholder; the song
        // itself defines the complete slide list.
        presentation.slides.clear();

        let top_style = style.top_band_style();
        let main_style = style.main_text_style();
        let bottom_style = style.bottom_band_style();

        for section in sections {
            let slides = lyric_slides(section);
            let total = slides.len();
            for (index, lines) in slides.into_iter().enumerate() {
                let mut slide = PresentationSlide::new(if total > 1 {
                    format!("{} ({}/{total})", section.label, index + 1)
                } else {
                    section.label.clone()
                });
                slide.background = Background::Theme;
                if style.show_top_band {
                    let mut element = Element::text(
                        self.title.to_uppercase(),
                        Bounds::new(80.0, 28.0, 1760.0, 150.0),
                        top_style.clone(),
                    );
                    element.name = "Song title".to_owned();
                    slide.elements.push(element);
                }
                let mut element = Element::text(
                    lines.join("\n"),
                    Bounds::new(72.0, 196.0, 1776.0, 700.0),
                    main_style.clone(),
                );
                element.name = section.label.clone();
                slide.elements.push(element);
                if style.show_bottom_band {
                    let bottom_text = if self.artist.trim().is_empty() {
                        section.label.clone()
                    } else {
                        format!("{} | {}", self.artist, section.label)
                    };
                    let mut bottom = Element::text(
                        bottom_text.to_uppercase(),
                        Bounds::new(80.0, 914.0, 1760.0, 136.0),
                        bottom_style.clone(),
                    );
                    bottom.name = "Song footer".to_owned();
                    slide.elements.push(bottom);
                }
                slide.notes = format!("{} · {}", self.title, section.label);
                presentation.slides.push(slide);
            }
        }
        if presentation.slides.is_empty() {
            return Err(invalid("song produced no slides"));
        }
        crate::workspace::restyle_generated_presentation(&mut presentation, style);
        presentation.touch();
        presentation.validate()?;
        Ok(presentation)
    }
}

fn parse_plain_lyrics_sections(raw_lyrics: &str) -> Vec<SongSection> {
    let mut sections = Vec::new();
    let mut current_kind = SectionKind::Verse;
    let mut current_label = "Verse 1".to_owned();
    let mut current_lines: Vec<String> = Vec::new();
    let mut verse_count = 1u32;

    fn finalize(
        sections: &mut Vec<SongSection>,
        kind: SectionKind,
        label: &str,
        lines: &mut Vec<String>,
    ) {
        if !lines.is_empty() {
            sections.push(SongSection::new(
                kind,
                label,
                std::mem::take(lines).join("\n"),
            ));
        }
    }

    for raw_line in raw_lyrics.split('\n') {
        let line = raw_line.trim();
        if line.is_empty() {
            if current_lines.len() >= 2 {
                finalize(
                    &mut sections,
                    current_kind,
                    &current_label,
                    &mut current_lines,
                );
                verse_count += 1;
                current_kind = SectionKind::Verse;
                current_label = format!("Verse {verse_count}");
            }
            continue;
        }
        let lower = line.to_lowercase();
        let heading = if lower.starts_with("verse") {
            let label = line.split_whitespace().collect::<Vec<_>>().join(" ");
            Some((SectionKind::Verse, label))
        } else if lower.starts_with("chorus") {
            Some((SectionKind::Chorus, "Chorus".to_owned()))
        } else if lower.starts_with("bridge") {
            Some((SectionKind::Bridge, "Bridge".to_owned()))
        } else if lower.starts_with("pre-chorus") || lower.starts_with("pre chorus") {
            Some((SectionKind::PreChorus, "Pre-Chorus".to_owned()))
        } else if lower.starts_with("tag") {
            Some((SectionKind::Tag, "Tag".to_owned()))
        } else if lower.starts_with("outro") || lower.starts_with("ending") {
            Some((SectionKind::Ending, "Outro".to_owned()))
        } else if lower.starts_with("intro") {
            Some((SectionKind::Intro, "Intro".to_owned()))
        } else {
            None
        };
        if let Some((kind, label)) = heading {
            finalize(
                &mut sections,
                current_kind,
                &current_label,
                &mut current_lines,
            );
            current_kind = kind;
            current_label = label;
        } else {
            current_lines.push(line.to_owned());
        }
    }
    finalize(
        &mut sections,
        current_kind,
        &current_label,
        &mut current_lines,
    );
    if sections.is_empty() {
        let lyrics = raw_lyrics.trim();
        if !lyrics.is_empty() {
            sections.push(SongSection::new(SectionKind::Verse, "Verse 1", lyrics));
        }
    }
    sections
}

/// Build the copyright/credit line shown on the song title slide.
#[must_use]
pub fn song_credit_line(song: &Song) -> String {
    let mut parts = Vec::new();
    if !song.copyright.notice.trim().is_empty() {
        parts.push(song.copyright.notice.trim().to_owned());
    }
    if !song.copyright.publisher.trim().is_empty() {
        parts.push(song.copyright.publisher.trim().to_owned());
    }
    if let Some(ccli) = &song.copyright.ccli_number
        && !ccli.trim().is_empty()
    {
        parts.push(format!("CCLI {}", ccli.trim()));
    }
    parts.join(" · ")
}

/// Split one lyric section into slide-sized chunks.
///
/// The original `songToSlides` ignored blank lines and split every four
/// non-empty lyric lines into one slide. Keep that rule so generated service
/// slides match the original grouping.
#[must_use]
pub fn lyric_slides(section: &SongSection) -> Vec<Vec<String>> {
    let lines: Vec<String> = section
        .lyrics
        .lines()
        .map(str::trim_end)
        .filter(|line| !line.trim().is_empty())
        .map(str::to_owned)
        .collect();
    let mut slides: Vec<Vec<String>> = lines.chunks(4).map(|chunk| chunk.to_vec()).collect();
    if slides.is_empty() {
        slides.push(vec![section.lyrics.trim().to_owned()]);
    }
    slides
}

/// What should happen after saving or choosing a song.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum SongUsageAction {
    /// Keep the song in the library only.
    #[default]
    Library,
    /// Save and add the song to the current service.
    Service,
    /// Save, add to the current service, load into Preview and take live.
    GoLive,
}

/// Song search and filter criteria. Every supplied field must match.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SongFilter {
    /// Case-insensitive text matched against title, authors, lyrics, tags,
    /// categories, key and copyright metadata.
    pub query: String,
    /// Required language, case-insensitive.
    pub language: Option<String>,
    /// Required category, case-insensitive.
    pub category: Option<String>,
    /// Required author substring, case-insensitive.
    pub author: Option<String>,
    /// Required key, case-insensitive.
    pub key: Option<String>,
    /// Include songs whose copyright is public domain / unknown (always true
    /// in Phase 3; retained as a filter for future rights management).
    pub license: Option<String>,
}

impl SongFilter {
    /// Whether the filter has no criteria.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.query.trim().is_empty()
            && self.language.is_none()
            && self.category.is_none()
            && self.author.is_none()
            && self.key.is_none()
            && self.license.is_none()
    }

    /// Whether a song matches this filter.
    #[must_use]
    pub fn matches(&self, song: &Song) -> bool {
        let query = self.query.trim().to_lowercase();
        if !query.is_empty() {
            let mut haystack = Vec::new();
            haystack.push(song.title.to_lowercase());
            haystack.push(song.artist.to_lowercase());
            haystack.extend(song.authors.iter().map(|value| value.to_lowercase()));
            haystack.push(song.language.to_lowercase());
            haystack.push(song.key.to_lowercase());
            haystack.push(song.copyright.notice.to_lowercase());
            haystack.push(song.copyright.publisher.to_lowercase());
            haystack.extend(song.categories.iter().map(|value| value.to_lowercase()));
            haystack.extend(song.tags.iter().map(|value| value.to_lowercase()));
            haystack.extend(
                song.sections
                    .iter()
                    .map(|section| section.lyrics.to_lowercase()),
            );
            if !haystack.iter().any(|value| value.contains(&query)) {
                return false;
            }
        }
        if let Some(language) = &self.language
            && !song
                .language
                .to_lowercase()
                .contains(&language.trim().to_lowercase())
        {
            return false;
        }
        if let Some(category) = &self.category
            && !song.categories.iter().any(|value| {
                value
                    .to_lowercase()
                    .contains(&category.trim().to_lowercase())
            })
        {
            return false;
        }
        if let Some(author) = &self.author
            && !song
                .authors
                .iter()
                .any(|value| value.to_lowercase().contains(&author.trim().to_lowercase()))
        {
            return false;
        }
        if let Some(key) = &self.key
            && !song.key.trim().eq_ignore_ascii_case(key.trim())
        {
            return false;
        }
        if let Some(license) = &self.license
            && !song
                .copyright
                .license
                .to_lowercase()
                .contains(&license.trim().to_lowercase())
        {
            return false;
        }
        true
    }
}

/// Search and filter songs, returning references sorted by title.
#[must_use]
pub fn search_songs<'a>(songs: &'a [Song], filter: &SongFilter) -> Vec<&'a Song> {
    let mut matches: Vec<&Song> = songs.iter().filter(|song| filter.matches(song)).collect();
    matches.sort_by_cached_key(|song| (song.title.to_lowercase(), song.id.clone()));
    matches
}

/// Portable song collection document.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SongCollectionFile {
    /// Format identifier.
    pub format: String,
    /// Format version.
    pub format_version: u32,
    /// Export timestamp.
    pub exported_at: String,
    /// Songs.
    pub songs: Vec<Song>,
}

/// Export songs as a pretty-printed JSON collection.
///
/// # Errors
///
/// Returns a validation or serialization error.
pub fn export_song_collection(songs: &[Song]) -> Result<String, ContentError> {
    for song in songs {
        song.validate()?;
    }
    let file = SongCollectionFile {
        format: SONG_COLLECTION_FORMAT.to_owned(),
        format_version: SONG_COLLECTION_VERSION,
        exported_at: crate::presentation::now_utc(),
        songs: songs.to_vec(),
    };
    Ok(serde_json::to_string_pretty(&file)?)
}

/// Parse and validate a song collection.
///
/// # Errors
///
/// Returns [`ContentError::Unsupported`] for unknown formats/versions and
/// [`ContentError::Invalid`] for invalid songs or duplicate ids.
pub fn import_song_collection(json: &str) -> Result<Vec<Song>, ContentError> {
    let file: SongCollectionFile = serde_json::from_str(json)?;
    if file.format != SONG_COLLECTION_FORMAT {
        return Err(ContentError::Unsupported(format!(
            "expected song collection format {SONG_COLLECTION_FORMAT:?}, found {:?}",
            file.format
        )));
    }
    if file.format_version > SONG_COLLECTION_VERSION {
        return Err(ContentError::Unsupported(format!(
            "song collection version {} is newer than supported version {SONG_COLLECTION_VERSION}",
            file.format_version
        )));
    }
    validate_songs(&file.songs)?;
    Ok(file.songs)
}

/// Validate a set of songs and enforce unique ids.
///
/// # Errors
///
/// Returns [`ContentError::Invalid`] for invalid or duplicate songs.
pub fn validate_songs(songs: &[Song]) -> Result<(), ContentError> {
    let mut ids = std::collections::HashSet::new();
    for song in songs {
        song.validate()?;
        if !ids.insert(song.id.as_str()) {
            return Err(invalid(format!("duplicate song id {}", song.id)));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::presentation::{ElementKind, builtin_themes};

    fn song(title: &str) -> Song {
        let mut song = Song::new(title, vec!["Public Domain".to_owned()]);
        song.language = "en".to_owned();
        song.categories = vec!["Worship".to_owned()];
        let v1 = song.add_section(
            SectionKind::Verse,
            None,
            "Amazing grace, how sweet the sound\nThat saved a wretch like me",
        );
        let chorus = song.add_section(
            SectionKind::Chorus,
            None,
            "Praise God, praise God\nPraise God, praise God",
        );
        let v2 = song.add_section(
            SectionKind::Verse,
            None,
            "'Twas grace that taught my heart to fear\nAnd grace my fears relieved",
        );
        song.arrangements.push(SongArrangement::new(
            "Short",
            vec![
                ArrangementStep::new(v1),
                ArrangementStep::new(chorus.clone()),
                ArrangementStep {
                    section_id: v2,
                    repeat: 1,
                },
                ArrangementStep {
                    section_id: chorus,
                    repeat: 2,
                },
            ],
        ));
        song
    }

    #[test]
    fn song_validation_requires_sections_and_known_references() {
        let mut song = song("Grace");
        assert!(song.validate().is_ok());
        song.sections.clear();
        song.arrangements.clear();
        song.default_arrangement_id = None;
        assert!(song.validate().is_err());
    }

    #[test]
    fn arrangements_expand_repeats_and_preserve_defaults() {
        let song = song("Grace");
        let short = song
            .arrangements
            .iter()
            .find(|arrangement| arrangement.name == "Short")
            .expect("short arrangement");
        let expanded = song.expand_arrangement(&short.id).expect("expand");
        assert_eq!(expanded.len(), 5);
        assert_eq!(expanded.last().expect("last").kind, SectionKind::Chorus);
        let default = song.ordered_sections();
        assert_eq!(default.len(), 3);
        assert_eq!(default[0].label, "Verse 1");
    }

    #[test]
    fn song_to_presentation_produces_original_service_band_slides() {
        let song = song("Amazing Grace");
        let theme = &builtin_themes()[0];
        let presentation = song.to_presentation(theme).expect("convert");
        assert_eq!(presentation.metadata.title, "Amazing Grace");
        // No extra title slide: one slide per four lyric lines, with top,
        // main and footer bands.
        assert_eq!(presentation.slides.len(), 3);
        let first = &presentation.slides[0];
        assert_eq!(first.elements.len(), 3);
        assert_eq!(first.elements[0].name, "Song title");
        assert_eq!(first.elements[1].name, "Verse 1");
        assert_eq!(first.elements[2].name, "Song footer");
        let ElementKind::Text(top) = &first.elements[0].kind else {
            panic!("top band must be text");
        };
        assert_eq!(top.content, "AMAZING GRACE");
        let ElementKind::Text(main) = &first.elements[1].kind else {
            panic!("main band must be text");
        };
        assert!(main.content.contains("Amazing grace"));
        let short = song
            .arrangements
            .iter()
            .find(|arrangement| arrangement.name == "Short")
            .expect("short");
        let arranged = song
            .to_presentation_with_arrangement(theme, Some(&short.id))
            .expect("convert arranged");
        // Verse 1, Chorus, Verse 2 and a repeated Chorus (two slides): five
        // slides, exactly as the original songToSlides grouping.
        assert_eq!(arranged.slides.len(), 5);
        let body = arranged
            .slides
            .iter()
            .flat_map(|slide| {
                slide
                    .elements
                    .iter()
                    .filter_map(|element| match &element.kind {
                        ElementKind::Text(text) => Some(text.content.as_str()),
                        _ => None,
                    })
            })
            .collect::<Vec<_>>();
        assert!(body.iter().any(|text| text.contains("Praise God")));
    }

    #[test]
    fn lyric_splitting_matches_original_four_line_chunks() {
        let section = SongSection::new(
            SectionKind::Verse,
            "Verse",
            "one\ntwo\nthree\nfour\nfive\n\nsix\nseven",
        );
        let slides = lyric_slides(&section);
        // The original songToSlides ignored blank lines and chunked every
        // four non-empty lines.
        assert_eq!(slides.len(), 2);
        assert_eq!(slides[0].len(), 4);
        assert_eq!(
            slides[1],
            vec!["five".to_owned(), "six".to_owned(), "seven".to_owned()]
        );
    }

    #[test]
    fn search_and_filters_match_metadata_and_lyrics() {
        let grace = song("Amazing Grace");
        let mut other = song("Holy Holy Holy");
        other.sections[0].lyrics = "Holy, holy, holy\nLord God Almighty".to_owned();
        other.authors = vec!["Reginald Heber".to_owned()];
        other.language = "sw".to_owned();
        other.categories = vec!["Adoration".to_owned()];
        other.key = "D".to_owned();
        let songs = vec![grace, other];
        let found = search_songs(
            &songs,
            &SongFilter {
                query: "wretch".to_owned(),
                ..SongFilter::default()
            },
        );
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].title, "Amazing Grace");
        let language = search_songs(
            &songs,
            &SongFilter {
                language: Some("sw".to_owned()),
                ..SongFilter::default()
            },
        );
        assert_eq!(language.len(), 1);
        let key = search_songs(
            &songs,
            &SongFilter {
                key: Some("d".to_owned()),
                ..SongFilter::default()
            },
        );
        assert_eq!(key.len(), 1);
        let author = search_songs(
            &songs,
            &SongFilter {
                author: Some("heber".to_owned()),
                ..SongFilter::default()
            },
        );
        assert_eq!(author.len(), 1);
    }

    #[test]
    fn collection_round_trip_and_bad_format_rejection() {
        let songs = vec![song("Grace")];
        let json = export_song_collection(&songs).expect("export");
        let imported = import_song_collection(&json).expect("import");
        assert_eq!(imported, songs);
        let bad = json.replace(SONG_COLLECTION_FORMAT, "something-else");
        assert!(matches!(
            import_song_collection(&bad),
            Err(ContentError::Unsupported(_))
        ));
    }

    #[test]
    fn conversion_uses_theme_styles_and_text_elements() {
        let song = song("Grace");
        let theme = &builtin_themes()[0];
        let presentation = song.to_presentation(theme).expect("convert");
        for slide in &presentation.slides {
            let main = slide
                .elements
                .iter()
                .find(|element| !matches!(element.name.as_str(), "Song title" | "Song footer"))
                .expect("main band");
            let ElementKind::Text(text) = &main.kind else {
                panic!("main band must be text");
            };
            assert_eq!(text.style.font_family, theme.font_family);
            // Slide Settings' song default is 100 px until customised.
            assert_eq!(text.style.font_size, 100.0);
            assert!(text.style.bold);
            assert_eq!(slide.elements[0].name, "Song title");
        }
        assert_eq!(presentation.slides[0].elements[0].bounds.x, 96.0);
    }
}
