//! Presentation editing state with selections, clipboard and undo/redo.
//!
//! The editor owns a working copy of a [`Presentation`]. Every mutating
//! operation validates a cloned document first, pushes the previous state to a
//! bounded undo stack and only then publishes the new document. Failed
//! operations leave both the document and history untouched.

use std::collections::BTreeSet;

use serde::{Deserialize, Serialize};

use crate::error::{ContentError, invalid, not_found};
use crate::presentation::{
    Background, BorderStyle, Bounds, Color, Element, ElementAlignment, ElementKind,
    HorizontalAlign, ImageCrop, ImageEffectsPatch, ImageElement, ImageFit, Presentation,
    PresentationMetadata, PresentationSlide, ShapeKind, ShapePatch, ShadowStyle,
    TextStyle, TextStylePatch, Theme, Transition, TransitionKind, VideoEffectsPatch,
    VideoElement, new_id,
};

/// Maximum number of undo snapshots retained.
pub const MAX_HISTORY: usize = 128;

fn no_selection() -> ContentError {
    ContentError::Empty("no slide is selected".to_owned())
}

/// Clipboard contents.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum Clipboard {
    /// One or more copied slides.
    Slides(Vec<PresentationSlide>),
    /// One or more copied elements.
    Elements(Vec<Element>),
}

impl Clipboard {
    /// Number of copied objects.
    #[must_use]
    pub fn len(&self) -> usize {
        match self {
            Self::Slides(slides) => slides.len(),
            Self::Elements(elements) => elements.len(),
        }
    }

    /// Whether the clipboard is empty.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

#[derive(Debug, Clone, PartialEq)]
struct EditorSnapshot {
    presentation: Presentation,
    active_slide: Option<String>,
    selected_slides: BTreeSet<String>,
    selected_elements: BTreeSet<String>,
}

/// Stateful presentation editor.
#[derive(Debug, Clone)]
pub struct PresentationEditor {
    presentation: Presentation,
    active_slide: Option<String>,
    selected_slides: BTreeSet<String>,
    selected_elements: BTreeSet<String>,
    clipboard: Option<Clipboard>,
    undo_stack: Vec<EditorSnapshot>,
    redo_stack: Vec<EditorSnapshot>,
    dirty: bool,
}

impl PresentationEditor {
    /// Open an editor on a validated presentation, selecting its first slide.
    ///
    /// # Errors
    ///
    /// Returns a validation error from [`Presentation::validate`].
    pub fn new(presentation: Presentation) -> Result<Self, ContentError> {
        presentation.validate()?;
        let active = presentation.slides.first().map(|slide| slide.id.clone());
        let mut selected_slides = BTreeSet::new();
        if let Some(id) = &active {
            selected_slides.insert(id.clone());
        }
        Ok(Self {
            presentation,
            active_slide: active,
            selected_slides,
            selected_elements: BTreeSet::new(),
            clipboard: None,
            undo_stack: Vec::new(),
            redo_stack: Vec::new(),
            dirty: false,
        })
    }

    /// Current presentation.
    #[must_use]
    pub const fn presentation(&self) -> &Presentation {
        &self.presentation
    }

    /// Active slide identifier.
    #[must_use]
    pub fn active_slide_id(&self) -> Option<&str> {
        self.active_slide.as_deref()
    }

    /// Active slide, when selected.
    #[must_use]
    pub fn active_slide(&self) -> Option<&PresentationSlide> {
        self.active_slide
            .as_deref()
            .and_then(|id| self.presentation.slide(id))
    }

    /// Selected slide identifiers.
    #[must_use]
    pub const fn selected_slide_ids(&self) -> &BTreeSet<String> {
        &self.selected_slides
    }

    /// Selected element identifiers on the active slide.
    #[must_use]
    pub const fn selected_element_ids(&self) -> &BTreeSet<String> {
        &self.selected_elements
    }

    /// Clipboard contents, if any.
    #[must_use]
    pub const fn clipboard(&self) -> Option<&Clipboard> {
        self.clipboard.as_ref()
    }

    /// Number of undo steps available.
    #[must_use]
    pub fn undo_len(&self) -> usize {
        self.undo_stack.len()
    }

    /// Number of redo steps available.
    #[must_use]
    pub fn redo_len(&self) -> usize {
        self.redo_stack.len()
    }

    /// Whether the document has unsaved changes.
    #[must_use]
    pub const fn is_dirty(&self) -> bool {
        self.dirty
    }

    /// Mark the document as saved.
    pub fn mark_saved(&mut self) {
        self.dirty = false;
    }

    /// Take and replace the working presentation, for example after an undo or
    /// external save. History is preserved and the selection is repaired.
    ///
    /// # Errors
    ///
    /// Returns a validation error when the replacement is invalid.
    pub fn replace_presentation(&mut self, next: Presentation) -> Result<(), ContentError> {
        next.validate()?;
        self.presentation = next;
        self.dirty = false;
        self.repair_selection();
        Ok(())
    }

    fn snapshot(&self) -> EditorSnapshot {
        EditorSnapshot {
            presentation: self.presentation.clone(),
            active_slide: self.active_slide.clone(),
            selected_slides: self.selected_slides.clone(),
            selected_elements: self.selected_elements.clone(),
        }
    }

    fn restore(&mut self, snapshot: EditorSnapshot) {
        self.presentation = snapshot.presentation;
        self.active_slide = snapshot.active_slide;
        self.selected_slides = snapshot.selected_slides;
        self.selected_elements = snapshot.selected_elements;
        self.repair_selection();
        self.dirty = true;
    }

    fn push_undo(&mut self, snapshot: EditorSnapshot) {
        self.undo_stack.push(snapshot);
        if self.undo_stack.len() > MAX_HISTORY {
            self.undo_stack.remove(0);
        }
        self.redo_stack.clear();
    }

    /// Apply a mutation atomically and record history.
    ///
    /// # Errors
    ///
    /// Returns the first domain error without mutating state.
    pub fn transact<T>(
        &mut self,
        mutate: impl FnOnce(&mut Presentation) -> Result<T, ContentError>,
    ) -> Result<T, ContentError> {
        let before = self.snapshot();
        let mut next = self.presentation.clone();
        let value = mutate(&mut next)?;
        next.touch();
        next.validate()?;
        self.presentation = next;
        self.push_undo(before);
        self.dirty = true;
        self.repair_selection();
        Ok(value)
    }

    fn repair_selection(&mut self) {
        if self.presentation.slides.is_empty() {
            self.active_slide = None;
            self.selected_slides.clear();
            self.selected_elements.clear();
            return;
        }
        if self
            .active_slide
            .as_deref()
            .and_then(|id| self.presentation.slide(id))
            .is_none()
        {
            self.active_slide = self
                .presentation
                .slides
                .first()
                .map(|slide| slide.id.clone());
        }
        self.selected_slides
            .retain(|id| self.presentation.slide(id).is_some());
        if let Some(active) = self.active_slide.clone() {
            self.selected_slides.insert(active);
        }
        let valid_elements: BTreeSet<String> = self
            .active_slide
            .as_deref()
            .and_then(|id| self.presentation.slide(id))
            .map(|slide| {
                slide
                    .elements
                    .iter()
                    .map(|element| element.id.clone())
                    .collect()
            })
            .unwrap_or_default();
        self.selected_elements
            .retain(|id| valid_elements.contains(id));
    }

    // ---- Selection -------------------------------------------------------

    /// Select the active slide, optionally keeping the existing selection.
    ///
    /// # Errors
    ///
    /// Returns [`ContentError::NotFound`] for an unknown slide.
    pub fn select_slide(&mut self, slide_id: &str, additive: bool) -> Result<(), ContentError> {
        if self.presentation.slide(slide_id).is_none() {
            return Err(not_found(format!("slide {slide_id}")));
        }
        if additive {
            if self.selected_slides.contains(slide_id) && self.selected_slides.len() > 1 {
                self.selected_slides.remove(slide_id);
            } else {
                self.selected_slides.insert(slide_id.to_owned());
            }
            self.active_slide = Some(slide_id.to_owned());
        } else {
            self.selected_slides.clear();
            self.selected_slides.insert(slide_id.to_owned());
            self.active_slide = Some(slide_id.to_owned());
        }
        self.selected_elements.clear();
        Ok(())
    }

    /// Select exactly the supplied slide ids. Unknown ids are rejected.
    ///
    /// # Errors
    ///
    /// Returns [`ContentError::NotFound`] or [`ContentError::Empty`] when no
    /// slide is supplied.
    pub fn select_slides(&mut self, slide_ids: &[String]) -> Result<(), ContentError> {
        if slide_ids.is_empty() {
            return Err(no_selection());
        }
        for id in slide_ids {
            if self.presentation.slide(id).is_none() {
                return Err(not_found(format!("slide {id}")));
            }
        }
        self.selected_slides = slide_ids.iter().cloned().collect();
        self.active_slide = slide_ids.first().cloned();
        self.selected_elements.clear();
        Ok(())
    }

    /// Select an element on the active slide.
    ///
    /// # Errors
    ///
    /// Returns a not-found or empty-selection error.
    pub fn select_element(&mut self, element_id: &str, additive: bool) -> Result<(), ContentError> {
        let slide = self
            .active_slide
            .as_deref()
            .and_then(|id| self.presentation.slide(id))
            .ok_or_else(no_selection)?;
        if !slide
            .elements
            .iter()
            .any(|element| element.id == element_id)
        {
            return Err(not_found(format!("element {element_id}")));
        }
        if additive {
            if self.selected_elements.contains(element_id) {
                self.selected_elements.remove(element_id);
            } else {
                self.selected_elements.insert(element_id.to_owned());
            }
        } else {
            self.selected_elements.clear();
            self.selected_elements.insert(element_id.to_owned());
        }
        Ok(())
    }

    /// Select every element on the active slide.
    ///
    /// # Errors
    ///
    /// Returns an empty-selection error when no slide is active.
    pub fn select_all_elements(&mut self) -> Result<(), ContentError> {
        let slide = self
            .active_slide
            .as_deref()
            .and_then(|id| self.presentation.slide(id))
            .ok_or_else(no_selection)?;
        self.selected_elements = slide
            .elements
            .iter()
            .map(|element| element.id.clone())
            .collect();
        Ok(())
    }

    /// Clear the element selection without changing the active slide.
    pub fn clear_element_selection(&mut self) {
        self.selected_elements.clear();
    }

    /// Move the active slide selection by `delta`, clamping at the ends.
    pub fn step_slide(&mut self, delta: i32) -> Result<(), ContentError> {
        let Some(active) = self.active_slide.clone() else {
            return Err(no_selection());
        };
        let Some(index) = self.presentation.slide_index(&active) else {
            return Err(no_selection());
        };
        let last = self.presentation.slides.len().saturating_sub(1);
        let next = (index as i64 + i64::from(delta)).clamp(0, last as i64) as usize;
        let id = self.presentation.slides[next].id.clone();
        self.select_slide(&id, false)
    }

    // ---- PresentationSlide operations ------------------------------------------------

    /// Add an empty slide after the active slide and select it.
    ///
    /// # Errors
    ///
    /// Returns a validation error if the slide name cannot be built.
    pub fn add_slide(&mut self) -> Result<String, ContentError> {
        let insert_at = self
            .active_slide
            .as_deref()
            .and_then(|id| self.presentation.slide_index(id))
            .map(|index| index + 1)
            .unwrap_or(self.presentation.slides.len());
        let name = format!("Slide {}", self.presentation.slides.len() + 1);
        let slide = PresentationSlide::new(name);
        let id = slide.id.clone();
        self.transact(|presentation| {
            presentation.slides.insert(insert_at, slide.clone());
            Ok(())
        })?;
        self.active_slide = Some(id.clone());
        self.selected_slides.clear();
        self.selected_slides.insert(id.clone());
        self.selected_elements.clear();
        Ok(id)
    }

    /// Duplicate every selected slide and select the new copies.
    ///
    /// # Errors
    ///
    /// Returns a validation error when the operation would fail.
    pub fn duplicate_selected_slides(&mut self) -> Result<Vec<String>, ContentError> {
        if self.selected_slides.is_empty() {
            return Err(no_selection());
        }
        let selected = self.selected_slides.clone();
        let new_ids = self.transact(|presentation| {
            let mut new_ids = Vec::new();
            let mut index = 0;
            while index < presentation.slides.len() {
                let original_id = presentation.slides[index].id.clone();
                if selected.contains(&original_id) {
                    let mut copy = presentation.slides[index].clone();
                    copy.id = new_id("slide");
                    copy.name = format!("{} copy", copy.name);
                    for element in &mut copy.elements {
                        element.id = new_id("el");
                    }
                    let id = copy.id.clone();
                    presentation.slides.insert(index + 1, copy);
                    new_ids.push(id);
                    index += 2;
                } else {
                    index += 1;
                }
            }
            Ok(new_ids)
        })?;
        self.selected_slides = new_ids.iter().cloned().collect();
        self.active_slide = new_ids.first().cloned();
        self.selected_elements.clear();
        Ok(new_ids)
    }

    /// Delete every selected slide. At least one slide must remain.
    ///
    /// # Errors
    ///
    /// Returns [`ContentError::Invalid`] when every slide would be deleted.
    pub fn delete_selected_slides(&mut self) -> Result<usize, ContentError> {
        if self.selected_slides.is_empty() {
            return Err(no_selection());
        }
        let selected = self.selected_slides.clone();
        let active = self.active_slide.clone();
        let active_index = active
            .as_deref()
            .and_then(|id| self.presentation.slide_index(id))
            .unwrap_or(0);
        let remaining = self
            .presentation
            .slides
            .iter()
            .filter(|slide| !selected.contains(&slide.id))
            .count();
        if remaining == 0 {
            return Err(invalid("a presentation must keep at least one slide"));
        }
        let before_ids: Vec<String> = self
            .presentation
            .slides
            .iter()
            .map(|slide| slide.id.clone())
            .collect();
        let deleted = self.transact(|presentation| {
            presentation
                .slides
                .retain(|slide| !selected.contains(&slide.id));
            Ok(before_ids.len() - presentation.slides.len())
        })?;
        // Prefer the next surviving slide after the old active position,
        // otherwise the closest surviving slide before it.
        let next_active = (0..=active_index)
            .rev()
            .find_map(|index| before_ids.get(index))
            .filter(|id| self.presentation.slide(id).is_some())
            .cloned()
            .or_else(|| {
                before_ids
                    .iter()
                    .skip(active_index)
                    .find(|id| self.presentation.slide(id).is_some())
                    .cloned()
            })
            .or_else(|| {
                self.presentation
                    .slides
                    .first()
                    .map(|slide| slide.id.clone())
            });
        self.active_slide = next_active;
        self.selected_slides.clear();
        if let Some(id) = &self.active_slide {
            self.selected_slides.insert(id.clone());
        }
        self.selected_elements.clear();
        self.repair_selection();
        Ok(deleted)
    }

    /// Move one slide to a new index, clamping to the valid range.
    ///
    /// # Errors
    ///
    /// Returns [`ContentError::NotFound`] for an unknown slide.
    pub fn move_slide(&mut self, slide_id: &str, new_index: usize) -> Result<(), ContentError> {
        self.transact(|presentation| {
            let from = presentation
                .slide_index(slide_id)
                .ok_or_else(|| not_found(format!("slide {slide_id}")))?;
            let slide = presentation.slides.remove(from);
            let target = new_index.min(presentation.slides.len());
            presentation.slides.insert(target, slide);
            Ok(())
        })
    }

    /// Replace the slide order with an explicit permutation.
    ///
    /// # Errors
    ///
    /// Returns [`ContentError::Invalid`] when the order is not a complete
    /// permutation of the current slide identifiers.
    pub fn reorder_slides(&mut self, order: &[String]) -> Result<(), ContentError> {
        self.transact(|presentation| {
            if order.len() != presentation.slides.len() {
                return Err(invalid("reorder must list every slide exactly once"));
            }
            let mut remaining = presentation.slides.clone();
            let mut ordered = Vec::with_capacity(order.len());
            for id in order {
                let Some(index) = remaining.iter().position(|slide| &slide.id == id) else {
                    return Err(invalid(format!(
                        "reorder references unknown or duplicate slide {id:?}"
                    )));
                };
                ordered.push(remaining.remove(index));
            }
            presentation.slides = ordered;
            Ok(())
        })
    }

    /// Rename a slide.
    ///
    /// # Errors
    ///
    /// Returns a not-found error or validation failure.
    pub fn set_slide_name(
        &mut self,
        slide_id: &str,
        name: impl Into<String>,
    ) -> Result<(), ContentError> {
        let name = name.into();
        if name.trim().is_empty() {
            return Err(invalid("slide name must not be empty"));
        }
        self.transact(|presentation| {
            let slide = presentation
                .slide_mut(slide_id)
                .ok_or_else(|| not_found(format!("slide {slide_id}")))?;
            slide.name = name.clone();
            Ok(())
        })
    }

    /// Set slide presenter notes.
    ///
    /// # Errors
    ///
    /// Returns a not-found error.
    pub fn set_slide_notes(
        &mut self,
        slide_id: &str,
        notes: impl Into<String>,
    ) -> Result<(), ContentError> {
        let notes = notes.into();
        self.transact(|presentation| {
            let slide = presentation
                .slide_mut(slide_id)
                .ok_or_else(|| not_found(format!("slide {slide_id}")))?;
            slide.notes = notes.clone();
            Ok(())
        })
    }

    /// Set a slide's auto-advance interval in seconds. Zero means manual.
    ///
    /// # Errors
    ///
    /// Returns a validation or not-found error.
    pub fn set_slide_auto_advance(
        &mut self,
        slide_id: &str,
        seconds: u16,
    ) -> Result<(), ContentError> {
        if seconds > 3_600 {
            return Err(invalid(
                "auto-advance interval must not exceed 3600 seconds",
            ));
        }
        self.transact(|presentation| {
            let slide = presentation
                .slide_mut(slide_id)
                .ok_or_else(|| not_found(format!("slide {slide_id}")))?;
            slide.auto_advance_seconds = seconds;
            Ok(())
        })
    }

    /// Replace presentation-level settings.
    ///
    /// # Errors
    ///
    /// Returns a validation error.
    pub fn set_settings(
        &mut self,
        settings: crate::presentation::PresentationSettings,
    ) -> Result<(), ContentError> {
        settings.validate()?;
        self.transact(|presentation| {
            presentation.settings = settings.clone();
            Ok(())
        })
    }

    /// Hide or unhide a slide.
    ///
    /// # Errors
    ///
    /// Returns a not-found error.
    pub fn set_slide_hidden(&mut self, slide_id: &str, hidden: bool) -> Result<(), ContentError> {
        self.transact(|presentation| {
            let slide = presentation
                .slide_mut(slide_id)
                .ok_or_else(|| not_found(format!("slide {slide_id}")))?;
            slide.hidden = hidden;
            Ok(())
        })
    }

    /// Replace a slide's background.
    ///
    /// # Errors
    ///
    /// Returns a not-found or validation error.
    pub fn set_slide_background(
        &mut self,
        slide_id: &str,
        background: Background,
    ) -> Result<(), ContentError> {
        self.transact(|presentation| {
            let slide = presentation
                .slide_mut(slide_id)
                .ok_or_else(|| not_found(format!("slide {slide_id}")))?;
            slide.background = background.clone();
            slide.background_media = match &background {
                Background::Image { source, .. } if !source.trim().is_empty() => Some(
                    crate::media::MediaBackground::from_source(
                        source.clone(),
                        Some(crate::media::infer_media_kind(source)),
                    ),
                ),
                _ => None,
            };
            Ok(())
        })
    }

    /// Replace a slide's transition.
    ///
    /// # Errors
    ///
    /// Returns a not-found or validation error.
    pub fn set_slide_transition(
        &mut self,
        slide_id: &str,
        transition: Transition,
    ) -> Result<(), ContentError> {
        transition.validate()?;
        self.transact(|presentation| {
            let slide = presentation
                .slide_mut(slide_id)
                .ok_or_else(|| not_found(format!("slide {slide_id}")))?;
            slide.transition = transition.clone();
            Ok(())
        })
    }

    /// Set the same transition on every slide.
    ///
    /// # Errors
    ///
    /// Returns a validation error.
    pub fn set_all_transitions(&mut self, transition: Transition) -> Result<(), ContentError> {
        transition.validate()?;
        self.transact(|presentation| {
            for slide in &mut presentation.slides {
                slide.transition = transition.clone();
            }
            Ok(())
        })
    }

    /// Change the theme reference.
    ///
    /// # Errors
    ///
    /// Returns a validation error for an empty identifier.
    pub fn set_theme(&mut self, theme_id: impl Into<String>) -> Result<(), ContentError> {
        let theme_id = theme_id.into();
        if theme_id.trim().is_empty() {
            return Err(invalid("theme identifier must not be empty"));
        }
        self.transact(|presentation| {
            presentation.theme_id = theme_id.clone();
            Ok(())
        })
    }

    /// Update presentation metadata.
    ///
    /// # Errors
    ///
    /// Returns a validation error when the title is empty.
    pub fn set_metadata(&mut self, metadata: PresentationMetadata) -> Result<(), ContentError> {
        if metadata.title.trim().is_empty() {
            return Err(invalid("presentation title must not be empty"));
        }
        self.transact(|presentation| {
            presentation.metadata = metadata.clone();
            Ok(())
        })
    }

    // ---- Element operations ---------------------------------------------

    /// Add a text element to the active slide and select it.
    ///
    /// # Errors
    ///
    /// Returns a validation or selection error.
    pub fn add_text(
        &mut self,
        content: impl Into<String>,
        bounds: Bounds,
        style: TextStyle,
        name: Option<String>,
    ) -> Result<String, ContentError> {
        let active = self.active_slide.clone().ok_or_else(no_selection)?;
        let mut element = Element::text(content, bounds, style);
        if let Some(name) = name {
            element.name = name;
        }
        let id = element.id.clone();
        self.transact(|presentation| {
            let slide = presentation
                .slide_mut(&active)
                .ok_or_else(|| not_found(format!("slide {active}")))?;
            slide.elements.push(element.clone());
            Ok(())
        })?;
        self.selected_elements.clear();
        self.selected_elements.insert(id.clone());
        Ok(id)
    }

    /// Add an image element to the active slide and select it.
    ///
    /// # Errors
    ///
    /// Returns a validation or selection error.
    pub fn add_image(
        &mut self,
        source: impl Into<String>,
        bounds: Bounds,
        fit: ImageFit,
        alt_text: impl Into<String>,
    ) -> Result<String, ContentError> {
        let active = self.active_slide.clone().ok_or_else(no_selection)?;
        let mut element = Element::image(source, bounds, fit);
        if let ElementKind::Image(image) = &mut element.kind {
            image.alt_text = alt_text.into();
        }
        let id = element.id.clone();
        self.transact(|presentation| {
            let slide = presentation
                .slide_mut(&active)
                .ok_or_else(|| not_found(format!("slide {active}")))?;
            slide.elements.push(element.clone());
            Ok(())
        })?;
        self.selected_elements.clear();
        self.selected_elements.insert(id.clone());
        Ok(id)
    }

    /// Add a video reference to the active slide and select it.
    ///
    /// # Errors
    ///
    /// Returns a validation or selection error.
    pub fn add_video(
        &mut self,
        source: impl Into<String>,
        bounds: Bounds,
        poster: Option<String>,
    ) -> Result<String, ContentError> {
        let active = self.active_slide.clone().ok_or_else(no_selection)?;
        let mut element = Element::video(source, bounds);
        if let ElementKind::Video(video) = &mut element.kind {
            video.poster = poster;
        }
        let id = element.id.clone();
        self.transact(|presentation| {
            let slide = presentation
                .slide_mut(&active)
                .ok_or_else(|| not_found(format!("slide {active}")))?;
            slide.elements.push(element.clone());
            Ok(())
        })?;
        self.selected_elements.clear();
        self.selected_elements.insert(id.clone());
        Ok(id)
    }

    /// Add a shape element to the active slide and select it.
    ///
    /// # Errors
    ///
    /// Returns a validation or selection error.
    pub fn add_shape(
        &mut self,
        shape: ShapeKind,
        bounds: Bounds,
        fill: Color,
        name: Option<String>,
    ) -> Result<String, ContentError> {
        let active = self.active_slide.clone().ok_or_else(no_selection)?;
        let mut element = Element::shape(shape, bounds, fill);
        if let Some(name) = name {
            element.name = name;
        }
        let id = element.id.clone();
        self.transact(|presentation| {
            let slide = presentation
                .slide_mut(&active)
                .ok_or_else(|| not_found(format!("slide {active}")))?;
            slide.elements.push(element.clone());
            Ok(())
        })?;
        self.selected_elements.clear();
        self.selected_elements.insert(id.clone());
        Ok(id)
    }

    /// Replace the text content of a text element.
    ///
    /// # Errors
    ///
    /// Returns a not-found or type mismatch error.
    pub fn set_text_content(
        &mut self,
        element_id: &str,
        content: impl Into<String>,
    ) -> Result<(), ContentError> {
        let active = self.active_slide.clone().ok_or_else(no_selection)?;
        let content = content.into();
        self.transact(|presentation| {
            let slide = presentation
                .slide_mut(&active)
                .ok_or_else(|| not_found(format!("slide {active}")))?;
            let element = slide
                .elements
                .iter_mut()
                .find(|element| element.id == element_id)
                .ok_or_else(|| not_found(format!("element {element_id}")))?;
            let ElementKind::Text(text) = &mut element.kind else {
                return Err(invalid("selected element is not text"));
            };
            text.content = content.clone();
            Ok(())
        })
    }

    /// Apply a partial style update to a text element.
    ///
    /// # Errors
    ///
    /// Returns a not-found, type mismatch or style validation error.
    pub fn update_text_style(
        &mut self,
        element_id: &str,
        patch: TextStylePatch,
    ) -> Result<(), ContentError> {
        let active = self.active_slide.clone().ok_or_else(no_selection)?;
        self.transact(|presentation| {
            let slide = presentation
                .slide_mut(&active)
                .ok_or_else(|| not_found(format!("slide {active}")))?;
            let element = slide
                .elements
                .iter_mut()
                .find(|element| element.id == element_id)
                .ok_or_else(|| not_found(format!("element {element_id}")))?;
            let ElementKind::Text(text) = &mut element.kind else {
                return Err(invalid("selected element is not text"));
            };
            text.style.apply(&patch)
        })
    }

    /// Replace the geometry of an element.
    ///
    /// # Errors
    ///
    /// Returns a not-found or validation error.
    pub fn set_element_bounds(
        &mut self,
        element_id: &str,
        bounds: Bounds,
    ) -> Result<(), ContentError> {
        let active = self.active_slide.clone().ok_or_else(no_selection)?;
        self.transact(|presentation| {
            let slide = presentation
                .slide_mut(&active)
                .ok_or_else(|| not_found(format!("slide {active}")))?;
            let element = slide
                .elements
                .iter_mut()
                .find(|element| element.id == element_id)
                .ok_or_else(|| not_found(format!("element {element_id}")))?;
            element.bounds = bounds;
            Ok(())
        })
    }

    /// Change image fit or source.
    ///
    /// # Errors
    ///
    /// Returns a not-found, type mismatch or validation error.
    pub fn update_image(
        &mut self,
        element_id: &str,
        source: Option<String>,
        fit: Option<ImageFit>,
        alt_text: Option<String>,
    ) -> Result<(), ContentError> {
        let active = self.active_slide.clone().ok_or_else(no_selection)?;
        self.transact(|presentation| {
            let slide = presentation
                .slide_mut(&active)
                .ok_or_else(|| not_found(format!("slide {active}")))?;
            let element = slide
                .elements
                .iter_mut()
                .find(|element| element.id == element_id)
                .ok_or_else(|| not_found(format!("element {element_id}")))?;
            let ElementKind::Image(image) = &mut element.kind else {
                return Err(invalid("selected element is not an image"));
            };
            if let Some(source) = source {
                if source.trim().is_empty() {
                    return Err(invalid("image source must not be empty"));
                }
                image.source = source;
            }
            if let Some(fit) = fit {
                image.fit = fit;
            }
            if let Some(alt_text) = alt_text {
                image.alt_text = alt_text;
            }
            Ok(())
        })
    }

    /// Change video reference metadata. Playback is intentionally out of scope.
    ///
    /// # Errors
    ///
    /// Returns a not-found or type mismatch error.
    pub fn update_video(
        &mut self,
        element_id: &str,
        source: Option<String>,
        poster: Option<Option<String>>,
        autoplay: Option<bool>,
        loop_playback: Option<bool>,
        muted: Option<bool>,
    ) -> Result<(), ContentError> {
        let active = self.active_slide.clone().ok_or_else(no_selection)?;
        self.transact(|presentation| {
            let slide = presentation
                .slide_mut(&active)
                .ok_or_else(|| not_found(format!("slide {active}")))?;
            let element = slide
                .elements
                .iter_mut()
                .find(|element| element.id == element_id)
                .ok_or_else(|| not_found(format!("element {element_id}")))?;
            let ElementKind::Video(video) = &mut element.kind else {
                return Err(invalid("selected element is not a video reference"));
            };
            if let Some(source) = source {
                if source.trim().is_empty() {
                    return Err(invalid("video source must not be empty"));
                }
                video.source = source;
            }
            if let Some(poster) = poster {
                video.poster = poster;
            }
            if let Some(value) = autoplay {
                video.autoplay = value;
            }
            if let Some(value) = loop_playback {
                video.loop_playback = value;
            }
            if let Some(value) = muted {
                video.muted = value;
            }
            Ok(())
        })
    }

    /// Apply a partial update to a shape element.
    ///
    /// # Errors
    ///
    /// Returns a not-found, type mismatch or validation error.
    pub fn update_shape(&mut self, element_id: &str, patch: ShapePatch) -> Result<(), ContentError> {
        let active = self.active_slide.clone().ok_or_else(no_selection)?;
        self.transact(|presentation| {
            let slide = presentation
                .slide_mut(&active)
                .ok_or_else(|| not_found(format!("slide {active}")))?;
            let element = slide
                .elements
                .iter_mut()
                .find(|element| element.id == element_id)
                .ok_or_else(|| not_found(format!("element {element_id}")))?;
            let ElementKind::Shape(shape) = &mut element.kind else {
                return Err(invalid("selected element is not a shape"));
            };
            if let Some(value) = patch.shape {
                shape.shape = value;
            }
            if let Some(value) = patch.fill {
                shape.fill = value;
            }
            if let Some(value) = patch.gradient {
                shape.gradient = value;
            }
            if let Some(value) = patch.border_color {
                shape.border_color = value;
            }
            if let Some(value) = patch.border_width {
                shape.border_width = value;
            }
            if let Some(value) = patch.border_style {
                shape.border_style = value;
            }
            if let Some(value) = patch.radius {
                shape.radius = value;
            }
            if let Some(value) = patch.shadow {
                shape.shadow = value;
            }
            Ok(())
        })
    }

    /// Apply image crop, framing and effect properties.
    ///
    /// # Errors
    ///
    /// Returns a not-found, type mismatch or validation error.
    pub fn update_image_effects(
        &mut self,
        element_id: &str,
        patch: ImageEffectsPatch,
    ) -> Result<(), ContentError> {
        let active = self.active_slide.clone().ok_or_else(no_selection)?;
        self.transact(|presentation| {
            let slide = presentation
                .slide_mut(&active)
                .ok_or_else(|| not_found(format!("slide {active}")))?;
            let element = slide
                .elements
                .iter_mut()
                .find(|element| element.id == element_id)
                .ok_or_else(|| not_found(format!("element {element_id}")))?;
            let ElementKind::Image(image) = &mut element.kind else {
                return Err(invalid("selected element is not an image"));
            };
            if let Some(value) = patch.crop {
                image.crop = value;
            }
            if let Some(value) = patch.radius {
                image.radius = value;
            }
            if let Some(value) = patch.border_color {
                image.border_color = value;
            }
            if let Some(value) = patch.border_width {
                image.border_width = value;
            }
            if let Some(value) = patch.border_style {
                image.border_style = value;
            }
            if let Some(value) = patch.shadow {
                image.shadow = value;
            }
            if let Some(value) = patch.lock_aspect {
                image.lock_aspect = value;
            }
            Ok(())
        })
    }

    /// Apply video framing, effect and playback properties.
    ///
    /// # Errors
    ///
    /// Returns a not-found, type mismatch or validation error.
    pub fn update_video_effects(
        &mut self,
        element_id: &str,
        patch: VideoEffectsPatch,
    ) -> Result<(), ContentError> {
        let active = self.active_slide.clone().ok_or_else(no_selection)?;
        self.transact(|presentation| {
            let slide = presentation
                .slide_mut(&active)
                .ok_or_else(|| not_found(format!("slide {active}")))?;
            let element = slide
                .elements
                .iter_mut()
                .find(|element| element.id == element_id)
                .ok_or_else(|| not_found(format!("element {element_id}")))?;
            let ElementKind::Video(video) = &mut element.kind else {
                return Err(invalid("selected element is not a video reference"));
            };
            if let Some(value) = patch.fit {
                video.fit = value;
            }
            if let Some(value) = patch.radius {
                video.radius = value;
            }
            if let Some(value) = patch.border_color {
                video.border_color = value;
            }
            if let Some(value) = patch.border_width {
                video.border_width = value;
            }
            if let Some(value) = patch.border_style {
                video.border_style = value;
            }
            if let Some(value) = patch.shadow {
                video.shadow = value;
            }
            if let Some(value) = patch.lock_aspect {
                video.lock_aspect = value;
            }
            if let Some(value) = patch.volume {
                video.volume = value;
            }
            if let Some(value) = patch.start_ms {
                video.start_ms = value;
            }
            Ok(())
        })
    }

    /// Rename an element layer.
    ///
    /// # Errors
    ///
    /// Returns a not-found or validation error.
    pub fn set_element_name(
        &mut self,
        element_id: &str,
        name: impl Into<String>,
    ) -> Result<(), ContentError> {
        let active = self.active_slide.clone().ok_or_else(no_selection)?;
        let name = name.into();
        if name.trim().is_empty() {
            return Err(invalid("element name must not be empty"));
        }
        self.transact(|presentation| {
            let slide = presentation
                .slide_mut(&active)
                .ok_or_else(|| not_found(format!("slide {active}")))?;
            let element = slide
                .elements
                .iter_mut()
                .find(|element| element.id == element_id)
                .ok_or_else(|| not_found(format!("element {element_id}")))?;
            element.name = name.clone();
            Ok(())
        })
    }

    /// Update element geometry, rotation and opacity in one transaction.
    ///
    /// # Errors
    ///
    /// Returns a not-found, locked or validation error.
    pub fn set_element_transform(
        &mut self,
        element_id: &str,
        bounds: Option<Bounds>,
        rotation_degrees: Option<f32>,
        opacity: Option<f32>,
    ) -> Result<(), ContentError> {
        let active = self.active_slide.clone().ok_or_else(no_selection)?;
        self.transact(|presentation| {
            let slide = presentation
                .slide_mut(&active)
                .ok_or_else(|| not_found(format!("slide {active}")))?;
            let element = slide
                .elements
                .iter_mut()
                .find(|element| element.id == element_id)
                .ok_or_else(|| not_found(format!("element {element_id}")))?;
            if element.locked {
                return Err(invalid("element is locked"));
            }
            if let Some(bounds) = bounds {
                element.bounds = bounds;
            }
            if let Some(rotation) = rotation_degrees {
                if !rotation.is_finite() {
                    return Err(invalid("rotation must be finite"));
                }
                element.rotation_degrees = rotation;
            }
            if let Some(opacity) = opacity {
                element.opacity = opacity;
            }
            element.validate()
        })
    }

    /// Move an element to a new paint-order index on the active slide.
    ///
    /// # Errors
    ///
    /// Returns a not-found or out-of-range error.
    pub fn reorder_element(
        &mut self,
        element_id: &str,
        new_index: usize,
    ) -> Result<(), ContentError> {
        let active = self.active_slide.clone().ok_or_else(no_selection)?;
        self.transact(|presentation| {
            let slide = presentation
                .slide_mut(&active)
                .ok_or_else(|| not_found(format!("slide {active}")))?;
            let index = slide
                .elements
                .iter()
                .position(|element| element.id == element_id)
                .ok_or_else(|| not_found(format!("element {element_id}")))?;
            if new_index >= slide.elements.len() {
                return Err(invalid("element order index is out of range"));
            }
            let element = slide.elements.remove(index);
            slide.elements.insert(new_index, element);
            Ok(())
        })
    }

    /// Group selected elements under a shared group id.
    ///
    /// # Errors
    ///
    /// Returns an empty-selection error when fewer than two elements are selected.
    pub fn group_selected_elements(&mut self) -> Result<String, ContentError> {
        let active = self.active_slide.clone().ok_or_else(no_selection)?;
        if self.selected_elements.len() < 2 {
            return Err(ContentError::Empty(
                "select at least two elements to group".to_owned(),
            ));
        }
        let selected = self.selected_elements.clone();
        let group_id = new_id("group");
        let id = group_id.clone();
        self.transact(|presentation| {
            let slide = presentation
                .slide_mut(&active)
                .ok_or_else(|| not_found(format!("slide {active}")))?;
            for element in &mut slide.elements {
                if selected.contains(&element.id) {
                    element.group_id = Some(group_id.clone());
                }
            }
            Ok(())
        })?;
        Ok(id)
    }

    /// Clear group membership for selected elements.
    ///
    /// # Errors
    ///
    /// Returns an empty-selection error when no element is selected.
    pub fn ungroup_selected_elements(&mut self) -> Result<usize, ContentError> {
        let active = self.active_slide.clone().ok_or_else(no_selection)?;
        if self.selected_elements.is_empty() {
            return Err(ContentError::Empty("no element is selected".to_owned()));
        }
        let selected = self.selected_elements.clone();
        self.transact(|presentation| {
            let slide = presentation
                .slide_mut(&active)
                .ok_or_else(|| not_found(format!("slide {active}")))?;
            let mut changed = 0;
            for element in &mut slide.elements {
                if selected.contains(&element.id) && element.group_id.take().is_some() {
                    changed += 1;
                }
            }
            Ok(changed)
        })
    }

    /// Duplicate selected elements in place with fresh ids and a small offset.
    ///
    /// # Errors
    ///
    /// Returns an empty-selection error when nothing is selected.
    pub fn duplicate_selected_elements(&mut self) -> Result<Vec<String>, ContentError> {
        let active = self.active_slide.clone().ok_or_else(no_selection)?;
        if self.selected_elements.is_empty() {
            return Err(ContentError::Empty("no element is selected".to_owned()));
        }
        let selected = self.selected_elements.clone();
        let ids = self.transact(|presentation| {
            let slide = presentation
                .slide_mut(&active)
                .ok_or_else(|| not_found(format!("slide {active}")))?;
            let clones: Vec<Element> = slide
                .elements
                .iter()
                .filter(|element| selected.contains(&element.id))
                .cloned()
                .collect();
            let mut ids = Vec::new();
            for mut element in clones {
                element.id = new_id("el");
                element.name = format!("{} copy", element.name);
                element.bounds.x += 24.0;
                element.bounds.y += 24.0;
                element.validate()?;
                ids.push(element.id.clone());
                slide.elements.push(element);
            }
            Ok(ids)
        })?;
        self.selected_elements = ids.iter().cloned().collect();
        Ok(ids)
    }

    /// Align selected elements relative to their combined bounds.
    ///
    /// # Errors
    ///
    /// Returns an empty-selection error when no element is selected.
    pub fn align_selected_elements(
        &mut self,
        alignment: ElementAlignment,
    ) -> Result<(), ContentError> {
        let active = self.active_slide.clone().ok_or_else(no_selection)?;
        if self.selected_elements.is_empty() {
            return Err(ContentError::Empty("no element is selected".to_owned()));
        }
        let selected = self.selected_elements.clone();
        self.transact(|presentation| {
            let slide = presentation
                .slide_mut(&active)
                .ok_or_else(|| not_found(format!("slide {active}")))?;
            let bounds: Vec<Bounds> = slide
                .elements
                .iter()
                .filter(|element| selected.contains(&element.id) && !element.locked)
                .map(|element| element.bounds)
                .collect();
            if bounds.is_empty() {
                return Err(ContentError::Empty(
                    "no unlocked element is selected".to_owned(),
                ));
            }
            let min_x = bounds.iter().map(|b| b.x).fold(f32::INFINITY, f32::min);
            let max_right = bounds
                .iter()
                .map(|b| b.x + b.width)
                .fold(f32::NEG_INFINITY, f32::max);
            let min_y = bounds.iter().map(|b| b.y).fold(f32::INFINITY, f32::min);
            let max_bottom = bounds
                .iter()
                .map(|b| b.y + b.height)
                .fold(f32::NEG_INFINITY, f32::max);
            let center_x = (min_x + max_right) / 2.0;
            let center_y = (min_y + max_bottom) / 2.0;
            for element in &mut slide.elements {
                if !selected.contains(&element.id) || element.locked {
                    continue;
                }
                match alignment {
                    ElementAlignment::Left => element.bounds.x = min_x,
                    ElementAlignment::CenterHorizontal => {
                        element.bounds.x = center_x - element.bounds.width / 2.0;
                    }
                    ElementAlignment::Right => {
                        element.bounds.x = max_right - element.bounds.width;
                    }
                    ElementAlignment::Top => element.bounds.y = min_y,
                    ElementAlignment::Middle => {
                        element.bounds.y = center_y - element.bounds.height / 2.0;
                    }
                    ElementAlignment::Bottom => {
                        element.bounds.y = max_bottom - element.bounds.height;
                    }
                }
                element.validate()?;
            }
            Ok(())
        })
    }

    /// Apply a built-in layout to the active slide, optionally replacing
    /// existing elements.
    ///
    /// # Errors
    ///
    /// Returns an empty-selection or validation error.
    pub fn apply_layout(
        &mut self,
        layout_id: &str,
        theme: &Theme,
        replace: bool,
    ) -> Result<usize, ContentError> {
        let active = self.active_slide.clone().ok_or_else(no_selection)?;
        let count = self.transact(|presentation| {
            let slide = presentation
                .slide_mut(&active)
                .ok_or_else(|| not_found(format!("slide {active}")))?;
            let count = crate::presentation_layouts::apply_layout_to_slide(
                slide,
                layout_id,
                theme,
                replace,
            );
            slide.validate()?;
            Ok(count)
        })?;
        if replace {
            self.selected_elements.clear();
        }
        Ok(count)
    }

    /// Set visibility of an element.
    ///
    /// # Errors
    ///
    /// Returns a not-found error.
    pub fn set_element_visible(
        &mut self,
        element_id: &str,
        visible: bool,
    ) -> Result<(), ContentError> {
        let active = self.active_slide.clone().ok_or_else(no_selection)?;
        self.transact(|presentation| {
            let slide = presentation
                .slide_mut(&active)
                .ok_or_else(|| not_found(format!("slide {active}")))?;
            let element = slide
                .elements
                .iter_mut()
                .find(|element| element.id == element_id)
                .ok_or_else(|| not_found(format!("element {element_id}")))?;
            element.visible = visible;
            Ok(())
        })
    }

    /// Set lock state of an element.
    ///
    /// # Errors
    ///
    /// Returns a not-found error.
    pub fn set_element_locked(
        &mut self,
        element_id: &str,
        locked: bool,
    ) -> Result<(), ContentError> {
        let active = self.active_slide.clone().ok_or_else(no_selection)?;
        self.transact(|presentation| {
            let slide = presentation
                .slide_mut(&active)
                .ok_or_else(|| not_found(format!("slide {active}")))?;
            let element = slide
                .elements
                .iter_mut()
                .find(|element| element.id == element_id)
                .ok_or_else(|| not_found(format!("element {element_id}")))?;
            element.locked = locked;
            Ok(())
        })
    }

    /// Delete every selected element on the active slide.
    ///
    /// # Errors
    ///
    /// Returns [`ContentError::Empty`] when no element is selected.
    pub fn delete_selected_elements(&mut self) -> Result<usize, ContentError> {
        let active = self.active_slide.clone().ok_or_else(no_selection)?;
        if self.selected_elements.is_empty() {
            return Err(ContentError::Empty("no element is selected".to_owned()));
        }
        let selected = self.selected_elements.clone();
        let deleted = self.transact(|presentation| {
            let slide = presentation
                .slide_mut(&active)
                .ok_or_else(|| not_found(format!("slide {active}")))?;
            let before = slide.elements.len();
            slide
                .elements
                .retain(|element| !selected.contains(&element.id));
            Ok(before - slide.elements.len())
        })?;
        self.selected_elements.clear();
        Ok(deleted)
    }

    /// Move all selected elements by a delta.
    ///
    /// # Errors
    ///
    /// Returns an empty-selection error or a validation error.
    pub fn nudge_selected_elements(&mut self, dx: f32, dy: f32) -> Result<(), ContentError> {
        let active = self.active_slide.clone().ok_or_else(no_selection)?;
        if self.selected_elements.is_empty() {
            return Err(ContentError::Empty("no element is selected".to_owned()));
        }
        let selected = self.selected_elements.clone();
        self.transact(|presentation| {
            let slide = presentation
                .slide_mut(&active)
                .ok_or_else(|| not_found(format!("slide {active}")))?;
            for element in &mut slide.elements {
                if selected.contains(&element.id) {
                    if element.locked {
                        continue;
                    }
                    element.bounds.x += dx;
                    element.bounds.y += dy;
                    element
                        .bounds
                        .validate("element")
                        .map_err(|error| invalid(error.to_string()))?;
                }
            }
            Ok(())
        })
    }

    // ---- Clipboard -------------------------------------------------------

    /// Copy selected elements when any exist, otherwise selected slides.
    ///
    /// # Errors
    ///
    /// Returns an empty-selection error when nothing can be copied.
    pub fn copy(&mut self) -> Result<usize, ContentError> {
        if !self.selected_elements.is_empty() {
            let active = self.active_slide.clone().ok_or_else(no_selection)?;
            let slide = self
                .presentation
                .slide(&active)
                .ok_or_else(|| not_found(format!("slide {active}")))?;
            let elements: Vec<Element> = slide
                .elements
                .iter()
                .filter(|element| self.selected_elements.contains(&element.id))
                .cloned()
                .collect();
            if elements.is_empty() {
                return Err(ContentError::Empty("nothing is selected".to_owned()));
            }
            let count = elements.len();
            self.clipboard = Some(Clipboard::Elements(elements));
            return Ok(count);
        }
        if self.selected_slides.is_empty() {
            return Err(ContentError::Empty("nothing is selected".to_owned()));
        }
        let slides: Vec<PresentationSlide> = self
            .presentation
            .slides
            .iter()
            .filter(|slide| self.selected_slides.contains(&slide.id))
            .cloned()
            .collect();
        let count = slides.len();
        self.clipboard = Some(Clipboard::Slides(slides));
        Ok(count)
    }

    /// Paste clipboard contents into the presentation.
    ///
    /// Slides are inserted after the active slide; elements are inserted into
    /// the active slide with a small offset. Pasted objects always receive new
    /// stable identifiers.
    ///
    /// # Errors
    ///
    /// Returns [`ContentError::Empty`] when the clipboard is empty or no slide
    /// is active.
    pub fn paste(&mut self) -> Result<(), ContentError> {
        let Some(clipboard) = self.clipboard.clone() else {
            return Err(ContentError::Empty("clipboard is empty".to_owned()));
        };
        match clipboard {
            Clipboard::Slides(slides) => {
                let insert_at = self
                    .active_slide
                    .as_deref()
                    .and_then(|id| self.presentation.slide_index(id))
                    .map(|index| index + 1)
                    .unwrap_or(self.presentation.slides.len());
                let mut pasted_ids = Vec::new();
                let mut pasted = Vec::new();
                for mut slide in slides {
                    slide.id = new_id("slide");
                    for element in &mut slide.elements {
                        element.id = new_id("el");
                    }
                    pasted_ids.push(slide.id.clone());
                    pasted.push(slide);
                }
                self.transact(|presentation| {
                    for (offset, slide) in pasted.iter().enumerate() {
                        presentation
                            .slides
                            .insert(insert_at + offset, slide.clone());
                    }
                    Ok(())
                })?;
                self.selected_elements.clear();
                self.selected_slides = pasted_ids.iter().cloned().collect();
                self.active_slide = pasted_ids.first().cloned();
            }
            Clipboard::Elements(elements) => {
                let active = self.active_slide.clone().ok_or_else(no_selection)?;
                let mut new_ids = Vec::new();
                let mut pasted = Vec::new();
                for mut element in elements {
                    element.id = new_id("el");
                    element.bounds.x += 24.0;
                    element.bounds.y += 24.0;
                    new_ids.push(element.id.clone());
                    pasted.push(element);
                }
                self.transact(|presentation| {
                    let slide = presentation
                        .slide_mut(&active)
                        .ok_or_else(|| not_found(format!("slide {active}")))?;
                    slide.elements.extend(pasted.iter().cloned());
                    Ok(())
                })?;
                self.selected_elements = new_ids.into_iter().collect();
            }
        }
        Ok(())
    }

    // ---- History ---------------------------------------------------------

    /// Undo the most recent change.
    ///
    /// # Errors
    ///
    /// Returns [`ContentError::Empty`] when history is exhausted.
    pub fn undo(&mut self) -> Result<(), ContentError> {
        let Some(previous) = self.undo_stack.pop() else {
            return Err(ContentError::Empty("nothing to undo".to_owned()));
        };
        let current = self.snapshot();
        self.redo_stack.push(current);
        self.restore(previous);
        Ok(())
    }

    /// Redo the most recently undone change.
    ///
    /// # Errors
    ///
    /// Returns [`ContentError::Empty`] when history is exhausted.
    pub fn redo(&mut self) -> Result<(), ContentError> {
        let Some(next) = self.redo_stack.pop() else {
            return Err(ContentError::Empty("nothing to redo".to_owned()));
        };
        let current = self.snapshot();
        self.undo_stack.push(current);
        self.restore(next);
        Ok(())
    }
}

/// Project the first text element of a slide with the supplied fallback style.
/// Used by conversions and by the studio's legacy editor projection.
#[must_use]
pub fn slide_text_or_placeholder(
    slide: &PresentationSlide,
    theme: &Theme,
    fallback: &str,
) -> (String, TextStyle) {
    if let Some(text) = slide.first_text() {
        (text.content.clone(), text.style.clone())
    } else {
        (fallback.to_owned(), theme.body_style())
    }
}

/// Helper used by content conversions: create a body text element filling most
/// of a slide with centered text.
#[must_use]
pub fn body_text_element(text: impl Into<String>, style: TextStyle) -> Element {
    let mut element = Element::text(text, Bounds::new(160.0, 170.0, 1600.0, 740.0), style);
    element.name = "Body".to_owned();
    element
}

/// Helper for image elements that should fill a presentation together with a
/// background, leaving room for a caption.
#[must_use]
pub fn full_slide_image(source: impl Into<String>, fit: ImageFit) -> ImageElement {
    ImageElement {
        source: source.into(),
        fit,
        alt_text: String::new(),
        crop: ImageCrop::default(),
        radius: 0.0,
        border_color: Color::WHITE,
        border_width: 0.0,
        border_style: BorderStyle::Solid,
        shadow: ShadowStyle::default(),
        lock_aspect: true,
    }
}

/// Convenience for setting bold/italic alignment in one call on the legacy
/// editor boundary.
#[must_use]
pub fn text_style_patch(
    bold: Option<bool>,
    italic: Option<bool>,
    align: Option<HorizontalAlign>,
    font_size: Option<f32>,
    color: Option<Color>,
) -> TextStylePatch {
    TextStylePatch {
        bold,
        italic,
        align,
        font_size,
        color,
        ..TextStylePatch::default()
    }
}

/// Convenience used by tests and conversions to construct a video element
/// with explicit playback hints.
#[must_use]
pub fn video_reference(
    source: impl Into<String>,
    bounds: Bounds,
    autoplay: bool,
    loop_playback: bool,
    muted: bool,
) -> Element {
    let mut element = Element::video(source, bounds);
    if let ElementKind::Video(video) = &mut element.kind {
        let VideoElement {
            autoplay: autoplay_field,
            loop_playback: loop_field,
            muted: muted_field,
            ..
        } = video;
        *autoplay_field = autoplay;
        *loop_field = loop_playback;
        *muted_field = muted;
    }
    element
}

/// Validate a transition kind and duration from primitive values.
///
/// # Errors
///
/// Returns a validation error for an unsupported duration.
pub fn make_transition(kind: TransitionKind, duration_ms: u16) -> Result<Transition, ContentError> {
    let transition = Transition { kind, duration_ms };
    transition.validate()?;
    Ok(transition)
}

/// Locate an element in a slide, read-only.
///
/// # Errors
///
/// Returns a not-found error.
pub fn element_in_slide<'a>(
    slide: &'a PresentationSlide,
    element_id: &str,
) -> Result<&'a Element, ContentError> {
    slide
        .elements
        .iter()
        .find(|element| element.id == element_id)
        .ok_or_else(|| not_found(format!("element {element_id}")))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn editor() -> PresentationEditor {
        PresentationEditor::new(Presentation::new("Sunday")).expect("valid presentation")
    }

    #[test]
    fn new_editor_selects_first_slide_and_validates() {
        let editor = editor();
        assert_eq!(editor.presentation().slides.len(), 1);
        assert_eq!(
            editor.active_slide_id(),
            Some(editor.presentation().slides[0].id.as_str())
        );
    }

    #[test]
    fn add_duplicate_delete_and_reorder_are_undoable() {
        let mut editor = editor();
        let original = editor.presentation().slides[0].id.clone();
        let added = editor.add_slide().expect("add");
        assert_eq!(editor.presentation().slides.len(), 2);
        editor.select_slide(&original, false).expect("select");
        let copies = editor.duplicate_selected_slides().expect("duplicate");
        assert_eq!(editor.presentation().slides.len(), 3);
        assert_ne!(copies[0], original);
        editor
            .reorder_slides(&[added.clone(), copies[0].clone(), original.clone()])
            .expect("reorder");
        assert_eq!(editor.presentation().slides[0].id, added);
        editor.select_slide(&added, false).expect("select");
        editor.delete_selected_slides().expect("delete");
        assert_eq!(editor.presentation().slides.len(), 2);
        editor.undo().expect("undo delete");
        assert_eq!(editor.presentation().slides.len(), 3);
        editor.redo().expect("redo delete");
        assert_eq!(editor.presentation().slides.len(), 2);
    }

    #[test]
    fn element_editing_formatting_copy_paste_and_multi_selection() {
        let mut editor = editor();
        let slide = editor.active_slide_id().expect("slide").to_owned();
        let first = editor
            .add_text(
                "Hello",
                Bounds::new(100.0, 100.0, 600.0, 200.0),
                TextStyle::default(),
                None,
            )
            .expect("text");
        let second = editor
            .add_image(
                "media/one.png",
                Bounds::new(200.0, 200.0, 500.0, 300.0),
                ImageFit::Contain,
                "",
            )
            .expect("image");
        editor.select_element(&first, false).expect("select");
        editor.select_element(&second, true).expect("multi select");
        assert_eq!(editor.selected_element_ids().len(), 2);
        assert_eq!(editor.copy().expect("copy"), 2);
        editor.paste().expect("paste");
        // Two inserted elements plus the original title placeholder.
        assert_eq!(editor.active_slide().expect("slide").elements.len(), 5);
        assert_eq!(editor.selected_element_ids().len(), 2);

        editor.select_element(&first, false).expect("select");
        editor
            .update_text_style(
                &first,
                TextStylePatch {
                    bold: Some(true),
                    font_size: Some(72.0),
                    color: Some(Color::from_hex("#FF0000").expect("color")),
                    ..TextStylePatch::default()
                },
            )
            .expect("style");
        {
            let element = editor
                .active_slide()
                .expect("slide")
                .elements
                .iter()
                .find(|element| element.id == first)
                .expect("first element");
            let ElementKind::Text(text) = &element.kind else {
                panic!("expected text");
            };
            assert!(text.style.bold);
            assert_eq!(text.style.font_size, 72.0);
            assert_eq!(text.style.color, Color::rgb(255, 0, 0));
        }
        let bounds = editor
            .active_slide()
            .expect("slide")
            .elements
            .iter()
            .find(|element| element.id == first)
            .expect("first element")
            .bounds;
        editor.nudge_selected_elements(10.0, -5.0).expect("nudge");
        assert_eq!(
            editor
                .active_slide()
                .expect("slide")
                .elements
                .iter()
                .find(|element| element.id == first)
                .expect("first element")
                .bounds
                .x,
            bounds.x + 10.0
        );

        editor
            .set_slide_background(
                &slide,
                Background::Solid {
                    color: Color::BLACK,
                },
            )
            .expect("bg");
        editor
            .set_slide_transition(&slide, Transition::default())
            .expect("transition");
        editor.undo().expect("undo transition");
        editor.undo().expect("undo background");
        editor.undo().expect("undo nudge");
        editor.undo().expect("undo style");
        let style = editor
            .active_slide()
            .expect("slide")
            .elements
            .iter()
            .find(|element| element.id == first)
            .expect("first element");
        let ElementKind::Text(text) = &style.kind else {
            panic!("expected text");
        };
        assert!(!text.style.bold);
    }

    #[test]
    fn failed_operations_leave_history_untouched() {
        let mut editor = editor();
        let before = editor.presentation().clone();
        let error = editor
            .delete_selected_slides()
            .expect_err("cannot delete the only slide");
        assert!(error.to_string().contains("at least one"));
        assert_eq!(editor.presentation(), &before);
        assert_eq!(editor.undo_len(), 0);
        assert!(editor.paste().is_err());
    }

    #[test]
    fn multi_slide_selection_and_move() {
        let mut editor = editor();
        let first = editor.presentation().slides[0].id.clone();
        let second = editor.add_slide().expect("add");
        let third = editor.add_slide().expect("add");
        editor
            .select_slides(&[first.clone(), third.clone()])
            .expect("multi");
        assert_eq!(editor.selected_slide_ids().len(), 2);
        editor.move_slide(&third, 0).expect("move");
        assert_eq!(editor.presentation().slides[0].id, third);
        assert_eq!(editor.presentation().slides[2].id, second);
    }

    #[test]
    fn image_and_video_insertion() {
        let mut editor = editor();
        editor
            .add_image(
                "media/photo.jpg",
                Bounds::new(0.0, 0.0, 1920.0, 1080.0),
                ImageFit::Cover,
                "photo",
            )
            .expect("image");
        editor
            .add_video(
                "media/clip.mp4",
                Bounds::new(100.0, 100.0, 800.0, 450.0),
                None,
            )
            .expect("video");
        let slide = editor.active_slide().expect("slide");
        assert_eq!(slide.elements.len(), 3);
        assert!(matches!(slide.elements[1].kind, ElementKind::Image(_)));
        assert!(matches!(slide.elements[2].kind, ElementKind::Video(_)));
    }
}
