//! Font discovery and selection for native text rendering.
//!
//! The bundled Inter face is always registered. System fonts can be scanned so
//! themes can reference common families without downloading anything. Text is
//! rasterized by `ab_glyph`; no browser, HTML engine or web font loader is
//! involved.

use std::sync::Arc;

use ab_glyph::FontVec;
use fontdb::{Database, Family, Query, Style, Weight};

use crate::RenderError;

/// Embedded Inter variable font, licensed under the SIL Open Font License.
const INTER_FONT: &[u8] = include_bytes!("../assets/Inter-Variable.ttf");

/// Font database used by the renderer.
#[derive(Clone)]
pub struct Fonts {
    database: Arc<Database>,
}

impl std::fmt::Debug for Fonts {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("Fonts")
            .field("faces", &self.database.len())
            .finish()
    }
}

impl Default for Fonts {
    fn default() -> Self {
        Self::new()
    }
}

impl Fonts {
    /// Create a font set with the bundled Inter face and installed system
    /// fonts. This performs no network access.
    #[must_use]
    pub fn new() -> Self {
        let mut database = Database::new();
        database.load_font_data(INTER_FONT.to_vec());
        database.load_system_fonts();
        Self {
            database: Arc::new(database),
        }
    }

    /// Create a font set containing only the bundled Inter face. Useful for
    /// deterministic headless rendering and tests.
    #[must_use]
    pub fn embedded_only() -> Self {
        let mut database = Database::new();
        database.load_font_data(INTER_FONT.to_vec());
        Self {
            database: Arc::new(database),
        }
    }

    /// Register an additional font file or in-memory font.
    ///
    /// # Errors
    ///
    /// Returns [`RenderError::Font`] when the file cannot be read.
    pub fn add_font_file(&mut self, path: &std::path::Path) -> Result<(), RenderError> {
        let bytes = std::fs::read(path)
            .map_err(|error| RenderError::Font(format!("{}: {error}", path.display())))?;
        let database = Arc::make_mut(&mut self.database);
        database.load_font_data(bytes);
        Ok(())
    }

    /// Read the actual family name declared inside a font file. Used when an
    /// operator uploads a font whose filename differs from its internal family
    /// name (for example `GreatVibes-Regular.ttf` → `Great Vibes`).
    ///
    /// # Errors
    ///
    /// Returns [`RenderError::Font`] when the file cannot be read or contains
    /// no usable family name.
    pub fn family_from_file(path: &std::path::Path) -> Result<String, RenderError> {
        let bytes = std::fs::read(path)
            .map_err(|error| RenderError::Font(format!("{}: {error}", path.display())))?;
        let mut database = Database::new();
        database.load_font_data(bytes);
        database
            .faces()
            .next()
            .and_then(|face| face.families.first().map(|(name, _)| name.clone()))
            .filter(|name| !name.trim().is_empty())
            .ok_or_else(|| RenderError::Font(format!("{}: no family name", path.display())))
    }

    /// Sorted list of family names currently available to the renderer.
    #[must_use]
    pub fn families(&self) -> Vec<String> {
        let mut names: Vec<String> = self
            .database
            .faces()
            .flat_map(|face| face.families.iter().map(|(name, _)| name.clone()))
            .collect();
        names.sort();
        names.dedup();
        names
    }

    /// Registered face count.
    #[must_use]
    pub fn face_count(&self) -> usize {
        self.database.len()
    }

    /// Whether a family is available (matching is case-insensitive).
    #[must_use]
    pub fn has_family(&self, family: &str) -> bool {
        self.database.faces().any(|face| {
            face.families
                .iter()
                .any(|(name, _)| name.eq_ignore_ascii_case(family))
        })
    }

    fn fallback_family(&self, serif_like: bool) -> String {
        let preferred: &[&str] = if serif_like {
            &[
                "DejaVu Serif",
                "Liberation Serif",
                "Noto Serif",
                "FreeSerif",
                "Nimbus Roman",
                "C059",
                "URW Bookman",
                "Times New Roman",
            ]
        } else {
            &[
                "DejaVu Sans",
                "Liberation Sans",
                "Noto Sans",
                "FreeSans",
                "Lato",
                "Nimbus Sans",
                "Arial",
            ]
        };
        for candidate in preferred {
            if self.has_family(candidate) {
                return (*candidate).to_owned();
            }
        }
        let mut found: Option<String> = None;
        for face in self.database.faces() {
            for (name, _) in &face.families {
                let lower = name.to_ascii_lowercase();
                let matches = if serif_like {
                    (lower.contains("serif") && !lower.contains("sans"))
                        || lower.contains("roman")
                        || lower.contains("bookman")
                } else {
                    lower.contains("sans")
                };
                if matches {
                    found = Some(name.clone());
                    break;
                }
            }
            if found.is_some() {
                break;
            }
        }
        found.unwrap_or_else(|| "Inter".to_owned())
    }

    /// Select and load a face. If the requested family or style is unavailable,
    /// the selection falls back to an installed serif/sans family (or the
    /// embedded Inter face) rather than loading every system font.
    fn load_face(
        &self,
        family: &str,
        bold: bool,
        italic: bool,
    ) -> Result<(FontVec, bool, bool), RenderError> {
        let weight = if bold { Weight::BOLD } else { Weight::NORMAL };
        let style = if italic { Style::Italic } else { Style::Normal };
        let family_lower = family.trim().to_ascii_lowercase();
        let serif_like = matches!(
            family_lower.as_str(),
            "cinzel"
                | "playfair display"
                | "georgia"
                | "times"
                | "times new roman"
                | "garamond"
                | "merriweather"
                | "cormorant garamond"
                | "libre baskerville"
        ) || family_lower.contains("serif");
        let query_family = |name: &str, weight: Weight, style: Style| {
            self.database.query(&Query {
                families: &[Family::Name(name)],
                weight,
                stretch: fontdb::Stretch::Normal,
                style,
            })
        };
        let exact_id = query_family(family.trim(), weight, style)
            .or_else(|| query_family(family.trim(), weight, Style::Normal));
        let chosen_id = exact_id.or_else(|| {
            let fallback = self.fallback_family(serif_like);
            query_family(&fallback, weight, style)
                .or_else(|| query_family(&fallback, weight, Style::Normal))
                .or_else(|| query_family("Inter", weight, style))
                .or_else(|| query_family("Inter", weight, Style::Normal))
        });
        let Some(chosen_id) = chosen_id else {
            return Err(RenderError::Font(format!(
                "no usable font for family {family:?}"
            )));
        };
        let mut candidate_ids = vec![chosen_id];
        if let Some(inter_id) = query_family("Inter", weight, Style::Normal)
            && inter_id != chosen_id
        {
            candidate_ids.push(inter_id);
        }
        for id in candidate_ids {
            let Some((exact_family, face_style, face_weight)) = self.database.face(id).map(|face| {
                (
                    face.families
                        .iter()
                        .any(|(name, _)| name.eq_ignore_ascii_case(family.trim())),
                    face.style,
                    face.weight.0,
                )
            }) else {
                continue;
            };
            let loaded = self.database.with_face_data(id, |data, index| {
                FontVec::try_from_vec_and_index(data.to_vec(), index)
            });
            let Some(Ok(font)) = loaded else {
                continue;
            };
            let actual_italic = matches!(face_style, Style::Italic | Style::Oblique);
            let exact_style = if italic { actual_italic } else { !actual_italic };
            let exact_weight = if bold {
                face_weight >= 600
            } else {
                face_weight < 600
            };
            let synthetic_bold = bold && !exact_weight;
            let synthetic_italic = italic && !exact_style;
            let _ = exact_family;
            return Ok((font, synthetic_bold, synthetic_italic));
        }
        Err(RenderError::Font(format!(
            "no usable font for family {family:?}"
        )))
    }

    /// Load the font for a text element. Returns the font plus synthetic bold
    /// and italic flags when the requested face is unavailable.
    pub(crate) fn resolve(
        &self,
        family: &str,
        bold: bool,
        italic: bool,
    ) -> Result<(FontVec, bool, bool), RenderError> {
        self.load_face(family, bold, italic)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn embedded_font_is_always_available() {
        let fonts = Fonts::embedded_only();
        assert!(fonts.has_family("Inter"));
        assert!(fonts.resolve("Inter", true, true).is_ok());
        // Unknown family falls back rather than failing.
        assert!(
            fonts
                .resolve("Definitely Not Installed", false, false)
                .is_ok()
        );
    }

    #[test]
    fn missing_file_is_a_font_error() {
        let mut fonts = Fonts::embedded_only();
        assert!(
            fonts
                .add_font_file(std::path::Path::new("/definitely/not/a/font.ttf"))
                .is_err()
        );
    }
    #[test]
    fn uploaded_font_family_is_read_from_font_metadata() {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("assets")
            .join("Inter-Variable.ttf");
        assert_eq!(Fonts::family_from_file(&path).expect("family"), "Inter");
    }

}
