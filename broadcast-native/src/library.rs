//! Scene library store — port of `src/scene/store.ts`.
//!
//! Holds the scenes plus the two independent programme/preview selections:
//!
//!  * `active_scene_id` — the scene on air (rendered by Programme, outputs and
//!    the stream).
//!  * `preview_scene_id` — the scene being prepared; never shown on an output
//!    until taken live.
//!
//! Selecting a preview scene never mutates the active scene, and taking the
//! preview live never changes what is queued in preview as a side effect of
//! rendering. (Taking live updates `active_scene_id` to the preview's id; the
//! preview selection itself remains valid.)

use serde::{Deserialize, Serialize};

use crate::scene::model::{
    SCENE_VERSION, SceneDocument, SceneElement, create_id, normalise_scene, now_millis,
};
use crate::scene::presets::default_scenes;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SceneLibrary {
    pub scenes: Vec<SceneDocument>,
    /// The scene currently on air.
    pub active_scene_id: String,
    /// The scene being prepared.
    pub preview_scene_id: String,
}

impl Default for SceneLibrary {
    fn default() -> Self {
        Self::fresh()
    }
}

impl SceneLibrary {
    /// Seed a new library from the built-in scene presets.
    pub fn fresh() -> Self {
        let scenes = default_scenes();
        let first = scenes
            .first()
            .map(|scene| scene.id.clone())
            .unwrap_or_default();
        Self {
            scenes,
            active_scene_id: first.clone(),
            preview_scene_id: first,
        }
    }

    /// Build from existing scenes, applying the same repair rules as
    /// `loadLibrary()` in the Electron app: missing/empty libraries fall back
    /// to the presets, scenes are normalised, and invalid active/preview ids
    /// fall back to the first scene.
    pub fn from_scenes(scenes: Vec<SceneDocument>) -> Self {
        if scenes.is_empty() {
            return Self::fresh();
        }
        let mut scenes: Vec<SceneDocument> = scenes.into_iter().map(normalise_scene).collect();
        ensure_unique_ids(&mut scenes);
        let first = scenes[0].id.clone();
        let active = first.clone();
        let preview = first;
        Self {
            scenes,
            active_scene_id: active,
            preview_scene_id: preview,
        }
    }

    /// Parse a serialized library and repair selections. Invalid JSON falls
    /// back to a fresh library, matching the tolerant localStorage loader.
    pub fn from_json(raw: &str) -> Self {
        let Ok(parsed) = serde_json::from_str::<serde_json::Value>(raw) else {
            return Self::fresh();
        };
        let Some(scene_values) = parsed.get("scenes").and_then(|v| v.as_array()) else {
            return Self::fresh();
        };
        let mut scenes: Vec<SceneDocument> = scene_values
            .iter()
            .filter_map(|value| serde_json::from_value::<SceneDocument>(value.clone()).ok())
            .collect();
        if scenes.is_empty() {
            return Self::fresh();
        }
        scenes = scenes.into_iter().map(normalise_scene).collect();
        ensure_unique_ids(&mut scenes);
        let first = scenes[0].id.clone();
        let active_scene_id = parsed
            .get("activeSceneId")
            .and_then(|v| v.as_str())
            .filter(|id| scenes.iter().any(|scene| scene.id == *id))
            .map(str::to_string)
            .unwrap_or_else(|| first.clone());
        let preview_scene_id = parsed
            .get("previewSceneId")
            .and_then(|v| v.as_str())
            .filter(|id| scenes.iter().any(|scene| scene.id == *id))
            .map(str::to_string)
            .unwrap_or_else(|| active_scene_id.clone());
        Self {
            scenes,
            active_scene_id,
            preview_scene_id,
        }
    }

    pub fn to_json(&self) -> String {
        serde_json::to_string(self).unwrap_or_else(|_| "{}".into())
    }

    pub fn scene(&self, id: &str) -> Option<&SceneDocument> {
        self.scenes.iter().find(|scene| scene.id == id)
    }

    pub fn scene_index(&self, id: &str) -> Option<usize> {
        self.scenes.iter().position(|scene| scene.id == id)
    }

    pub fn active_scene(&self) -> Option<&SceneDocument> {
        self.scene(&self.active_scene_id)
    }

    pub fn preview_scene(&self) -> Option<&SceneDocument> {
        self.scene(&self.preview_scene_id)
    }

    pub fn scene_map(&self) -> std::collections::HashMap<String, SceneDocument> {
        self.scenes
            .iter()
            .cloned()
            .map(|scene| (scene.id.clone(), scene))
            .collect()
    }

    /// Add a scene and queue it in preview (Electron `addScene`). Active scene
    /// is untouched.
    pub fn add_scene(&mut self, mut scene: SceneDocument) -> String {
        scene = normalise_scene(scene);
        if scene.id.is_empty() || self.scenes.iter().any(|s| s.id == scene.id) {
            scene.id = create_id("scene");
        }
        let id = scene.id.clone();
        self.scenes.push(scene);
        self.preview_scene_id = id.clone();
        id
    }

    /// Create a blank scene with a unique name. Returns the new id.
    pub fn create_scene(&mut self, name: impl Into<String>) -> String {
        let mut name = name.into();
        if name.trim().is_empty() {
            name = "Untitled scene".into();
        }
        let mut candidate = name.trim().to_string();
        let mut suffix = 2;
        while self.scenes.iter().any(|scene| scene.name == candidate) {
            candidate = format!("{} {suffix}", name.trim());
            suffix += 1;
        }
        let scene = crate::scene::model::create_scene(&candidate);
        self.add_scene(scene)
    }

    /// Duplicate a scene and insert it directly below the source. Element and
    /// group ids are regenerated. The copy becomes the preview scene.
    pub fn duplicate_scene(&mut self, id: &str) -> Option<String> {
        let source = self.scenes.iter().find(|scene| scene.id == id)?.clone();
        let index = self.scene_index(id)?;
        let now = now_millis();
        let mut copy = source.clone();
        copy.id = format!("{}-copy-{}", source.id, short_token());
        copy.name = format!("{} copy", source.name);
        copy.created_at = now;
        copy.updated_at = now;
        for group in &mut copy.groups {
            group.id = format!("{}-{}", group.id, short_token());
        }
        // Re-key both elements and any group references.
        let old_groups: Vec<String> = source.groups.iter().map(|g| g.id.clone()).collect();
        let old_ids: Vec<String> = source.elements.iter().map(|e| e.id().to_string()).collect();
        for (i, element) in copy.elements.iter_mut().enumerate() {
            element.base_mut().id = format!("{}-{}", old_ids[i], short_token());
            let mapped_group = element.base().group_id.clone().map(|gid| {
                match old_groups.iter().position(|old| *old == gid) {
                    Some(index) => copy.groups[index].id.clone(),
                    None => gid,
                }
            });
            element.base_mut().group_id = mapped_group;
        }
        let copy_id = copy.id.clone();
        self.scenes.insert(index + 1, copy);
        self.preview_scene_id = copy_id.clone();
        Some(copy_id)
    }

    /// Rename a scene. Blank names are ignored (Electron `renameScene`).
    pub fn rename_scene(&mut self, id: &str, name: &str) -> bool {
        let trimmed = name.trim();
        if trimmed.is_empty() {
            return false;
        }
        if let Some(scene) = self.scenes.iter_mut().find(|scene| scene.id == id) {
            scene.name = trimmed.to_string();
            scene.updated_at = now_millis();
            true
        } else {
            false
        }
    }

    /// Delete a scene unless it is the last remaining one. Active and preview
    /// selections fall back to the first scene when their target is removed.
    pub fn delete_scene(&mut self, id: &str) -> bool {
        if self.scenes.len() <= 1 || self.scene_index(id).is_none() {
            return false;
        }
        self.scenes.retain(|scene| scene.id != id);
        let fallback = self.scenes[0].id.clone();
        if self.active_scene_id == id {
            self.active_scene_id = fallback.clone();
        }
        if self.preview_scene_id == id {
            self.preview_scene_id = fallback;
        }
        true
    }

    /// Move a scene up or down in library order.
    pub fn move_scene(&mut self, id: &str, up: bool) -> bool {
        let Some(index) = self.scene_index(id) else {
            return false;
        };
        let target = if up {
            index.checked_sub(1)
        } else if index + 1 < self.scenes.len() {
            Some(index + 1)
        } else {
            None
        };
        let Some(target) = target else {
            return false;
        };
        self.scenes.swap(index, target);
        true
    }

    /// Select the scene being prepared. Does not affect `active_scene_id`.
    pub fn set_preview_scene(&mut self, id: &str) -> bool {
        if self.preview_scene_id == id || !self.scenes.iter().any(|scene| scene.id == id) {
            return false;
        }
        self.preview_scene_id = id.to_string();
        true
    }

    /// Put a scene directly on air without a transition (used by cut takes and
    /// by tests). UI flows should go through `BroadcastCore::take_preview_live`
    /// so transition state and diagnostics stay consistent.
    pub fn set_active_scene(&mut self, id: &str) -> bool {
        if self.active_scene_id == id || !self.scenes.iter().any(|scene| scene.id == id) {
            return false;
        }
        self.active_scene_id = id.to_string();
        true
    }

    /// Apply an update to a scene and bump `updated_at`.
    pub fn update_scene<F>(&mut self, id: &str, update: F) -> bool
    where
        F: FnOnce(&mut SceneDocument),
    {
        let now = now_millis();
        if let Some(scene) = self.scenes.iter_mut().find(|scene| scene.id == id) {
            update(scene);
            scene.updated_at = now;
            true
        } else {
            false
        }
    }

    /// Add an element to a scene. The element's zIndex is lifted above the
    /// current top layer when left at the default, mirroring the editor's
    /// "add on top" behaviour.
    pub fn add_element(&mut self, scene_id: &str, mut element: SceneElement) -> Option<String> {
        let now = now_millis();
        let scene = self.scenes.iter_mut().find(|scene| scene.id == scene_id)?;
        ensure_element_ids(scene);
        // New layers always land on top, mirroring `addElement` in SceneEditor.
        let max_z = scene
            .elements
            .iter()
            .map(|e| e.z_index())
            .max()
            .unwrap_or(0);
        element.base_mut().z_index = max_z + 1;
        let id = element.id().to_string();
        scene.elements.push(element);
        scene.updated_at = now;
        Some(id)
    }

    /// Apply a closure to one element in a scene.
    pub fn update_element<F>(&mut self, scene_id: &str, element_id: &str, update: F) -> bool
    where
        F: FnOnce(&mut SceneElement),
    {
        let now = now_millis();
        let Some(scene) = self.scenes.iter_mut().find(|scene| scene.id == scene_id) else {
            return false;
        };
        let Some(element) = scene
            .elements
            .iter_mut()
            .find(|element| element.id() == element_id)
        else {
            return false;
        };
        update(element);
        scene.updated_at = now;
        true
    }

    pub fn remove_element(&mut self, scene_id: &str, element_id: &str) -> bool {
        let now = now_millis();
        let Some(scene) = self.scenes.iter_mut().find(|scene| scene.id == scene_id) else {
            return false;
        };
        let before = scene.elements.len();
        scene.elements.retain(|element| element.id() != element_id);
        if scene.elements.len() == before {
            return false;
        }
        scene.updated_at = now;
        true
    }

    /// Move an element one step forward (towards the top / higher zIndex) or
    /// backward in the scene's paint order. Re-normalises zIndex values to
    /// `0..n-1` in paint order so the ordering is deterministic.
    /// Move a layer one step in the visual stack. `forward = true` brings the
    /// layer toward the front (higher zIndex); `false` sends it backward.
    /// Returns `false` when the layer is already at that end. Afterward
    /// zIndexes are normalised to 0..n-1 in paint order.
    pub fn reorder_element(&mut self, scene_id: &str, element_id: &str, forward: bool) -> bool {
        let now = now_millis();
        let Some(scene) = self.scenes.iter_mut().find(|scene| scene.id == scene_id) else {
            return false;
        };
        normalize_z_indexes(scene);
        // Paint order = ascending zIndex; after normalisation zIndex order is
        // paint order, with ties already broken by document order.
        let mut paint: Vec<(i32, usize, String)> = scene
            .elements
            .iter()
            .enumerate()
            .map(|(index, element)| (element.z_index(), index, element.id().to_string()))
            .collect();
        paint.sort_by_key(|(z, index, _)| (*z, *index));
        let ids: Vec<String> = paint.into_iter().map(|(_, _, id)| id).collect();
        let Some(position) = ids.iter().position(|id| id == element_id) else {
            return false;
        };
        let target = if forward {
            if position + 1 >= ids.len() {
                return false;
            }
            position + 1
        } else {
            match position.checked_sub(1) {
                Some(value) => value,
                None => return false,
            }
        };
        let mut new_order = ids.clone();
        new_order.swap(position, target);
        // Apply the zIndex by id, keeping document element order intact.
        for (z, id) in new_order.iter().enumerate() {
            if let Some(element) = scene.elements.iter_mut().find(|e| e.id() == id) {
                element.base_mut().z_index = z as i32;
            }
        }
        scene.updated_at = now;
        true
    }

    /// Layer order for the editor: top-most first (zIndex descending). Ties
    /// preserve document order for a stable list.
    pub fn layers_top_first(scene: &SceneDocument) -> Vec<&SceneElement> {
        let mut layers: Vec<&SceneElement> = scene.elements.iter().collect();
        layers.sort_by(|a, b| b.z_index().cmp(&a.z_index()));
        layers
    }

    /// Layers in paint order (zIndex ascending), before visibility filtering.
    /// The compositor filters hidden layers itself.
    pub fn layers_paint_order(scene: &SceneDocument) -> Vec<&SceneElement> {
        let mut layers: Vec<&SceneElement> = scene.elements.iter().collect();
        layers.sort_by(|a, b| a.z_index().cmp(&b.z_index()));
        layers
    }
}

fn short_token() -> String {
    use std::sync::atomic::{AtomicU32, Ordering};
    static COUNTER: AtomicU32 = AtomicU32::new(0);
    let seq = COUNTER.fetch_add(1, Ordering::Relaxed);
    let now = now_millis() as u32;
    format!("{:04x}{:02x}", (now ^ (now >> 8)) & 0xffff, seq & 0xff)
}

fn ensure_unique_ids(scenes: &mut [SceneDocument]) {
    use std::collections::HashSet;
    let mut seen_scene_ids = HashSet::new();
    for scene in scenes.iter_mut() {
        if scene.id.is_empty() || !seen_scene_ids.insert(scene.id.clone()) {
            scene.id = create_id("scene");
            seen_scene_ids.insert(scene.id.clone());
        }
        ensure_element_ids(scene);
    }
}

fn ensure_element_ids(scene: &mut SceneDocument) {
    use std::collections::HashSet;
    let mut seen = HashSet::new();
    for element in &mut scene.elements {
        if element.id().is_empty() || !seen.insert(element.id().to_string()) {
            let id = create_id("el");
            element.base_mut().id = id.clone();
            seen.insert(id);
        }
    }
}

/// Renormalise zIndex values to `0..n-1` in current paint order.
pub fn normalize_z_indexes(scene: &mut SceneDocument) {
    let mut indices: Vec<usize> = (0..scene.elements.len()).collect();
    indices.sort_by_key(|&i| (scene.elements[i].z_index(), i));
    for (rank, &element_index) in indices.iter().enumerate() {
        scene.elements[element_index].base_mut().z_index = rank as i32;
    }
}

/// Validate a scene document before import/deserialization. Returns a list of
/// human-readable issues; an empty list means the document is structurally safe
/// to render. Used by tests and the diagnostics screen.
pub fn validate_scene(scene: &SceneDocument) -> Vec<String> {
    let mut issues = Vec::new();
    if scene.version > SCENE_VERSION {
        issues.push(format!(
            "Scene '{}' uses version {}; this app understands up to version {}.",
            scene.name, scene.version, SCENE_VERSION
        ));
    }
    if scene.canvas.width <= 0.0 || scene.canvas.height <= 0.0 {
        issues.push("Scene canvas has non-positive dimensions.".into());
    }
    let mut seen = std::collections::HashSet::new();
    for element in &scene.elements {
        if !seen.insert(element.id().to_string()) {
            issues.push(format!("Duplicate element id '{}'.", element.id()));
        }
        if let Some(animation) = &element.base().animation {
            if animation.duration_ms == 0 {
                issues.push(format!(
                    "Element '{}' has a zero-duration animation.",
                    element.name()
                ));
            }
        }
    }
    issues
}
