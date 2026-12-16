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

    /// Select and load a face. If the requested family or style is unavailable,
    /// the selection falls back through possible matches to any registered face
    /// rather than failing a render.
    fn load_face(
        &self,
        family: &str,
        bold: bool,
        italic: bool,
    ) -> Result<(FontVec, bool, bool), RenderError> {
        let weight = if bold { Weight::BOLD } else { Weight::NORMAL };
        let style = if italic { Style::Italic } else { Style::Normal };
        let family_ref = Family::Name(family);
        let mut candidates = Vec::new();
        if let Some(id) = self.database.query(&Query {
            families: &[family_ref],
            weight,
            stretch: fontdb::Stretch::Normal,
            style,
        }) {
            candidates.push(id);
        }
        if let Some(id) = self.database.query(&Query {
            families: &[family_ref],
            weight,
            stretch: fontdb::Stretch::Normal,
            style: Style::Normal,
        }) {
            candidates.push(id);
        }
        // Generic sans-serif fallback for families that are not installed.
        if let Some(id) = self.database.query(&Query {
            families: &[Family::SansSerif],
            weight,
            stretch: fontdb::Stretch::Normal,
            style,
        }) {
            candidates.push(id);
        }
        candidates.extend(self.database.faces().map(|face| face.id));
        candidates.dedup();
        let mut chosen: Option<(FontVec, bool, bool)> = None;
        for id in candidates {
            if let Some(face) = self.database.face(id) {
                let exact_family = face
                    .families
                    .iter()
                    .any(|(name, _)| name.eq_ignore_ascii_case(family));
                let exact_style = face.style == style || !italic;
                let exact_weight = if bold {
                    face.weight.0 >= 600
                } else {
                    face.weight.0 < 600
                };
                let loaded = self.database.with_face_data(id, |data, index| {
                    FontVec::try_from_vec_and_index(data.to_vec(), index)
                });
                if let Some(Ok(font)) = loaded {
                    let synthetic_bold = bold && !(exact_family && exact_weight);
                    let synthetic_italic = italic && !(exact_family && exact_style);
                    let score =
                        u8::from(!exact_family) + u8::from(!exact_style) + u8::from(!exact_weight);
                    if score == 0 {
                        return Ok((font, false, false));
                    }
                    if chosen.is_none() {
                        chosen = Some((font, synthetic_bold, synthetic_italic));
                    }
                }
            }
        }
        chosen.ok_or_else(|| RenderError::Font(format!("no usable font for family {family:?}")))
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
}
