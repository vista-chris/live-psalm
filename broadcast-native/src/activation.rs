//! Scene and source activation graph.
//!
//! Port of `src/scene/sceneActivation.ts`. Surfaces (Preview, Programme,
//! editor) register a root scene; the graph walks **visible** elements only,
//! follows nested scene elements up to depth 3 with cycle protection, and
//! reports which scenes, element ids and logical capture/browser/media source
//! keys are currently needed. Hidden elements are never activated, so capture
//! devices, NDI routes and media audio are released rather than kept alive by
//! a mounted view.

use std::collections::{HashMap, HashSet};

use serde::{Deserialize, Serialize};

use crate::scene::model::SceneDocument;

/// Immutable snapshot of what the current surfaces need.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ActivationSnapshot {
    pub revision: u64,
    /// Scene ids reachable from at least one visible scene element (or root).
    pub active_scene_ids: Vec<String>,
    /// Visible root element ids per surface, ordered as in the document.
    pub elements_by_surface: HashMap<String, Vec<String>>,
    /// Logical capture/browser/media source keys currently needed.
    pub active_source_keys: Vec<String>,
}

#[derive(Clone, Debug)]
struct SurfaceRegistration {
    scene: SceneDocument,
    scenes_by_id: HashMap<String, SceneDocument>,
}

/// A surface exposed to the activation graph. Surfaces are independent: a
/// preview scene never contributes to the programme surface.
pub type ActivationSurface = (String, String);

/// Maximum nesting depth followed by the activation graph (root = 0).
pub const MAX_ACTIVATION_DEPTH: usize = 3;

#[derive(Clone, Debug, Default)]
pub struct SceneActivationGraph {
    surfaces: HashMap<String, SurfaceRegistration>,
    snapshot: ActivationSnapshot,
}

impl SceneActivationGraph {
    pub fn new() -> Self {
        Self::default()
    }

    /// Register or replace a surface's root scene. `all_scenes` is the scene
    /// library used to resolve nested `scene` elements on any surface.
    pub fn update_surface(
        &mut self,
        surface_id: impl Into<String>,
        scene: SceneDocument,
        all_scenes: &[SceneDocument],
    ) {
        let scenes_by_id = all_scenes
            .iter()
            .cloned()
            .map(|scene| (scene.id.clone(), scene))
            .collect();
        let id = surface_id.into();
        if let Some(previous) = self.surfaces.get(&id) {
            if previous.scene == scene && previous.scenes_by_id == scenes_by_id {
                return;
            }
        }
        self.surfaces.insert(
            id,
            SurfaceRegistration {
                scene,
                scenes_by_id,
            },
        );
        self.recompute();
    }

    pub fn remove_surface(&mut self, surface_id: &str) {
        if self.surfaces.remove(surface_id).is_some() {
            self.recompute();
        }
    }

    pub fn snapshot(&self) -> &ActivationSnapshot {
        &self.snapshot
    }

    pub fn surface_elements(&self, surface_id: &str) -> &[String] {
        self.snapshot
            .elements_by_surface
            .get(surface_id)
            .map(Vec::as_slice)
            .unwrap_or(&[])
    }

    /// Recompute the snapshot from the registered surfaces.
    ///
    /// Mirrors `SceneActivationGraph.recompute`:
    ///  - every element must be `visible` to be active;
    ///  - nested scenes are visited only from visible `scene` elements and at
    ///    depth <= 3, with a `(scene_id, depth)` visited guard so a cycle or a
    ///    repeated reference terminates;
    ///  - source keys:
    ///      camera:<deviceId|default>, video:<deviceId|default>,
    ///      desktop:<sourceId>, browser:<elementId>:<url>, media:<elementId>.
    pub fn recompute(&mut self) {
        let mut active_scene_ids: Vec<String> = Vec::new();
        let mut active_scene_set: HashSet<String> = HashSet::new();
        let mut active_source_keys: Vec<String> = Vec::new();
        let mut active_source_set: HashSet<String> = HashSet::new();
        let mut sorted_surface_elements: std::collections::BTreeMap<String, Vec<String>> =
            std::collections::BTreeMap::new();

        // Stable surface ordering keeps snapshots deterministic.
        let mut surface_ids: Vec<&String> = self.surfaces.keys().collect();
        surface_ids.sort();

        for surface_id in surface_ids {
            let registration = &self.surfaces[surface_id];
            let mut root_elements: Vec<String> = Vec::new();
            let mut active_scenes = Vec::new();
            let mut active_sources = Vec::new();
            let mut visited: HashSet<(String, usize)> = HashSet::new();

            visit(
                &registration.scene,
                0,
                Some(&mut root_elements),
                &registration.scenes_by_id,
                &mut visited,
                &mut active_scenes,
                &mut active_sources,
            );

            for scene_id in active_scenes {
                if active_scene_set.insert(scene_id.clone()) {
                    active_scene_ids.push(scene_id);
                }
            }
            for key in active_sources {
                if active_source_set.insert(key.clone()) {
                    active_source_keys.push(key);
                }
            }
            sorted_surface_elements.insert(surface_id.clone(), root_elements);
        }

        let elements_by_surface: HashMap<String, Vec<String>> =
            sorted_surface_elements.into_iter().collect();
        active_scene_ids.sort();
        active_source_keys.sort();

        let revision = self.snapshot.revision + 1;
        let changed = self.snapshot.active_scene_ids != active_scene_ids
            || self.snapshot.active_source_keys != active_source_keys
            || self.snapshot.elements_by_surface != elements_by_surface;
        if changed || revision == 1 {
            self.snapshot = ActivationSnapshot {
                revision,
                active_scene_ids,
                elements_by_surface,
                active_source_keys,
            };
        } else {
            self.snapshot.revision = revision;
        }
    }
}

fn visit(
    scene: &SceneDocument,
    depth: usize,
    mut root_elements: Option<&mut Vec<String>>,
    scenes_by_id: &HashMap<String, SceneDocument>,
    visited: &mut HashSet<(String, usize)>,
    active_scenes: &mut Vec<String>,
    active_sources: &mut Vec<String>,
) {
    if depth > MAX_ACTIVATION_DEPTH {
        return;
    }
    active_scenes.push(scene.id.clone());

    // Root elements are always collected for the surface at depth 0; at deeper
    // levels the visited guard avoids expanding the same (scene, depth) twice.
    let visit_key = (scene.id.clone(), depth);
    let is_root = root_elements.is_some();
    if !is_root && !visited.insert(visit_key) {
        return;
    }

    for element in &scene.elements {
        if !element.visible() {
            continue;
        }
        if let Some(root) = root_elements.as_deref_mut() {
            root.push(element.id().to_string());
        }

        match element {
            crate::scene::SceneElement::Camera(camera) => {
                let device = if camera.device_id.is_empty() {
                    "default"
                } else {
                    &camera.device_id
                };
                active_sources.push(format!("camera:{device}"));
            }
            crate::scene::SceneElement::VideoDevice(video) => {
                let device = if video.device_id.is_empty() {
                    "default"
                } else {
                    &video.device_id
                };
                active_sources.push(format!("video:{device}"));
            }
            crate::scene::SceneElement::Display(capture)
            | crate::scene::SceneElement::Window(capture) => {
                if !capture.source_id.is_empty() {
                    active_sources.push(format!("desktop:{}", capture.source_id));
                }
            }
            crate::scene::SceneElement::Browser(browser) => {
                active_sources.push(format!("browser:{}:{}", browser.base.id, browser.url));
            }
            crate::scene::SceneElement::Media(media) => {
                active_sources.push(format!("media:{}", media.base.id));
            }
            _ => {}
        }
    }

    for element in &scene.elements {
        if !element.visible() {
            continue;
        }
        if let crate::scene::SceneElement::Scene(nested) = element {
            if nested.scene_id.is_empty() {
                continue;
            }
            if let Some(nested_scene) = scenes_by_id.get(&nested.scene_id) {
                visit(
                    nested_scene,
                    depth + 1,
                    None,
                    scenes_by_id,
                    visited,
                    active_scenes,
                    active_sources,
                );
            }
        }
    }
}

/// Convenience helper used by the compositor and tests: collect audio-bearing
/// elements from a scene graph, following visible nested scenes up to depth 3
/// and stopping on cycles. Each result is `(scene_id, element)`.
pub fn collect_visible_elements<'a>(
    scene: &'a SceneDocument,
    scenes_by_id: &'a HashMap<String, SceneDocument>,
) -> Vec<(&'a str, &'a crate::scene::SceneElement)> {
    fn walk<'a>(
        scene: &'a SceneDocument,
        scenes_by_id: &'a HashMap<String, SceneDocument>,
        depth: usize,
        visited: &mut HashSet<(String, usize)>,
        out: &mut Vec<(&'a str, &'a crate::scene::SceneElement)>,
    ) {
        if depth > MAX_ACTIVATION_DEPTH {
            return;
        }
        if !visited.insert((scene.id.clone(), depth)) {
            return;
        }
        for element in &scene.elements {
            if !element.visible() {
                continue;
            }
            out.push((scene.id.as_str(), element));
            if let crate::scene::SceneElement::Scene(nested) = element {
                if let Some(next) = scenes_by_id.get(&nested.scene_id) {
                    walk(next, scenes_by_id, depth + 1, visited, out);
                }
            }
        }
    }

    let mut out = Vec::new();
    let mut visited = HashSet::new();
    walk(scene, scenes_by_id, 0, &mut visited, &mut out);
    out
}
