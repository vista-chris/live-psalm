//! Compositor contracts and scene → compositor data flow.
//!
//! Phase 2 ships a real CPU software media compositor behind a backend trait.
//! Every surface render takes the typed path
//!
//! ```text
//! SceneLibrary (Preview / Programme ids)
//!        │
//!        ▼
//! CompositionPlan::build(scene, library, options)
//!   visible layers only, sorted by zIndex, nested scenes expanded with
//!   cycle/depth guards, text bindings resolved, crops/blur/flip preserved,
//!   animations evaluated at the surface clock, source keys collected
//!        │
//!        ▼
//! RenderRequest { surface, plan, from_plan for transitions, time }
//!        │
//!        ▼
//! CompositorBackend::compose(request)  ← the pluggable Phase 2 GPU/media engine
//! ```
//!
//! Two backends ship with the core:
//!
//! * [`SoftwareBackend`](crate::render::SoftwareBackend) — the production
//!   Phase 2 backend. It rasterises real RGBA frames on the CPU using
//!   `tiny-skia`, `cosmic-text` and `image`, and is completely independent of
//!   GPUI. Its module documentation covers the GPU-backend evaluation.
//! * [`PlanOnlyBackend`] — a test seam that returns the plan with
//!   [`FrameData::PlanOnly`]. It never claims to produce pixels.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::Arc;

use serde::{Deserialize, Serialize};

use crate::frame_output::{ColorSpaceInfo, PixelFormat};

use crate::activation::MAX_ACTIVATION_DEPTH;
use crate::scene::animation::{
    AnimationState, evaluate_element_animation, resolve_element_animation,
};
use crate::scene::model::{
    AnimationPreset, BackgroundKind, ElementAnimation, ElementKind, FillType, Fit, SceneBackground,
    SceneCrop, SceneDocument, SceneElement, SceneFrame, ShapeKind, TextAlign, TextBinding,
    VerticalAlign,
};

// ---------------------------------------------------------------------------
// Plan types
// ---------------------------------------------------------------------------

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BackgroundPlan {
    #[serde(rename = "type")]
    pub kind: BackgroundKind,
    pub color: Option<String>,
    pub from: Option<String>,
    pub to: Option<String>,
    pub angle: Option<f32>,
    pub src: Option<String>,
}

impl From<&SceneBackground> for BackgroundPlan {
    fn from(background: &SceneBackground) -> Self {
        let color = match background.kind {
            BackgroundKind::Solid => {
                Some(background.color.clone().unwrap_or_else(|| "#0e0e10".into()))
            }
            _ => background.color.clone(),
        };
        Self {
            kind: background.kind,
            color,
            from: background.from.clone(),
            to: background.to.clone(),
            angle: background.angle,
            src: background.src.clone(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TransformPlan {
    pub translate_x: f32,
    pub translate_y: f32,
    pub scale: f32,
    pub rotate: f32,
}

impl From<AnimationState> for TransformPlan {
    fn from(state: AnimationState) -> Self {
        Self {
            translate_x: state.translate_x,
            translate_y: state.translate_y,
            scale: state.scale,
            rotate: state.rotate,
        }
    }
}

/// Resolved live text for bound text elements. Values are supplied by the
/// presentation layer; missing values fall back to the element's static text.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SlideBindings {
    pub title: Option<String>,
    pub content: Option<String>,
    pub subtitle: Option<String>,
    pub reference: Option<String>,
    pub theme_name: Option<String>,
    pub countdown_text: Option<String>,
}

impl Default for SlideBindings {
    fn default() -> Self {
        Self {
            title: Some("Walking in wisdom".into()),
            content: Some("Sample slide text for the native scene preview.".into()),
            subtitle: Some("A responsive reading".into()),
            reference: Some("Psalm 23:1".into()),
            theme_name: Some("Sanctuary".into()),
            countdown_text: Some("10:00".into()),
        }
    }
}

impl SlideBindings {
    pub fn value(&self, binding: TextBinding) -> Option<&str> {
        let value = match binding {
            TextBinding::SlideTitle => &self.title,
            TextBinding::SlideContent => &self.content,
            TextBinding::SlideSubtitle => &self.subtitle,
            TextBinding::SlideReference => &self.reference,
            TextBinding::ThemeName => &self.theme_name,
            TextBinding::CountdownText => &self.countdown_text,
        };
        value.as_deref().filter(|text| !text.is_empty())
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct CompositionOptions {
    pub time_ms: f32,
    pub width: u32,
    pub height: u32,
    pub bindings: SlideBindings,
}

impl Default for CompositionOptions {
    fn default() -> Self {
        Self {
            time_ms: 0.0,
            width: 1920,
            height: 1080,
            bindings: SlideBindings::default(),
        }
    }
}

/// Geometry and appearance of one layer in canvas coordinates. The backend
/// scales from the scene canvas to the output frame.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LayerPlan {
    pub element_id: String,
    pub scene_id: String,
    pub kind: ElementKind,
    pub name: String,
    pub z_index: i32,
    /// Nesting depth: 0 for root scene elements.
    pub depth: usize,
    pub frame: SceneFrame,
    pub opacity: f32,
    pub transform: TransformPlan,
    pub crop: Option<SceneCrop>,
    pub blur: Option<f32>,
    pub flip_vertical: bool,
    pub locked: bool,
    pub group_id: Option<String>,
    pub content: LayerContent,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum LayerContent {
    Text {
        text: String,
        binding: Option<TextBinding>,
        font_family: String,
        font_size: f32,
        font_weight: String,
        italic: bool,
        color: String,
        align: TextAlign,
        vertical_align: Option<VerticalAlign>,
        line_height: f32,
        letter_spacing: f32,
        shadow: bool,
        background_color: Option<String>,
        background_opacity: f32,
        padding: f32,
        radius: f32,
        uppercase: bool,
    },
    Image {
        src: String,
        asset_id: Option<String>,
        fit: Fit,
        radius: f32,
    },
    Shape {
        shape: ShapeKind,
        fill: String,
        fill_type: FillType,
        gradient_from: Option<String>,
        gradient_to: Option<String>,
        gradient_angle: Option<f32>,
        fill_opacity: f32,
        radius: f32,
    },
    Camera {
        device_id: String,
        requested_width: u32,
        requested_height: u32,
        requested_fps: u32,
        fit: Fit,
        radius: f32,
        mirror: bool,
        source_key: String,
    },
    Capture {
        is_window: bool,
        source_id: String,
        source_name: Option<String>,
        fit: Fit,
        radius: f32,
        source_key: Option<String>,
    },
    VideoDevice {
        device_id: String,
        requested_width: u32,
        requested_height: u32,
        requested_fps: u32,
        fit: Fit,
        radius: f32,
        mirror: bool,
        source_key: String,
    },
    AudioInput {
        device_id: String,
        muted: bool,
        source_key: String,
        contributes_audio: bool,
    },
    Media {
        src: String,
        asset_id: Option<String>,
        loop_playback: bool,
        audio_enabled: bool,
        volume: f32,
        fit: Fit,
        radius: f32,
        source_key: String,
    },
    Scene {
        scene_id: String,
        fit: Fit,
        radius: f32,
        /// Nested scene canvas dimensions; child layer frames use these
        /// coordinates.
        canvas_width: f32,
        canvas_height: f32,
        /// Nested scene background drawn inside the nested frame.
        background: BackgroundPlan,
        layers: Vec<LayerPlan>,
        missing_scene: bool,
        cycle_cut: bool,
        depth_cut: bool,
    },
    Browser {
        url: String,
        frame_rate: Option<f32>,
        mirror: Option<bool>,
        radius: f32,
        ndi_source: Option<String>,
        source_key: String,
    },
    Presentation {
        fit: Fit,
        radius: f32,
        show_background: bool,
        sample_title: String,
        sample_content: String,
        sample_reference: String,
    },
}

impl LayerContent {
    /// Stable logical key used by the backend to acquire this layer's media.
    pub fn source_key(&self) -> Option<&str> {
        match self {
            LayerContent::Camera { source_key, .. }
            | LayerContent::VideoDevice { source_key, .. }
            | LayerContent::AudioInput { source_key, .. }
            | LayerContent::Media { source_key, .. }
            | LayerContent::Browser { source_key, .. } => Some(source_key),
            LayerContent::Capture { source_key, .. } => source_key.as_deref(),
            _ => None,
        }
    }

    pub fn contributes_audio(&self) -> bool {
        match self {
            LayerContent::AudioInput {
                muted,
                contributes_audio,
                ..
            } => *contributes_audio && !muted,
            LayerContent::Media {
                audio_enabled,
                volume,
                ..
            } => *audio_enabled && *volume > 0.0,
            LayerContent::Browser { ndi_source, .. } => ndi_source.is_some(),
            _ => false,
        }
    }

    pub fn children(&self) -> &[LayerPlan] {
        match self {
            LayerContent::Scene { layers, .. } => layers,
            _ => &[],
        }
    }
}

/// A complete, renderer-agnostic description of one frame.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CompositionPlan {
    pub scene_id: String,
    pub scene_name: String,
    pub canvas_width: f32,
    pub canvas_height: f32,
    pub output_width: u32,
    pub output_height: u32,
    pub background: BackgroundPlan,
    /// Visible layers in paint order (zIndex ascending; ties keep document order).
    pub layers: Vec<LayerPlan>,
    /// Every logical media source key referenced by a visible layer, sorted.
    pub source_keys: Vec<String>,
    pub animation_time_ms: f32,
    /// True when any visible layer (including nested scenes) carries a
    /// time-varying animation. Static plans may be cached by generation/size.
    pub has_animation: bool,
}

impl CompositionPlan {
    /// Build a frame plan from `scene`, resolving nested scenes from `library`.
    pub fn build(
        scene: &SceneDocument,
        library: &[SceneDocument],
        options: &CompositionOptions,
    ) -> Self {
        let by_id: HashMap<&str, &SceneDocument> = library
            .iter()
            .map(|scene| (scene.id.as_str(), scene))
            .collect();
        let mut path = vec![scene.id.clone()];
        let mut keys = Vec::new();
        let mut has_animation = false;
        let layers = build_layers(
            scene,
            &by_id,
            options,
            0,
            &mut path,
            &mut keys,
            &mut has_animation,
        );
        let mut unique_keys: Vec<String> = keys
            .into_iter()
            .collect::<HashSet<_>>()
            .into_iter()
            .collect();
        unique_keys.sort();
        Self {
            scene_id: scene.id.clone(),
            scene_name: scene.name.clone(),
            canvas_width: scene.canvas.width,
            canvas_height: scene.canvas.height,
            output_width: options.width,
            output_height: options.height,
            background: BackgroundPlan::from(&scene.canvas.background),
            layers,
            source_keys: unique_keys,
            animation_time_ms: options.time_ms,
            has_animation,
        }
    }

    /// All visible layers flattened in paint order, including nested scene
    /// layers. Useful for tests, audio extraction and diagnostic summaries.
    pub fn flattened_layers(&self) -> Vec<&LayerPlan> {
        fn walk<'a>(layers: &'a [LayerPlan], out: &mut Vec<&'a LayerPlan>) {
            for layer in layers {
                out.push(layer);
                if let LayerContent::Scene { layers, .. } = &layer.content {
                    walk(layers, out);
                }
            }
        }
        let mut out = Vec::new();
        walk(&self.layers, &mut out);
        out
    }
}

fn build_layers(
    scene: &SceneDocument,
    library: &HashMap<&str, &SceneDocument>,
    options: &CompositionOptions,
    depth: usize,
    path: &mut Vec<String>,
    keys: &mut Vec<String>,
    has_animation: &mut bool,
) -> Vec<LayerPlan> {
    let mut ordered: Vec<&SceneElement> = scene
        .elements
        .iter()
        .filter(|element| element.visible())
        .collect();
    // Stable sort: equal zIndex keeps document order.
    ordered.sort_by_key(|element| element.z_index());

    let mut layers = Vec::with_capacity(ordered.len());
    for element in ordered {
        let base = element.base();
        let animation = resolve_element_animation(element, &scene.groups);
        if animation.is_some_and(|animation| animation.preset != AnimationPreset::None) {
            *has_animation = true;
        }
        let anim_state = evaluate_element_animation(animation, options.time_ms);
        let opacity = (base.frame.effective_opacity() * anim_state.opacity).clamp(0.0, 1.0);
        let transform = TransformPlan::from(anim_state);

        let content = match element {
            SceneElement::Text(text) => {
                let resolved = text
                    .binding
                    .and_then(|binding| options.bindings.value(binding).map(str::to_string))
                    .filter(|value| !value.is_empty())
                    .unwrap_or_else(|| text.content.clone());
                LayerContent::Text {
                    text: if text.uppercase.unwrap_or(false) {
                        resolved.to_uppercase()
                    } else {
                        resolved
                    },
                    binding: text.binding,
                    font_family: text.font_family.clone(),
                    font_size: text.font_size,
                    font_weight: text.font_weight.clone(),
                    italic: text.italic.unwrap_or(false),
                    color: text.color.clone(),
                    align: text.align,
                    vertical_align: text.vertical_align,
                    line_height: text.line_height,
                    letter_spacing: text.letter_spacing,
                    shadow: text.shadow,
                    background_color: text.background_color.clone(),
                    background_opacity: text.background_opacity.unwrap_or(0.0),
                    padding: text.padding,
                    radius: text.radius,
                    uppercase: text.uppercase.unwrap_or(false),
                }
            }
            SceneElement::Image(image) => LayerContent::Image {
                src: image.src.clone(),
                asset_id: image.asset_id.clone(),
                fit: image.fit,
                radius: image.radius,
            },
            SceneElement::Shape(shape) => LayerContent::Shape {
                shape: shape.kind,
                fill: shape.fill.clone(),
                fill_type: shape.fill_type.unwrap_or_default(),
                gradient_from: shape.gradient_from.clone(),
                gradient_to: shape.gradient_to.clone(),
                gradient_angle: shape.gradient_angle,
                fill_opacity: shape.fill_opacity.unwrap_or(1.0),
                radius: shape.radius,
            },
            SceneElement::Camera(camera) => {
                *has_animation = true;
                let device = if camera.device_id.is_empty() {
                    "default".to_string()
                } else {
                    camera.device_id.clone()
                };
                let source_key = format!("camera:{device}");
                keys.push(source_key.clone());
                LayerContent::Camera {
                    device_id: camera.device_id.clone(),
                    requested_width: camera.width,
                    requested_height: camera.height,
                    requested_fps: camera.fps,
                    fit: camera.fit,
                    radius: camera.radius,
                    mirror: camera.mirror,
                    source_key,
                }
            }
            SceneElement::Display(capture) | SceneElement::Window(capture) => {
                let is_window = matches!(element, SceneElement::Window(_));
                let source_key = if capture.source_id.is_empty() {
                    None
                } else {
                    let key = format!("desktop:{}", capture.source_id);
                    keys.push(key.clone());
                    Some(key)
                };
                LayerContent::Capture {
                    is_window,
                    source_id: capture.source_id.clone(),
                    source_name: capture.source_name.clone(),
                    fit: capture.fit,
                    radius: capture.radius,
                    source_key,
                }
            }
            SceneElement::VideoDevice(video) => {
                *has_animation = true;
                let device = if video.device_id.is_empty() {
                    "default".to_string()
                } else {
                    video.device_id.clone()
                };
                let source_key = format!("video:{device}");
                keys.push(source_key.clone());
                LayerContent::VideoDevice {
                    device_id: video.device_id.clone(),
                    requested_width: video.width,
                    requested_height: video.height,
                    requested_fps: video.fps,
                    fit: video.fit,
                    radius: video.radius,
                    mirror: video.mirror,
                    source_key,
                }
            }
            SceneElement::AudioInput(input) => {
                let device = if input.device_id.is_empty() {
                    "default".to_string()
                } else {
                    input.device_id.clone()
                };
                let source_key = format!("audio:{device}");
                keys.push(source_key.clone());
                LayerContent::AudioInput {
                    device_id: input.device_id.clone(),
                    muted: input.muted,
                    source_key,
                    contributes_audio: !input.muted,
                }
            }
            SceneElement::Media(media) => {
                *has_animation = true;
                let source_key = format!("media:{}", media.base.id);
                keys.push(source_key.clone());
                LayerContent::Media {
                    src: media.src.clone(),
                    asset_id: media.asset_id.clone(),
                    loop_playback: media.loop_playback,
                    audio_enabled: media.audio_enabled,
                    volume: media.volume,
                    fit: media.fit,
                    radius: media.radius,
                    source_key,
                }
            }
            SceneElement::Scene(nested) => {
                let mut cycle_cut = false;
                let mut depth_cut = depth >= MAX_ACTIVATION_DEPTH;
                let mut missing_scene = false;
                let mut nested_layers = Vec::new();
                let mut canvas_width = 1920.0;
                let mut canvas_height = 1080.0;
                let mut background = BackgroundPlan {
                    kind: BackgroundKind::Solid,
                    color: Some("#000000".into()),
                    from: None,
                    to: None,
                    angle: None,
                    src: None,
                };
                if nested.scene_id.is_empty() {
                    missing_scene = true;
                } else if path.iter().any(|id| id == &nested.scene_id) {
                    cycle_cut = true;
                } else if !depth_cut {
                    match library.get(nested.scene_id.as_str()) {
                        Some(nested_scene) => {
                            canvas_width = nested_scene.canvas.width;
                            canvas_height = nested_scene.canvas.height;
                            background = BackgroundPlan::from(&nested_scene.canvas.background);
                            path.push(nested.scene_id.clone());
                            nested_layers = build_layers(
                                nested_scene,
                                library,
                                options,
                                depth + 1,
                                path,
                                keys,
                                has_animation,
                            );
                            path.pop();
                        }
                        None => missing_scene = true,
                    }
                } else {
                    depth_cut = true;
                }
                LayerContent::Scene {
                    scene_id: nested.scene_id.clone(),
                    fit: nested.fit,
                    radius: nested.radius,
                    canvas_width,
                    canvas_height,
                    background,
                    layers: nested_layers,
                    missing_scene,
                    cycle_cut,
                    depth_cut,
                }
            }
            SceneElement::Browser(browser) => {
                let source_key = format!("browser:{}:{}", browser.base.id, browser.url);
                keys.push(source_key.clone());
                let ndi_source = element.ndi_source();
                let mirror = browser.mirror;
                LayerContent::Browser {
                    url: browser.url.clone(),
                    frame_rate: browser.frame_rate,
                    mirror: if ndi_source.is_some() { mirror } else { mirror },
                    radius: browser.radius,
                    ndi_source,
                    source_key,
                }
            }
            SceneElement::Presentation(presentation) => LayerContent::Presentation {
                fit: presentation.fit,
                radius: presentation.radius,
                show_background: presentation.show_background,
                sample_title: options
                    .bindings
                    .title
                    .clone()
                    .unwrap_or_else(|| "Presentation".into()),
                sample_content: options.bindings.content.clone().unwrap_or_default(),
                sample_reference: options.bindings.reference.clone().unwrap_or_default(),
            },
        };

        layers.push(LayerPlan {
            element_id: base.id.clone(),
            scene_id: scene.id.clone(),
            kind: element.kind(),
            name: base.name.clone(),
            z_index: base.z_index,
            depth,
            frame: base.frame.clone(),
            opacity,
            transform,
            crop: base.crop.clone(),
            blur: base.blur,
            flip_vertical: base.flip_vertical.unwrap_or(false),
            locked: base.locked,
            group_id: base.group_id.clone(),
            content,
        });
    }
    layers
}

/// Entry animation information preserved for renderers that need raw timing.
pub fn layer_animation<'a>(
    scene: &'a SceneDocument,
    element: &'a SceneElement,
) -> Option<&'a ElementAnimation> {
    resolve_element_animation(element, &scene.groups)
}

/// Elements with an entrance animation that has not finished at `time_ms`.
pub fn animating_element_ids(scene: &SceneDocument, time_ms: f32) -> Vec<String> {
    scene
        .elements
        .iter()
        .filter(|element| element.visible())
        .filter(|element| {
            let Some(animation) = resolve_element_animation(element, &scene.groups) else {
                return false;
            };
            if animation.preset == AnimationPreset::None {
                return false;
            }
            let elapsed = time_ms - animation.delay_ms as f32;
            if elapsed < 0.0 {
                return true;
            }
            animation.loop_ || elapsed < animation.duration_ms as f32
        })
        .map(|element| element.id().to_string())
        .collect()
}

// ---------------------------------------------------------------------------
// Backend contract
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SurfaceKind {
    Preview,
    Programme,
}

impl SurfaceKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Preview => "preview",
            Self::Programme => "programme",
        }
    }
}

/// Blend metadata for an in-flight Programme transition. The outgoing plan is
/// carried separately on [`RenderRequest::from_plan`]; `plan` is the incoming
/// scene.
#[derive(Clone, Debug, PartialEq)]
pub struct TransitionOverlay {
    pub kind: crate::scene::model::TransitionKind,
    pub progress: f32,
    pub duration_ms: u32,
    pub from_scene_id: String,
    pub to_scene_id: String,
}

/// Everything a backend needs to produce one frame of a surface.
#[derive(Clone, Debug, PartialEq)]
pub struct RenderRequest {
    pub surface: SurfaceKind,
    pub scene_id: String,
    pub plan: CompositionPlan,
    /// Present only while a Programme transition is in flight.
    pub from_plan: Option<CompositionPlan>,
    pub transition: Option<TransitionOverlay>,
    pub time_ms: f32,
    pub generation: u64,
}

/// Explicit non-fatal reporting from the renderer: unsupported sources,
/// missing media, invalid scene graphs and similar issues. A warning never
/// crashes the compositor; the affected layer is replaced by a clearly
/// labelled placeholder or skipped and the rest of the frame still renders.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RenderWarning {
    pub kind: RenderWarningKind,
    pub message: String,
    pub element_id: Option<String>,
    pub source_key: Option<String>,
}

impl RenderWarning {
    pub fn unsupported(message: impl Into<String>, element_id: Option<String>) -> Self {
        Self {
            kind: RenderWarningKind::UnsupportedSource,
            message: message.into(),
            element_id,
            source_key: None,
        }
    }

    pub fn with_source(mut self, key: impl Into<String>) -> Self {
        self.source_key = Some(key.into());
        self
    }

    /// Stable deduplication key used when logging warnings to diagnostics.
    pub fn dedup_key(&self) -> String {
        format!(
            "{:?}|{}|{}",
            self.kind,
            self.element_id.as_deref().unwrap_or(""),
            self.source_key.as_deref().unwrap_or("")
        )
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum RenderWarningKind {
    UnsupportedSource,
    MissingMedia,
    DecodeFailed,
    MissingScene,
    CircularSceneGraph,
    SceneNestingTooDeep,
    InvalidSceneGraph,
    InvalidGeometry,
    InvalidColor,
}

/// Output frame. `PlanOnly` is only ever returned by [`PlanOnlyBackend`];
/// pixel-producing backends return `Rgba` with tightly packed straight-alpha
/// RGBA8 sRGB bytes (metadata is mirrored on [`ComposedFrame`]).
#[derive(Clone, Debug)]
pub enum FrameData {
    PlanOnly {
        /// Explicit, machine-readable reminder that no pixels were rendered.
        media_rendering: &'static str,
    },
    Rgba {
        width: u32,
        height: u32,
        bytes: Arc<[u8]>,
    },
}

impl FrameData {
    pub fn is_plan_only(&self) -> bool {
        matches!(self, FrameData::PlanOnly { .. })
    }

    pub fn rgba(&self) -> Option<(u32, u32, &[u8])> {
        match self {
            FrameData::PlanOnly { .. } => None,
            FrameData::Rgba {
                width,
                height,
                bytes,
            } => Some((*width, *height, bytes.as_ref())),
        }
    }

    pub fn rgba_arc(&self) -> Option<(u32, u32, Arc<[u8]>)> {
        match self {
            FrameData::PlanOnly { .. } => None,
            FrameData::Rgba {
                width,
                height,
                bytes,
            } => Some((*width, *height, bytes.clone())),
        }
    }

    pub fn byte_len(&self) -> Option<usize> {
        self.rgba().map(|(_, _, bytes)| bytes.len())
    }
}

#[derive(Clone, Debug)]
pub struct ComposedFrame {
    pub surface: SurfaceKind,
    pub scene_id: String,
    pub plan: CompositionPlan,
    pub from_plan: Option<CompositionPlan>,
    pub transition: Option<TransitionOverlay>,
    pub data: FrameData,
    pub backend: String,
    pub generation: u64,
    /// Frame timestamp supplied by the caller of `render_surface`.
    pub timestamp_ms: u64,
    /// Monotonic sequence assigned by the core when the frame is composed.
    pub sequence: u64,
    pub pixel_format: PixelFormat,
    pub color_space: ColorSpaceInfo,
    pub render_duration_us: u64,
    pub warnings: Vec<RenderWarning>,
}

impl ComposedFrame {
    /// Pixel view for a rendered frame.
    pub fn rgba(&self) -> Option<(u32, u32, &[u8])> {
        self.data.rgba()
    }

    /// Shared pixel buffer for zero-copy output hand-off.
    pub fn rgba_arc(&self) -> Option<(u32, u32, Arc<[u8]>)> {
        self.data.rgba_arc()
    }

    pub fn is_black(&self) -> bool {
        self.rgba().is_some_and(|(_, _, bytes)| {
            bytes
                .chunks_exact(4)
                .all(|px| px[0] == 0 && px[1] == 0 && px[2] == 0)
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CompositorError {
    SceneNotFound(String),
    Backend(String),
}

impl std::fmt::Display for CompositorError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::SceneNotFound(id) => write!(f, "Scene '{id}' is not in the library."),
            Self::Backend(message) => write!(f, "Compositor backend error: {message}"),
        }
    }
}

impl std::error::Error for CompositorError {}

/// Snapshot of which logical sources are currently acquired by the renderer
/// and how many were released as scenes changed.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SourceSnapshot {
    /// Logical keys currently referenced by Preview/Programme (union).
    pub active_source_keys: Vec<String>,
    /// Keys by surface id ("preview", "programme").
    pub surface_keys: BTreeMap<String, Vec<String>>,
    /// Keys acquired and currently held by the renderer (deduplicated).
    pub acquired_keys: Vec<String>,
    pub acquired_count: u64,
    pub released_count: u64,
    pub reused_count: u64,
    pub failed_acquires: u64,
    /// Cached decoded images currently retained.
    pub cached_images: usize,
    pub image_cache_hits: u64,
    pub image_cache_misses: u64,
    pub nested_cache_hits: u64,
    pub nested_cache_misses: u64,
}

/// Measured compositor performance. All values are real measurements from the
/// software backend; they are not simulated.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CompositorDiagnostics {
    pub backend: String,
    pub produces_pixels: bool,
    pub frames_rendered: u64,
    pub frames_failed: u64,
    pub warnings_emitted: u64,
    pub last_render_ms: f32,
    pub average_render_ms: f32,
    pub max_render_ms: f32,
    /// Smoothed render rate measured from frame timestamps.
    pub measured_fps: f32,
    pub last_width: u32,
    pub last_height: u32,
    pub last_sequence: u64,
    pub unsupported_sources: Vec<String>,
    pub last_warnings: Vec<RenderWarning>,
    pub sources: SourceSnapshot,
}

impl Default for CompositorDiagnostics {
    fn default() -> Self {
        Self {
            backend: String::new(),
            produces_pixels: false,
            frames_rendered: 0,
            frames_failed: 0,
            warnings_emitted: 0,
            last_render_ms: 0.0,
            average_render_ms: 0.0,
            max_render_ms: 0.0,
            measured_fps: 0.0,
            last_width: 0,
            last_height: 0,
            last_sequence: 0,
            unsupported_sources: Vec::new(),
            last_warnings: Vec::new(),
            sources: SourceSnapshot::default(),
        }
    }
}

/// Pluggable rendering backend. Implementations are expected to be driven by
/// the broadcast core on each surface tick.
pub trait CompositorBackend {
    fn name(&self) -> &str;

    /// Whether this backend produces real programme pixels.
    fn produces_pixels(&self) -> bool;

    fn compose(&mut self, request: RenderRequest) -> Result<ComposedFrame, CompositorError>;

    /// Install the shared media frame store used by live Camera/VideoDevice/
    /// Media layers. Backends that do not render live media keep the default.
    fn set_media_frame_store(&mut self, _store: std::sync::Arc<crate::media::MediaFrameStore>) {}

    /// Optional measured backend diagnostics. Backends without measurements
    /// return identity fields only.
    fn diagnostics(&self) -> CompositorDiagnostics {
        CompositorDiagnostics {
            backend: self.name().to_string(),
            produces_pixels: self.produces_pixels(),
            ..CompositorDiagnostics::default()
        }
    }

    /// Optional source lifecycle snapshot.
    fn source_snapshot(&self) -> SourceSnapshot {
        SourceSnapshot::default()
    }
}

/// Contract-only backend. It validates the request and returns the compiled
/// plan with `FrameData::PlanOnly`; it is **not** a media renderer.
#[derive(Clone, Debug, Default)]
pub struct PlanOnlyBackend;

impl CompositorBackend for PlanOnlyBackend {
    fn name(&self) -> &str {
        "plan-only backend (no pixels rendered)"
    }

    fn produces_pixels(&self) -> bool {
        false
    }

    fn compose(&mut self, request: RenderRequest) -> Result<ComposedFrame, CompositorError> {
        let timestamp_ms = request.time_ms.max(0.0).round() as u64;
        Ok(ComposedFrame {
            surface: request.surface,
            scene_id: request.scene_id,
            plan: request.plan,
            from_plan: request.from_plan,
            transition: request.transition,
            data: FrameData::PlanOnly {
                media_rendering: "deferred: plan-only test backend emits no pixels",
            },
            backend: self.name().to_string(),
            generation: request.generation,
            timestamp_ms,
            sequence: 0,
            pixel_format: PixelFormat::Rgba8Srgb,
            color_space: ColorSpaceInfo::srgb(),
            render_duration_us: 0,
            warnings: Vec::new(),
        })
    }
}
