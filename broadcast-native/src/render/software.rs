//! Production software compositor backend.
//!
//! Rasterises `CompositionPlan`s on the CPU with `tiny-skia` (paths, fills,
//! gradients, pixmap transforms and compositing), `cosmic-text` + `swash`
//! (font shaping and glyph rasterisation) and `image` (decoding PNG, JPEG,
//! WebP, GIF, BMP and TIFF). It has **no GPUI dependency** and never touches
//! windowing or GPU state.
//!
//! See [`super`] for the backend evaluation (CPU vs `wgpu`) and the frame
//! output contract.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::sync::Arc;
use std::time::Instant;

use base64::Engine as _;
use cosmic_text::{
    Align as CosmicAlign, Attrs, Buffer, Family, FontSystem, Metrics, Shaping,
    Style as CosmicStyle, SwashCache, SwashContent, Weight,
};
use tiny_skia::{
    Color, FillRule, FilterQuality, GradientStop, IntSize, LinearGradient, Mask, Paint, Path,
    PathBuilder, Pattern, Pixmap, PixmapPaint, Point, RadialGradient, Rect, SpreadMode, Transform,
};

use super::color::{fallback_background, parse_color};
use super::transition::blend_transition;
use crate::compositor::{
    BackgroundPlan, ComposedFrame, CompositorBackend, CompositorDiagnostics, CompositorError,
    FrameData, LayerContent, LayerPlan, RenderRequest, RenderWarning, RenderWarningKind,
    SourceSnapshot,
};
use crate::frame_output::{ColorSpaceInfo, PixelFormat};
use crate::media::video::{MediaFrameStore, MediaSourcePhase};
use crate::scene::model::{
    BackgroundKind, FillType, Fit, ShapeKind, TextAlign, TransitionKind, VerticalAlign,
};

/// Hard cap on either output dimension accepted by the software backend.
pub const MAX_OUTPUT_DIMENSION: u32 = 4096;
/// Hard cap on total output pixels (4K UHD) to keep memory bounded.
pub const MAX_OUTPUT_PIXELS: u32 = 3840 * 2160;
const MAX_CACHED_IMAGES: usize = 24;
const MAX_CACHED_NESTED: usize = 24;
const MAX_CACHED_FRAMES: usize = 12;
const MAX_CACHED_FRAME_PIXELS: u64 = 32_000_000;

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
struct FrameCacheKey {
    scene_id: String,
    generation: u64,
    width: u32,
    height: u32,
}

struct CachedFrame {
    pixmap: Arc<Pixmap>,
    /// Straight-alpha RGBA8 bytes shared with output frames on cache hits.
    rgba: Arc<[u8]>,
    warnings: Vec<RenderWarning>,
    last_used: u64,
}

#[derive(Clone)]
struct CachedImage {
    pixmap: Arc<Pixmap>,
    last_used: u64,
}

struct CachedMediaPixmap {
    sequence: u64,
    width: u32,
    height: u32,
    pixmap: Arc<Pixmap>,
}

struct NestedCacheKey {
    scene_id: String,
    generation: u64,
    width: u32,
    height: u32,
    /// `u64::MAX` for time-independent (static) subtrees.
    time_key: u64,
}

impl PartialEq for NestedCacheKey {
    fn eq(&self, other: &Self) -> bool {
        self.scene_id == other.scene_id
            && self.generation == other.generation
            && self.width == other.width
            && self.height == other.height
            && self.time_key == other.time_key
    }
}

impl Eq for NestedCacheKey {}

impl std::hash::Hash for NestedCacheKey {
    fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
        self.scene_id.hash(state);
        self.generation.hash(state);
        self.width.hash(state);
        self.height.hash(state);
        self.time_key.hash(state);
    }
}

#[derive(Clone)]
struct NestedEntry {
    pixmap: Arc<Pixmap>,
    last_used: u64,
    warnings: Vec<RenderWarning>,
}

/// CPU compositor backend. Owns font shaping state, decoded-image caches,
/// source-lifecycle tracking and measured diagnostics.
pub struct SoftwareBackend {
    font_system: FontSystem,
    swash_cache: SwashCache,
    images: HashMap<String, CachedImage>,
    image_tick: u64,
    nested_cache: HashMap<NestedCacheKey, NestedEntry>,
    nested_tick: u64,
    frame_cache: HashMap<FrameCacheKey, CachedFrame>,
    frame_tick: u64,
    media_frames: Option<Arc<MediaFrameStore>>,
    media_pixmaps: HashMap<String, CachedMediaPixmap>,
    sources: BTreeMap<String, ()>,
    surface_keys: BTreeMap<String, Vec<String>>,
    acquired_count: u64,
    released_count: u64,
    reused_count: u64,
    failed_acquires: u64,
    image_cache_hits: u64,
    image_cache_misses: u64,
    nested_cache_hits: u64,
    nested_cache_misses: u64,
    frames_rendered: u64,
    frames_failed: u64,
    warnings_emitted: u64,
    last_render_ms: f32,
    total_render_ms: f64,
    max_render_ms: f32,
    measured_fps: f32,
    last_frame_time_ms: Option<u64>,
    last_width: u32,
    last_height: u32,
    last_sequence: u64,
    unsupported_sources: BTreeSet<String>,
    last_warnings: Vec<RenderWarning>,
}

impl std::fmt::Debug for SoftwareBackend {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SoftwareBackend")
            .field("frames_rendered", &self.frames_rendered)
            .field("cached_images", &self.images.len())
            .field("acquired_sources", &self.sources.len())
            .finish()
    }
}

impl Default for SoftwareBackend {
    fn default() -> Self {
        Self::new()
    }
}

impl SoftwareBackend {
    /// Create a backend with a fresh font system and empty caches.
    pub fn new() -> Self {
        Self {
            font_system: FontSystem::new(),
            swash_cache: SwashCache::new(),
            images: HashMap::new(),
            image_tick: 0,
            nested_cache: HashMap::new(),
            nested_tick: 0,
            frame_cache: HashMap::new(),
            frame_tick: 0,
            media_frames: None,
            media_pixmaps: HashMap::new(),
            sources: BTreeMap::new(),
            surface_keys: BTreeMap::new(),
            acquired_count: 0,
            released_count: 0,
            reused_count: 0,
            failed_acquires: 0,
            image_cache_hits: 0,
            image_cache_misses: 0,
            nested_cache_hits: 0,
            nested_cache_misses: 0,
            frames_rendered: 0,
            frames_failed: 0,
            warnings_emitted: 0,
            last_render_ms: 0.0,
            total_render_ms: 0.0,
            max_render_ms: 0.0,
            measured_fps: 0.0,
            last_frame_time_ms: None,
            last_width: 0,
            last_height: 0,
            last_sequence: 0,
            unsupported_sources: BTreeSet::new(),
            last_warnings: Vec::new(),
        }
    }

    /// Number of decoded images currently cached. Bounded by
    /// `MAX_CACHED_IMAGES`.
    pub fn cached_image_count(&self) -> usize {
        self.images.len()
    }

    /// Convert/prepare the latest live media frame for a source key, caching
    /// the premultiplied pixmap by frame sequence. Preview/Programme/editor can
    /// all share the same converted frame when capture is slower than render.
    fn media_layer_pixmap(
        &mut self,
        source_key: &str,
        warnings: &mut Vec<RenderWarning>,
        element_id: &str,
        kind: &str,
    ) -> Option<Arc<Pixmap>> {
        let Some(store) = self.media_frames.clone() else {
            return None;
        };
        let phase = store.phase(source_key);
        if matches!(
            phase,
            Some(MediaSourcePhase::Error) | Some(MediaSourcePhase::Unsupported)
        ) {
            let message = store
                .status(source_key)
                .and_then(|(_, message)| message)
                .unwrap_or_else(|| format!("{kind} source '{source_key}' is unavailable."));
            push_warning(
                warnings,
                RenderWarning::unsupported(message, Some(element_id.to_string()))
                    .with_source(source_key),
            );
            return None;
        }
        let frame = store.latest(source_key)?;
        if let Some(cached) = self.media_pixmaps.get(source_key) {
            if cached.sequence == frame.sequence
                && cached.width == frame.width
                && cached.height == frame.height
            {
                return Some(cached.pixmap.clone());
            }
        }
        if frame.width == 0
            || frame.height == 0
            || frame.rgba.len() != frame.width as usize * frame.height as usize * 4
        {
            push_warning(
                warnings,
                RenderWarning {
                    kind: RenderWarningKind::DecodeFailed,
                    message: format!("{kind} source '{source_key}' delivered an invalid frame."),
                    element_id: Some(element_id.to_string()),
                    source_key: Some(source_key.to_string()),
                },
            );
            return None;
        }
        let mut premultiplied = vec![0u8; frame.rgba.len()];
        for (src_px, dst_px) in frame
            .rgba
            .chunks_exact(4)
            .zip(premultiplied.chunks_exact_mut(4))
        {
            let alpha = src_px[3] as u32;
            dst_px[0] = (src_px[0] as u32 * alpha / 255) as u8;
            dst_px[1] = (src_px[1] as u32 * alpha / 255) as u8;
            dst_px[2] = (src_px[2] as u32 * alpha / 255) as u8;
            dst_px[3] = src_px[3];
        }
        let size = IntSize::from_wh(frame.width, frame.height)?;
        let pixmap = Arc::new(Pixmap::from_vec(premultiplied, size)?);
        if self.media_pixmaps.len() >= 24 && !self.media_pixmaps.contains_key(source_key) {
            self.media_pixmaps.clear();
        }
        self.media_pixmaps.insert(
            source_key.to_string(),
            CachedMediaPixmap {
                sequence: frame.sequence,
                width: frame.width,
                height: frame.height,
                pixmap: pixmap.clone(),
            },
        );
        Some(pixmap)
    }

    // ----- Source lifecycle -------------------------------------------------

    fn update_surface_sources(&mut self, surface: &str, keys: &[String]) {
        let mut unique: Vec<String> = keys.to_vec();
        unique.sort();
        unique.dedup();
        self.surface_keys.insert(surface.to_string(), unique);

        let mut union: BTreeSet<String> = BTreeSet::new();
        for keys in self.surface_keys.values() {
            for key in keys {
                union.insert(key.clone());
            }
        }

        // Acquire newly-needed keys. Shared keys are counted as reused rather
        // than acquired twice.
        for key in &union {
            if self.sources.contains_key(key) {
                self.reused_count += 1;
            } else {
                self.sources.insert(key.clone(), ());
                self.acquired_count += 1;
                // Media capture devices, browsers/NDI and video playback are
                // not implemented in Phase 3: the handle is tracked so it is
                // released cleanly, but acquisition reports failure.
                if is_deferred_source_key(key) {
                    self.failed_acquires += 1;
                }
            }
        }

        // Release keys no surface references any more.
        let stale: Vec<String> = self
            .sources
            .keys()
            .filter(|key| !union.contains(*key))
            .cloned()
            .collect();
        for key in stale {
            if self.sources.remove(&key).is_some() {
                self.released_count += 1;
            }
        }

        // Drop empty surface entries so inactive consumers don't pin sources.
        self.surface_keys.retain(|_, keys| !keys.is_empty());
    }

    // ----- Images -----------------------------------------------------------

    fn load_image(
        &mut self,
        src: &str,
        element_id: Option<&str>,
        warnings: &mut Vec<RenderWarning>,
    ) -> Option<Arc<Pixmap>> {
        let trimmed = src.trim();
        if trimmed.is_empty() {
            push_warning(
                warnings,
                RenderWarning {
                    kind: RenderWarningKind::MissingMedia,
                    message: "Image layer has no source configured.".into(),
                    element_id: element_id.map(str::to_string),
                    source_key: None,
                },
            );
            return None;
        }
        self.image_tick += 1;
        let tick = self.image_tick;
        if let Some(entry) = self.images.get_mut(trimmed) {
            entry.last_used = tick;
            self.image_cache_hits += 1;
            return Some(entry.pixmap.clone());
        }
        self.image_cache_misses += 1;

        let bytes = match decode_image_source(trimmed) {
            Ok(bytes) => bytes,
            Err(message) => {
                push_warning(
                    warnings,
                    RenderWarning {
                        kind: RenderWarningKind::MissingMedia,
                        message,
                        element_id: element_id.map(str::to_string),
                        source_key: None,
                    },
                );
                return None;
            }
        };
        let decoded = match image::load_from_memory(&bytes) {
            Ok(image) => image,
            Err(error) => {
                push_warning(
                    warnings,
                    RenderWarning {
                        kind: RenderWarningKind::DecodeFailed,
                        message: format!("Could not decode image: {error}"),
                        element_id: element_id.map(str::to_string),
                        source_key: None,
                    },
                );
                return None;
            }
        };
        let rgba = decoded.to_rgba8();
        let (w, h) = rgba.dimensions();
        if w == 0 || h == 0 || w > 8192 || h > 8192 || (w as u64 * h as u64) > 64_000_000 {
            push_warning(
                warnings,
                RenderWarning {
                    kind: RenderWarningKind::DecodeFailed,
                    message: format!("Image dimensions {w}x{h} exceed the supported limit."),
                    element_id: element_id.map(str::to_string),
                    source_key: None,
                },
            );
            return None;
        }
        let raw = rgba.into_raw();
        let mut premultiplied = vec![0u8; raw.len()];
        for (src_px, dst_px) in raw.chunks_exact(4).zip(premultiplied.chunks_exact_mut(4)) {
            let a = src_px[3] as u32;
            dst_px[0] = (src_px[0] as u32 * a / 255) as u8;
            dst_px[1] = (src_px[1] as u32 * a / 255) as u8;
            dst_px[2] = (src_px[2] as u32 * a / 255) as u8;
            dst_px[3] = src_px[3];
        }
        let size = IntSize::from_wh(w, h)?;
        let Some(pixmap) = Pixmap::from_vec(premultiplied, size) else {
            push_warning(
                warnings,
                RenderWarning {
                    kind: RenderWarningKind::DecodeFailed,
                    message: "Decoded image buffer was rejected by the rasteriser.".into(),
                    element_id: element_id.map(str::to_string),
                    source_key: None,
                },
            );
            return None;
        };
        let pixmap = Arc::new(pixmap);
        self.images.insert(
            trimmed.to_string(),
            CachedImage {
                pixmap: pixmap.clone(),
                last_used: tick,
            },
        );
        self.evict_images();
        Some(pixmap)
    }

    fn evict_images(&mut self) {
        while self.images.len() > MAX_CACHED_IMAGES {
            let Some(oldest) = self
                .images
                .iter()
                .min_by_key(|(_, image)| image.last_used)
                .map(|(key, _)| key.clone())
            else {
                break;
            };
            self.images.remove(&oldest);
        }
    }

    // ----- Rendering entry point -------------------------------------------

    fn render_request(
        &mut self,
        request: &RenderRequest,
        width: u32,
        height: u32,
        warnings: &mut Vec<RenderWarning>,
    ) -> Pixmap {
        if let (Some(from_plan), Some(overlay)) = (&request.from_plan, &request.transition) {
            let progress = overlay.progress.clamp(0.0, 1.0);
            if overlay.kind == TransitionKind::Cut || progress >= 1.0 {
                return self.render_plan_cached(&request.plan, width, height, request, warnings);
            }
            if progress <= 0.0 {
                return self.render_plan_cached(from_plan, width, height, request, warnings);
            }
            let outgoing = self.render_plan_cached(from_plan, width, height, request, warnings);
            let incoming = self.render_plan_cached(&request.plan, width, height, request, warnings);
            blend_transition(&outgoing, &incoming, overlay.kind, progress)
        } else {
            self.render_plan_cached(&request.plan, width, height, request, warnings)
        }
    }

    /// Render a plan, reusing a cached pixmap when the plan is static
    /// (`!plan.has_animation`) and the scene/generation/output size match.
    /// Layer, image and shadow blurs dominate CPU rendering, so this avoids
    /// recomputation across Preview/Programme re-renders, transitions and
    /// editor repaints until an edit bumps the generation.
    fn render_plan_cached(
        &mut self,
        plan: &crate::compositor::CompositionPlan,
        width: u32,
        height: u32,
        request: &RenderRequest,
        warnings: &mut Vec<RenderWarning>,
    ) -> Pixmap {
        if plan.has_animation {
            return self.render_plan(plan, width, height, request, warnings);
        }
        let key = FrameCacheKey {
            scene_id: plan.scene_id.clone(),
            generation: request.generation,
            width,
            height,
        };
        self.frame_tick = self.frame_tick.wrapping_add(1);
        let tick = self.frame_tick;
        if let Some(cached) = self.frame_cache.get_mut(&key) {
            cached.last_used = tick;
            let pixmap = cached.pixmap.clone();
            for warning in &cached.warnings {
                push_warning(warnings, warning.clone());
            }
            return pixmap.as_ref().clone();
        }
        let mut plan_warnings = Vec::new();
        let pixmap = self.render_plan(plan, width, height, request, &mut plan_warnings);
        for warning in &plan_warnings {
            push_warning(warnings, warning.clone());
        }
        let rgba: Arc<[u8]> = Arc::from(pixmap.clone().take_demultiplied().into_boxed_slice());
        let arc = Arc::new(pixmap);
        self.insert_frame_cache(key, arc.clone(), rgba, plan_warnings);
        arc.as_ref().clone()
    }

    /// Look up a static plan's cached frame bytes without copying. Updates the
    /// LRU stamp on hit.
    fn frame_cache_get(
        &mut self,
        plan: &crate::compositor::CompositionPlan,
        generation: u64,
        width: u32,
        height: u32,
    ) -> Option<(Arc<[u8]>, Vec<RenderWarning>)> {
        if plan.has_animation {
            return None;
        }
        let key = FrameCacheKey {
            scene_id: plan.scene_id.clone(),
            generation,
            width,
            height,
        };
        self.frame_tick = self.frame_tick.wrapping_add(1);
        let tick = self.frame_tick;
        let cached = self.frame_cache.get_mut(&key)?;
        cached.last_used = tick;
        Some((cached.rgba.clone(), cached.warnings.clone()))
    }

    fn insert_frame_cache(
        &mut self,
        key: FrameCacheKey,
        pixmap: Arc<Pixmap>,
        rgba: Arc<[u8]>,
        warnings: Vec<RenderWarning>,
    ) {
        let new_pixels = pixmap.width() as u64 * pixmap.height() as u64;
        let total_pixels = |cache: &HashMap<FrameCacheKey, CachedFrame>| -> u64 {
            cache
                .values()
                .map(|entry| entry.pixmap.width() as u64 * entry.pixmap.height() as u64)
                .sum()
        };
        while !self.frame_cache.is_empty()
            && (self.frame_cache.len() >= MAX_CACHED_FRAMES
                || total_pixels(&self.frame_cache) + new_pixels > MAX_CACHED_FRAME_PIXELS)
        {
            let Some(oldest_key) = self
                .frame_cache
                .iter()
                .min_by_key(|(_, entry)| entry.last_used)
                .map(|(key, _)| key.clone())
            else {
                break;
            };
            self.frame_cache.remove(&oldest_key);
        }
        self.frame_cache.insert(
            key,
            CachedFrame {
                pixmap,
                rgba,
                warnings,
                last_used: self.frame_tick,
            },
        );
    }

    fn render_plan(
        &mut self,
        plan: &crate::compositor::CompositionPlan,
        width: u32,
        height: u32,
        request: &RenderRequest,
        warnings: &mut Vec<RenderWarning>,
    ) -> Pixmap {
        let (canvas_w, canvas_h) = validate_canvas(plan.canvas_width, plan.canvas_height);
        if (canvas_w - plan.canvas_width).abs() > 0.01
            || (canvas_h - plan.canvas_height).abs() > 0.01
        {
            push_warning(
                warnings,
                RenderWarning {
                    kind: RenderWarningKind::InvalidGeometry,
                    message: format!(
                        "Scene '{}' has invalid canvas dimensions {}x{}; using {}x{}.",
                        plan.scene_id, plan.canvas_width, plan.canvas_height, canvas_w, canvas_h
                    ),
                    element_id: None,
                    source_key: None,
                },
            );
        }
        let Some(mut pixmap) = Pixmap::new(width, height) else {
            return empty_pixmap();
        };
        self.draw_background(&mut pixmap, &plan.background, warnings);
        let sx = width as f32 / canvas_w;
        let sy = height as f32 / canvas_h;
        self.draw_layers(
            &mut pixmap,
            &plan.layers,
            sx,
            sy,
            request.generation,
            request.time_ms,
            warnings,
        );
        pixmap
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_layers(
        &mut self,
        parent: &mut Pixmap,
        layers: &[LayerPlan],
        sx: f32,
        sy: f32,
        generation: u64,
        time_ms: f32,
        warnings: &mut Vec<RenderWarning>,
    ) {
        for layer in layers {
            self.draw_layer(parent, layer, sx, sy, generation, time_ms, warnings);
        }
    }

    fn draw_background(
        &mut self,
        pixmap: &mut Pixmap,
        background: &BackgroundPlan,
        warnings: &mut Vec<RenderWarning>,
    ) {
        let w = pixmap.width() as f32;
        let h = pixmap.height() as f32;
        match background.kind {
            BackgroundKind::Solid => {
                let raw = background
                    .color
                    .as_deref()
                    .unwrap_or(FALLBACK_BACKGROUND_CSS);
                let color =
                    parse_color_or_warn(raw, fallback_background(), warnings, None, "background");
                pixmap.fill(color);
            }
            BackgroundKind::Gradient => {
                let from_raw = background.from.as_deref().unwrap_or("#111827");
                let to_raw = background.to.as_deref().unwrap_or("#020617");
                let from = parse_color_or_warn(
                    from_raw,
                    Color::from_rgba8(17, 24, 39, 255),
                    warnings,
                    None,
                    "background",
                );
                let to = parse_color_or_warn(
                    to_raw,
                    Color::from_rgba8(2, 6, 23, 255),
                    warnings,
                    None,
                    "background",
                );
                let angle = background.angle.unwrap_or(135.0).to_radians();
                let end = Point::from_xy(angle.cos() * w, angle.sin() * h);
                let stops = vec![GradientStop::new(0.0, from), GradientStop::new(1.0, to)];
                if let Some(shader) = LinearGradient::new(
                    Point::from_xy(0.0, 0.0),
                    end,
                    stops,
                    SpreadMode::Pad,
                    Transform::identity(),
                ) {
                    let paint = Paint {
                        shader,
                        anti_alias: false,
                        ..Paint::default()
                    };
                    let rect = Rect::from_xywh(0.0, 0.0, w, h);
                    if let Some(rect) = rect {
                        pixmap.fill_rect(rect, &paint, Transform::identity(), None);
                    }
                } else {
                    pixmap.fill(from);
                }
            }
            BackgroundKind::Image => {
                let src = background.src.as_deref().unwrap_or("");
                if let Some(image) = self.load_image(src, None, warnings) {
                    let iw = image.width() as f32;
                    let ih = image.height() as f32;
                    if iw > 0.0 && ih > 0.0 {
                        let scale = (w / iw).max(h / ih);
                        let dw = iw * scale;
                        let dh = ih * scale;
                        let dx = (w - dw) / 2.0;
                        let dy = (h - dh) / 2.0;
                        let pattern_transform =
                            Transform::from_translate(dx, dy).pre_scale(dw / iw, dh / ih);
                        let shader = Pattern::new(
                            image.as_ref().as_ref(),
                            SpreadMode::Pad,
                            FilterQuality::Bilinear,
                            1.0,
                            pattern_transform,
                        );
                        let paint = Paint {
                            shader,
                            anti_alias: false,
                            ..Paint::default()
                        };
                        if let Some(rect) = Rect::from_xywh(0.0, 0.0, w, h) {
                            pixmap.fill_rect(rect, &paint, Transform::identity(), None);
                        }
                        return;
                    }
                }
                let raw = background
                    .color
                    .as_deref()
                    .unwrap_or(FALLBACK_BACKGROUND_CSS);
                let fallback =
                    parse_color_or_warn(raw, fallback_background(), warnings, None, "background");
                pixmap.fill(fallback);
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_layer(
        &mut self,
        parent: &mut Pixmap,
        layer: &LayerPlan,
        sx: f32,
        sy: f32,
        generation: u64,
        time_ms: f32,
        warnings: &mut Vec<RenderWarning>,
    ) {
        let opacity = layer.opacity.clamp(0.0, 1.0);
        if opacity <= 0.0 {
            return;
        }
        if matches!(layer.content, LayerContent::AudioInput { .. }) {
            // AudioInput is non-visual; it is tracked by activation/source
            // lifecycle but never painted.
            return;
        }
        let fx = layer.frame.x * sx;
        let fy = layer.frame.y * sy;
        let fw = layer.frame.width * sx;
        let fh = layer.frame.height * sy;
        if !fx.is_finite()
            || !fy.is_finite()
            || !fw.is_finite()
            || !fh.is_finite()
            || fw <= 0.0
            || fh <= 0.0
        {
            push_warning(
                warnings,
                RenderWarning {
                    kind: RenderWarningKind::InvalidGeometry,
                    message: format!(
                        "Layer '{}' has invalid frame geometry ({}x{}).",
                        layer.element_id, layer.frame.width, layer.frame.height
                    ),
                    element_id: Some(layer.element_id.clone()),
                    source_key: None,
                },
            );
            return;
        }
        let transform = element_transform(layer, fx, fy, fw, fh, sx, sy);
        let scale_avg = (sx + sy) / 2.0;
        let radius_px = layer.crop.as_ref().map(|_| 0.0).unwrap_or(0.0);
        let _ = radius_px; // crop is per-content; radius comes from each content variant
        let blur_px = layer.blur.unwrap_or(0.0).clamp(0.0, 80.0) * scale_avg;
        let lw = fw.round().clamp(1.0, MAX_OUTPUT_DIMENSION as f32) as u32;
        let lh = fh.round().clamp(1.0, MAX_OUTPUT_DIMENSION as f32) as u32;

        match &layer.content {
            LayerContent::Text {
                text,
                font_family,
                font_size,
                font_weight,
                italic,
                color,
                align,
                vertical_align,
                line_height,
                letter_spacing,
                shadow,
                background_color,
                background_opacity,
                padding,
                radius,
                ..
            } => {
                let Some(mut layer_pixmap) = Pixmap::new(lw, lh) else {
                    return;
                };
                let radius_local = radius.max(0.0) * scale_avg * (lw as f32 / fw);
                if *background_opacity > 0.0 {
                    let raw = background_color.as_deref().unwrap_or("#000000");
                    let mut bg = parse_color_or_warn(
                        raw,
                        Color::from_rgba8(0, 0, 0, 255),
                        warnings,
                        Some(&layer.element_id),
                        "text background",
                    );
                    bg = with_alpha(bg, bg.alpha() * background_opacity.clamp(0.0, 1.0));
                    fill_rounded_rect(
                        &mut layer_pixmap,
                        0.0,
                        0.0,
                        lw as f32,
                        lh as f32,
                        radius_local,
                        bg,
                    );
                }
                let text_color = parse_color_or_warn(
                    color,
                    Color::from_rgba8(255, 255, 255, 255),
                    warnings,
                    Some(&layer.element_id),
                    "text colour",
                );
                let lx = lw as f32 / fw;
                let ly = lh as f32 / fh;
                let pad_x = padding.max(0.0) * sx * lx;
                let pad_y = padding.max(0.0) * sy * ly;
                let font_px = (font_size.max(0.0) * sy * ly).max(1.0);
                let weight = parse_weight(font_weight);
                let request = TextBlock {
                    text,
                    font_family,
                    font_size_px: font_px,
                    weight,
                    italic: *italic,
                    color: text_color,
                    align: *align,
                    vertical: vertical_align.unwrap_or(VerticalAlign::Middle),
                    line_height: line_height.clamp(0.5, 4.0),
                    letter_spacing_em: if font_size.abs() > 0.001 {
                        letter_spacing / font_size
                    } else {
                        0.0
                    },
                    shadow: *shadow,
                    shadow_offset: 4.0 * sy * ly,
                    padding_x: pad_x,
                    padding_y: pad_y,
                    inner_width: (lw as f32 - 2.0 * pad_x).max(1.0),
                    inner_height: (lh as f32 - 2.0 * pad_y).max(1.0),
                    fit_shrink: true,
                    min_font_px: 8.0,
                };
                render_text_block(
                    &mut self.font_system,
                    &mut self.swash_cache,
                    &mut layer_pixmap,
                    &request,
                );
                if blur_px > 0.5 {
                    box_blur(&mut layer_pixmap, blur_px.min(60.0));
                }
                let local_to_parent = local_frame_to_parent(transform, fx, fy, fw, fh, lw, lh);
                composite_layer(parent, &layer_pixmap, local_to_parent, opacity);
            }
            LayerContent::Image {
                src, fit, radius, ..
            } => {
                let radius_local = radius.max(0.0) * scale_avg;
                let Some(image) = self.load_image(src, Some(&layer.element_id), warnings) else {
                    let layer_pixmap = placeholder_pixmap(
                        &mut self.font_system,
                        &mut self.swash_cache,
                        lw,
                        lh,
                        radius_local,
                        "Image unavailable",
                        scale_avg,
                    );
                    let local_to_parent = local_frame_to_parent(transform, fx, fy, fw, fh, lw, lh);
                    composite_layer(parent, &layer_pixmap, local_to_parent, opacity);
                    return;
                };
                if blur_px > 0.5 {
                    let Some(mut layer_pixmap) = Pixmap::new(lw, lh) else {
                        return;
                    };
                    let to_layer = Transform::from_scale(lw as f32 / fw, lh as f32 / fh)
                        .pre_translate(-fx, -fy);
                    draw_image_into(
                        &mut layer_pixmap,
                        &image,
                        layer,
                        *fit,
                        fx,
                        fy,
                        fw,
                        fh,
                        radius_local,
                        opacity,
                        1.0,
                        to_layer,
                        false,
                    );
                    box_blur(&mut layer_pixmap, blur_px.min(60.0));
                    let local_to_parent = local_frame_to_parent(transform, fx, fy, fw, fh, lw, lh);
                    composite_layer(parent, &layer_pixmap, local_to_parent, opacity);
                } else {
                    draw_image_into(
                        parent,
                        &image,
                        layer,
                        *fit,
                        fx,
                        fy,
                        fw,
                        fh,
                        radius_local,
                        opacity,
                        1.0,
                        transform,
                        false,
                    );
                }
            }
            LayerContent::Shape {
                shape,
                fill,
                fill_type,
                gradient_from,
                gradient_to,
                gradient_angle,
                fill_opacity,
                radius,
            } => {
                let radius_local = radius.max(0.0) * scale_avg;
                let shape_path = shape_path(*shape, fx, fy, fw, fh, radius_local);
                let Some(path) = shape_path else {
                    return;
                };
                let Some(paint) = shape_paint(
                    fill,
                    *fill_type,
                    gradient_from.as_deref(),
                    gradient_to.as_deref(),
                    *gradient_angle,
                    *fill_opacity,
                    opacity,
                    fx,
                    fy,
                    fw,
                    fh,
                    warnings,
                    Some(&layer.element_id),
                ) else {
                    return;
                };
                if blur_px > 0.5 {
                    let Some(mut layer_pixmap) = Pixmap::new(lw, lh) else {
                        return;
                    };
                    let to_layer = Transform::from_scale(lw as f32 / fw, lh as f32 / fh)
                        .pre_translate(-fx, -fy);
                    layer_pixmap.fill_path(&path, &paint, FillRule::Winding, to_layer, None);
                    box_blur(&mut layer_pixmap, blur_px.min(60.0));
                    let local_to_parent = local_frame_to_parent(transform, fx, fy, fw, fh, lw, lh);
                    composite_layer(parent, &layer_pixmap, local_to_parent, opacity);
                } else {
                    parent.fill_path(&path, &paint, FillRule::Winding, transform, None);
                }
            }
            LayerContent::Scene {
                scene_id,
                fit,
                radius,
                canvas_width,
                canvas_height,
                background,
                layers,
                missing_scene,
                cycle_cut,
                depth_cut,
            } => {
                let radius_px = radius.max(0.0) * scale_avg;
                if *missing_scene || scene_id.is_empty() {
                    push_warning(
                        warnings,
                        RenderWarning {
                            kind: RenderWarningKind::MissingScene,
                            message: format!(
                                "Nested scene '{}' is missing; drawn as a labelled placeholder.",
                                scene_id
                            ),
                            element_id: Some(layer.element_id.clone()),
                            source_key: None,
                        },
                    );
                    let layer_pixmap = placeholder_pixmap(
                        &mut self.font_system,
                        &mut self.swash_cache,
                        lw,
                        lh,
                        radius_px * (lw as f32 / fw),
                        "Scene unavailable",
                        scale_avg,
                    );
                    let local_to_parent = local_frame_to_parent(transform, fx, fy, fw, fh, lw, lh);
                    composite_layer(parent, &layer_pixmap, local_to_parent, opacity);
                    return;
                }
                if *cycle_cut {
                    push_warning(
                        warnings,
                        RenderWarning {
                            kind: RenderWarningKind::CircularSceneGraph,
                            message: format!(
                                "Scene graph cycle involving '{scene_id}' was cut at '{}'; drawn as a placeholder.",
                                layer.element_id
                            ),
                            element_id: Some(layer.element_id.clone()),
                            source_key: None,
                        },
                    );
                    let layer_pixmap = placeholder_pixmap(
                        &mut self.font_system,
                        &mut self.swash_cache,
                        lw,
                        lh,
                        radius_px * (lw as f32 / fw),
                        "Scene cycle detected",
                        scale_avg,
                    );
                    let local_to_parent = local_frame_to_parent(transform, fx, fy, fw, fh, lw, lh);
                    composite_layer(parent, &layer_pixmap, local_to_parent, opacity);
                    return;
                }
                if *depth_cut {
                    push_warning(
                        warnings,
                        RenderWarning {
                            kind: RenderWarningKind::SceneNestingTooDeep,
                            message: format!(
                                "Scene nesting limit reached at '{}'; deeper content is not rendered.",
                                layer.element_id
                            ),
                            element_id: Some(layer.element_id.clone()),
                            source_key: None,
                        },
                    );
                    let layer_pixmap = placeholder_pixmap(
                        &mut self.font_system,
                        &mut self.swash_cache,
                        lw,
                        lh,
                        radius_px * (lw as f32 / fw),
                        "Scene nesting too deep",
                        scale_avg,
                    );
                    let local_to_parent = local_frame_to_parent(transform, fx, fy, fw, fh, lw, lh);
                    composite_layer(parent, &layer_pixmap, local_to_parent, opacity);
                    return;
                }
                let (cw, ch) = validate_canvas(*canvas_width, *canvas_height);
                let fit_scale = match fit {
                    Fit::Contain => (fw / cw).min(fh / ch),
                    Fit::Cover => (fw / cw).max(fh / ch),
                };
                let fit_scale = if fit_scale.is_finite() && fit_scale > 0.0 {
                    fit_scale
                } else {
                    (fw / cw).min(fh / ch)
                };
                let dest_w = cw * fit_scale;
                let dest_h = ch * fit_scale;
                let dx = fx + (fw - dest_w) / 2.0;
                let dy = fy + (fh - dest_h) / 2.0;
                let nw = dest_w.round().clamp(1.0, MAX_OUTPUT_DIMENSION as f32) as u32;
                let nh = dest_h.round().clamp(1.0, MAX_OUTPUT_DIMENSION as f32) as u32;
                let static_layers = layers_are_static(layers);
                let (nested_pix, nested_warnings) = self.render_nested(
                    scene_id,
                    cw,
                    ch,
                    background,
                    layers,
                    nw,
                    nh,
                    generation,
                    time_ms,
                    static_layers,
                );
                for warning in nested_warnings {
                    push_warning(warnings, warning);
                }
                let Some(mut layer_pixmap) = Pixmap::new(lw, lh) else {
                    return;
                };
                let lx = lw as f32 / fw;
                let ly = lh as f32 / fh;
                let sx_map = (dest_w / nw as f32) * lx;
                let sy_map = (dest_h / nh as f32) * ly;
                let tx_map = (dx - fx) * lx;
                let ty_map = (dy - fy) * ly;
                let nested_transform =
                    Transform::from_row(sx_map, 0.0, 0.0, sy_map, tx_map, ty_map);
                let nested_paint = PixmapPaint {
                    opacity: 1.0,
                    quality: FilterQuality::Bilinear,
                    ..PixmapPaint::default()
                };
                layer_pixmap.draw_pixmap(
                    0,
                    0,
                    nested_pix.as_ref().as_ref(),
                    &nested_paint,
                    nested_transform,
                    None,
                );
                let clip_radius = radius_px * lx;
                clip_pixmap_rounded(&mut layer_pixmap, clip_radius);
                if blur_px > 0.5 {
                    box_blur(&mut layer_pixmap, blur_px.min(60.0));
                }
                let local_to_parent = local_frame_to_parent(transform, fx, fy, fw, fh, lw, lh);
                composite_layer(parent, &layer_pixmap, local_to_parent, opacity);
            }
            LayerContent::Camera {
                device_id,
                fit,
                radius,
                mirror,
                source_key,
                ..
            }
            | LayerContent::VideoDevice {
                device_id,
                fit,
                radius,
                mirror,
                source_key,
                ..
            } => {
                let is_camera = matches!(layer.content, LayerContent::Camera { .. });
                let kind = if is_camera {
                    "Camera"
                } else {
                    "Video capture device"
                };
                let radius_local = radius.max(0.0) * scale_avg;
                if let Some(image) =
                    self.media_layer_pixmap(source_key, warnings, &layer.element_id, kind)
                {
                    let local_to_parent = local_frame_to_parent(transform, fx, fy, fw, fh, lw, lh);
                    if blur_px > 0.5 {
                        let Some(mut layer_pixmap) = Pixmap::new(lw, lh) else {
                            return;
                        };
                        let to_layer = Transform::from_scale(lw as f32 / fw, lh as f32 / fh)
                            .pre_translate(-fx, -fy);
                        draw_image_into(
                            &mut layer_pixmap,
                            &image,
                            layer,
                            *fit,
                            fx,
                            fy,
                            fw,
                            fh,
                            radius_local,
                            opacity,
                            1.0,
                            to_layer,
                            *mirror,
                        );
                        box_blur(&mut layer_pixmap, blur_px.min(60.0));
                        composite_layer(parent, &layer_pixmap, local_to_parent, opacity);
                    } else {
                        draw_image_into(
                            parent,
                            &image,
                            layer,
                            *fit,
                            fx,
                            fy,
                            fw,
                            fh,
                            radius_local,
                            opacity,
                            1.0,
                            transform,
                            *mirror,
                        );
                    }
                } else {
                    let phase = self
                        .media_frames
                        .as_ref()
                        .and_then(|store| store.status(source_key));
                    let detail = match phase {
                        Some((MediaSourcePhase::Loading, _)) => "Opening source…".to_string(),
                        Some((MediaSourcePhase::Paused, _)) => "Paused".to_string(),
                        Some((MediaSourcePhase::Stopped, _)) => "Stopped".to_string(),
                        Some((MediaSourcePhase::Ended, _)) => "Ended".to_string(),
                        Some((MediaSourcePhase::Error, _)) => "No signal".to_string(),
                        Some((MediaSourcePhase::Unsupported, _)) => "Unavailable".to_string(),
                        Some((_, Some(_))) => "Starting stream…".to_string(),
                        _ => {
                            let label = format!(
                                "{kind}{}\nNo live frame",
                                if device_id.is_empty() {
                                    String::new()
                                } else {
                                    format!(" · {device_id}")
                                }
                            );
                            warn_unsupported(warnings, &layer.element_id, source_key, kind);
                            let local_to_parent =
                                local_frame_to_parent(transform, fx, fy, fw, fh, lw, lh);
                            let placeholder = placeholder_pixmap(
                                &mut self.font_system,
                                &mut self.swash_cache,
                                lw,
                                lh,
                                radius_local,
                                &label,
                                scale_avg,
                            );
                            composite_layer(parent, &placeholder, local_to_parent, opacity);
                            return;
                        }
                    };
                    let label = format!(
                        "{kind}{}\n{detail}",
                        if device_id.is_empty() {
                            String::new()
                        } else {
                            format!(" · {device_id}")
                        }
                    );
                    let local_to_parent = local_frame_to_parent(transform, fx, fy, fw, fh, lw, lh);
                    let placeholder = placeholder_pixmap(
                        &mut self.font_system,
                        &mut self.swash_cache,
                        lw,
                        lh,
                        radius_local,
                        &label,
                        scale_avg,
                    );
                    composite_layer(parent, &placeholder, local_to_parent, opacity);
                }
            }
            LayerContent::Capture {
                is_window,
                source_key,
                source_name,
                fit,
                radius,
                ..
            } => {
                let kind = if *is_window {
                    "Window capture"
                } else {
                    "Display capture"
                };
                let radius_local = radius.max(0.0) * scale_avg;
                let image = source_key.as_deref().and_then(|key| {
                    self.media_layer_pixmap(key, warnings, &layer.element_id, kind)
                });
                if let Some(image) = image {
                    let local_to_parent = local_frame_to_parent(transform, fx, fy, fw, fh, lw, lh);
                    if blur_px > 0.5 {
                        let Some(mut layer_pixmap) = Pixmap::new(lw, lh) else {
                            return;
                        };
                        let to_layer = Transform::from_scale(lw as f32 / fw, lh as f32 / fh)
                            .pre_translate(-fx, -fy);
                        draw_image_into(
                            &mut layer_pixmap,
                            &image,
                            layer,
                            *fit,
                            fx,
                            fy,
                            fw,
                            fh,
                            radius_local,
                            opacity,
                            1.0,
                            to_layer,
                            false,
                        );
                        box_blur(&mut layer_pixmap, blur_px.min(60.0));
                        composite_layer(parent, &layer_pixmap, local_to_parent, opacity);
                    } else {
                        draw_image_into(
                            parent,
                            &image,
                            layer,
                            *fit,
                            fx,
                            fy,
                            fw,
                            fh,
                            radius_local,
                            opacity,
                            1.0,
                            transform,
                            false,
                        );
                    }
                } else {
                    let detail = source_name
                        .as_deref()
                        .or(source_key.as_deref())
                        .unwrap_or("");
                    let state = self
                        .media_frames
                        .as_ref()
                        .and_then(|store| store.status(source_key.as_deref().unwrap_or("")));
                    let state_label = match state.as_ref().map(|(phase, _)| *phase) {
                        Some(MediaSourcePhase::Error) => "Unavailable",
                        Some(MediaSourcePhase::Running) => "Waiting for first frame",
                        _ => "Select a source",
                    };
                    let label = if detail.is_empty() {
                        format!("{kind}\n{state_label}")
                    } else {
                        format!("{kind} · {detail}\n{state_label}")
                    };
                    if source_key.is_none() {
                        push_warning(
                            warnings,
                            RenderWarning::unsupported(
                                format!(
                                    "{kind} has no source selected; drawn as a labelled placeholder."
                                ),
                                Some(layer.element_id.clone()),
                            ),
                        );
                    }
                    self.draw_placeholder_layer(
                        parent, &label, transform, fx, fy, fw, fh, lw, lh, 0.0, opacity, scale_avg,
                    );
                }
            }
            LayerContent::Media {
                src,
                fit,
                radius,
                source_key,
                ..
            } => {
                let radius_local = radius.max(0.0) * scale_avg;
                if let Some(image) =
                    self.media_layer_pixmap(source_key, warnings, &layer.element_id, "Media")
                {
                    let local_to_parent = local_frame_to_parent(transform, fx, fy, fw, fh, lw, lh);
                    if blur_px > 0.5 {
                        let Some(mut layer_pixmap) = Pixmap::new(lw, lh) else {
                            return;
                        };
                        let to_layer = Transform::from_scale(lw as f32 / fw, lh as f32 / fh)
                            .pre_translate(-fx, -fy);
                        draw_image_into(
                            &mut layer_pixmap,
                            &image,
                            layer,
                            *fit,
                            fx,
                            fy,
                            fw,
                            fh,
                            radius_local,
                            opacity,
                            1.0,
                            to_layer,
                            false,
                        );
                        box_blur(&mut layer_pixmap, blur_px.min(60.0));
                        composite_layer(parent, &layer_pixmap, local_to_parent, opacity);
                    } else {
                        draw_image_into(
                            parent,
                            &image,
                            layer,
                            *fit,
                            fx,
                            fy,
                            fw,
                            fh,
                            radius_local,
                            opacity,
                            1.0,
                            transform,
                            false,
                        );
                    }
                } else {
                    let status = self
                        .media_frames
                        .as_ref()
                        .and_then(|store| store.status(source_key));
                    let label = if src.trim().is_empty() {
                        "Media\nNo source configured".to_string()
                    } else if let Some((phase, message)) = status.clone() {
                        match phase {
                            MediaSourcePhase::Loading => "Media\nOpening file…".to_string(),
                            MediaSourcePhase::Paused => "Media\nPaused".to_string(),
                            MediaSourcePhase::Stopped => "Media\nStopped".to_string(),
                            MediaSourcePhase::Ended => "Media\nEnded".to_string(),
                            MediaSourcePhase::Error => {
                                let _ = message;
                                "Media\nUnavailable".to_string()
                            }
                            _ => "Media\nWaiting for first frame".to_string(),
                        }
                    } else {
                        "Media\nNot active".to_string()
                    };
                    push_warning(
                        warnings,
                        RenderWarning {
                            kind: RenderWarningKind::MissingMedia,
                            message: format!(
                                "Media layer '{}' has no available frame ({}).",
                                layer.name,
                                status.and_then(|(_, message)| message).unwrap_or_else(|| {
                                    if src.trim().is_empty() {
                                        "no source configured".into()
                                    } else {
                                        "source is not active in any surface".into()
                                    }
                                })
                            ),
                            element_id: Some(layer.element_id.clone()),
                            source_key: Some(source_key.clone()),
                        },
                    );
                    let local_to_parent = local_frame_to_parent(transform, fx, fy, fw, fh, lw, lh);
                    let placeholder = placeholder_pixmap(
                        &mut self.font_system,
                        &mut self.swash_cache,
                        lw,
                        lh,
                        radius_local,
                        &label,
                        scale_avg,
                    );
                    composite_layer(parent, &placeholder, local_to_parent, opacity);
                }
            }
            LayerContent::Browser {
                url,
                mirror,
                radius,
                ndi_source,
                source_key,
                ..
            } => {
                let radius_local = radius.max(0.0) * scale_avg;
                let kind = if ndi_source.is_some() {
                    "NDI"
                } else {
                    "Browser capture"
                };
                let image = self.media_layer_pixmap(source_key, warnings, &layer.element_id, kind);
                if let Some(image) = image {
                    let local_to_parent = local_frame_to_parent(transform, fx, fy, fw, fh, lw, lh);
                    if blur_px > 0.5 {
                        let Some(mut layer_pixmap) = Pixmap::new(lw, lh) else {
                            return;
                        };
                        let to_layer = Transform::from_scale(lw as f32 / fw, lh as f32 / fh)
                            .pre_translate(-fx, -fy);
                        draw_image_into(
                            &mut layer_pixmap,
                            &image,
                            layer,
                            Fit::Contain,
                            fx,
                            fy,
                            fw,
                            fh,
                            radius_local,
                            opacity,
                            1.0,
                            to_layer,
                            mirror.unwrap_or(false),
                        );
                        box_blur(&mut layer_pixmap, blur_px.min(60.0));
                        composite_layer(parent, &layer_pixmap, local_to_parent, opacity);
                    } else {
                        draw_image_into(
                            parent,
                            &image,
                            layer,
                            Fit::Contain,
                            fx,
                            fy,
                            fw,
                            fh,
                            radius_local,
                            opacity,
                            1.0,
                            transform,
                            mirror.unwrap_or(false),
                        );
                    }
                } else {
                    let state = self
                        .media_frames
                        .as_ref()
                        .and_then(|store| store.status(source_key));
                    let state_label = match state.as_ref().map(|(phase, _)| *phase) {
                        Some(MediaSourcePhase::Error) => "Unavailable",
                        Some(MediaSourcePhase::Running)
                        | Some(MediaSourcePhase::Loading)
                        | Some(MediaSourcePhase::Playing) => "Waiting for first frame",
                        _ => "Not active",
                    };
                    let label = if let Some(ndi) = ndi_source {
                        format!("NDI · {ndi}\n{state_label}")
                    } else if url.trim().is_empty() || url.trim() == "https://" {
                        "Browser\nEnter a URL".to_string()
                    } else {
                        format!("Browser · {url}\n{state_label}")
                    };
                    self.draw_placeholder_layer(
                        parent, &label, transform, fx, fy, fw, fh, lw, lh, 0.0, opacity, scale_avg,
                    );
                }
            }
            LayerContent::Presentation { sample_title, .. } => {
                let label = format!(
                    "Live presentation{}\nSlide feed interface-only in Phase 3",
                    if sample_title.trim().is_empty() {
                        String::new()
                    } else {
                        format!(" · {}", sample_title.trim())
                    }
                );
                push_warning(
                    warnings,
                    RenderWarning::unsupported(
                        "Live presentation input is interface-only in Phase 3; drawn as a labelled placeholder."
                            .to_string(),
                        Some(layer.element_id.clone()),
                    ),
                );
                self.draw_placeholder_layer(
                    parent, &label, transform, fx, fy, fw, fh, lw, lh, 0.0, opacity, scale_avg,
                );
            }
            LayerContent::AudioInput { .. } => {}
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_placeholder_layer(
        &mut self,
        parent: &mut Pixmap,
        label: &str,
        transform: Transform,
        fx: f32,
        fy: f32,
        fw: f32,
        fh: f32,
        lw: u32,
        lh: u32,
        radius_px: f32,
        opacity: f32,
        scale_avg: f32,
    ) {
        let layer_pixmap = placeholder_pixmap(
            &mut self.font_system,
            &mut self.swash_cache,
            lw,
            lh,
            radius_px * (lw as f32 / fw).max(0.0),
            label,
            scale_avg,
        );
        let local_to_parent = local_frame_to_parent(transform, fx, fy, fw, fh, lw, lh);
        composite_layer(parent, &layer_pixmap, local_to_parent, opacity);
    }

    #[allow(clippy::too_many_arguments)]
    fn render_nested(
        &mut self,
        scene_id: &str,
        canvas_w: f32,
        canvas_h: f32,
        background: &BackgroundPlan,
        layers: &[LayerPlan],
        nw: u32,
        nh: u32,
        generation: u64,
        time_ms: f32,
        static_layers: bool,
    ) -> (Arc<Pixmap>, Vec<RenderWarning>) {
        let time_key = if static_layers {
            u64::MAX
        } else {
            time_ms.to_bits() as u64
        };
        let key = NestedCacheKey {
            scene_id: scene_id.to_string(),
            generation,
            width: nw,
            height: nh,
            time_key,
        };
        self.nested_tick += 1;
        let tick = self.nested_tick;
        if let Some(entry) = self.nested_cache.get_mut(&key) {
            entry.last_used = tick;
            self.nested_cache_hits += 1;
            return (entry.pixmap.clone(), entry.warnings.clone());
        }
        self.nested_cache_misses += 1;
        let Some(mut pixmap) = Pixmap::new(nw, nh) else {
            return (Arc::new(empty_pixmap()), Vec::new());
        };
        let mut warnings = Vec::new();
        self.draw_background(&mut pixmap, background, &mut warnings);
        let sx = nw as f32 / canvas_w;
        let sy = nh as f32 / canvas_h;
        self.draw_layers(
            &mut pixmap,
            layers,
            sx,
            sy,
            generation,
            time_ms,
            &mut warnings,
        );
        let pixmap = Arc::new(pixmap);
        self.nested_cache.insert(
            key,
            NestedEntry {
                pixmap: pixmap.clone(),
                last_used: tick,
                warnings: warnings.clone(),
            },
        );
        self.evict_nested();
        (pixmap, warnings)
    }

    fn evict_nested(&mut self) {
        while self.nested_cache.len() > MAX_CACHED_NESTED {
            let Some(oldest) = self
                .nested_cache
                .iter()
                .min_by_key(|(_, entry)| entry.last_used)
                .map(|(key, _)| NestedCacheKey {
                    scene_id: key.scene_id.clone(),
                    generation: key.generation,
                    width: key.width,
                    height: key.height,
                    time_key: key.time_key,
                })
            else {
                break;
            };
            self.nested_cache.remove(&oldest);
        }
    }
}

impl CompositorBackend for SoftwareBackend {
    fn name(&self) -> &str {
        "software CPU renderer (tiny-skia + cosmic-text)"
    }

    fn produces_pixels(&self) -> bool {
        true
    }

    fn set_media_frame_store(&mut self, store: std::sync::Arc<MediaFrameStore>) {
        self.media_frames = Some(store);
    }

    fn compose(&mut self, request: RenderRequest) -> Result<ComposedFrame, CompositorError> {
        let started = Instant::now();
        let width = request.plan.output_width;
        let height = request.plan.output_height;
        if width == 0
            || height == 0
            || width > MAX_OUTPUT_DIMENSION
            || height > MAX_OUTPUT_DIMENSION
            || width as u64 * height as u64 > MAX_OUTPUT_PIXELS as u64
        {
            self.frames_failed += 1;
            return Err(CompositorError::Backend(format!(
                "Unsupported output size {width}x{height}; the software renderer accepts at most {MAX_OUTPUT_DIMENSION} per side and {MAX_OUTPUT_PIXELS} pixels."
            )));
        }

        // Source lifecycle: surface references come from the plans actually
        // being rendered. During a transition the outgoing scene's sources are
        // still active until the transition completes.
        let mut keys: Vec<String> = request.plan.source_keys.clone();
        if request.transition.is_some() {
            if let Some(from_plan) = &request.from_plan {
                keys.extend(from_plan.source_keys.iter().cloned());
            }
        }
        self.update_surface_sources(request.surface.as_str(), &keys);

        let expected = width as usize * height as usize * 4;
        let direct_static = request.transition.is_none()
            && request.from_plan.is_none()
            && !request.plan.has_animation;
        let (bytes, warnings): (Arc<[u8]>, Vec<RenderWarning>) = if direct_static {
            if let Some(hit) =
                self.frame_cache_get(&request.plan, request.generation, width, height)
            {
                hit
            } else {
                let mut plan_warnings = Vec::new();
                let pixmap =
                    self.render_plan(&request.plan, width, height, &request, &mut plan_warnings);
                if pixmap.width() != width || pixmap.height() != height {
                    self.frames_failed += 1;
                    return Err(CompositorError::Backend(
                        "Renderer produced an unexpected frame size.".into(),
                    ));
                }
                let cache_pixmap = Arc::new(pixmap.clone());
                let bytes: Arc<[u8]> = Arc::from(pixmap.take_demultiplied().into_boxed_slice());
                if bytes.len() != expected {
                    self.frames_failed += 1;
                    return Err(CompositorError::Backend(
                        "Renderer produced an unexpected frame buffer length.".into(),
                    ));
                }
                let key = FrameCacheKey {
                    scene_id: request.plan.scene_id.clone(),
                    generation: request.generation,
                    width,
                    height,
                };
                self.frame_tick = self.frame_tick.wrapping_add(1);
                self.insert_frame_cache(key, cache_pixmap, bytes.clone(), plan_warnings.clone());
                (bytes, plan_warnings)
            }
        } else {
            let mut warnings = Vec::new();
            let pixmap = self.render_request(&request, width, height, &mut warnings);
            if pixmap.width() != width || pixmap.height() != height {
                self.frames_failed += 1;
                return Err(CompositorError::Backend(
                    "Renderer produced an unexpected frame size.".into(),
                ));
            }
            let bytes: Arc<[u8]> = Arc::from(pixmap.take_demultiplied().into_boxed_slice());
            if bytes.len() != expected {
                self.frames_failed += 1;
                return Err(CompositorError::Backend(
                    "Renderer produced an unexpected frame buffer length.".into(),
                ));
            }
            (bytes, warnings)
        };

        let elapsed = started.elapsed();
        let elapsed_ms = elapsed.as_secs_f32() * 1000.0;
        self.frames_rendered += 1;
        self.last_sequence = self.frames_rendered;
        self.last_render_ms = elapsed_ms;
        self.total_render_ms += elapsed.as_secs_f64() * 1000.0;
        self.max_render_ms = self.max_render_ms.max(elapsed_ms);
        self.last_width = width;
        self.last_height = height;
        self.warnings_emitted += warnings.len() as u64;
        for warning in &warnings {
            if warning.kind == RenderWarningKind::UnsupportedSource {
                self.unsupported_sources.insert(warning.message.clone());
            }
        }
        self.last_warnings = warnings.clone();

        let timestamp_ms = request.time_ms.max(0.0).round() as u64;
        if let Some(previous) = self.last_frame_time_ms {
            let delta = timestamp_ms.saturating_sub(previous);
            if delta > 0 {
                let instant = 1000.0 / delta as f32;
                self.measured_fps = if self.measured_fps <= 0.0 {
                    instant
                } else {
                    self.measured_fps * 0.8 + instant * 0.2
                };
            }
        }
        self.last_frame_time_ms = Some(timestamp_ms);

        Ok(ComposedFrame {
            surface: request.surface,
            scene_id: request.scene_id,
            plan: request.plan,
            from_plan: request.from_plan,
            transition: request.transition,
            data: FrameData::Rgba {
                width,
                height,
                bytes,
            },
            backend: self.name().to_string(),
            generation: request.generation,
            timestamp_ms,
            sequence: 0,
            pixel_format: PixelFormat::Rgba8Srgb,
            color_space: ColorSpaceInfo::srgb(),
            render_duration_us: elapsed.as_micros().min(u64::MAX as u128) as u64,
            warnings,
        })
    }

    fn diagnostics(&self) -> CompositorDiagnostics {
        let frames = self.frames_rendered.max(1) as f64;
        CompositorDiagnostics {
            backend: self.name().to_string(),
            produces_pixels: true,
            frames_rendered: self.frames_rendered,
            frames_failed: self.frames_failed,
            warnings_emitted: self.warnings_emitted,
            last_render_ms: self.last_render_ms,
            average_render_ms: (self.total_render_ms / frames) as f32,
            max_render_ms: self.max_render_ms,
            measured_fps: self.measured_fps,
            last_width: self.last_width,
            last_height: self.last_height,
            last_sequence: self.last_sequence,
            unsupported_sources: self.unsupported_sources.iter().cloned().collect(),
            last_warnings: self.last_warnings.clone(),
            sources: self.source_snapshot(),
        }
    }

    fn source_snapshot(&self) -> SourceSnapshot {
        let active: Vec<String> = self
            .surface_keys
            .values()
            .flat_map(|keys| keys.iter().cloned())
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect();
        SourceSnapshot {
            active_source_keys: active,
            surface_keys: self.surface_keys.clone(),
            acquired_keys: self.sources.keys().cloned().collect(),
            acquired_count: self.acquired_count,
            released_count: self.released_count,
            reused_count: self.reused_count,
            failed_acquires: self.failed_acquires,
            cached_images: self.images.len(),
            image_cache_hits: self.image_cache_hits,
            image_cache_misses: self.image_cache_misses,
            nested_cache_hits: self.nested_cache_hits,
            nested_cache_misses: self.nested_cache_misses,
        }
    }
}

// ---------------------------------------------------------------------------
// Geometry / drawing helpers
// ---------------------------------------------------------------------------

const FALLBACK_BACKGROUND_CSS: &str = "#0e0e10";

fn empty_pixmap() -> Pixmap {
    Pixmap::new(1, 1).expect("1x1 pixmap allocation cannot fail")
}

fn validate_canvas(width: f32, height: f32) -> (f32, f32) {
    let valid = |value: f32| value.is_finite() && value >= 0.5 && value <= 16384.0;
    (
        if valid(width) { width } else { 1920.0 },
        if valid(height) { height } else { 1080.0 },
    )
}

fn is_deferred_source_key(key: &str) -> bool {
    key.starts_with("browser:") || key.starts_with("desktop:")
}

fn parse_color_or_warn(
    raw: &str,
    fallback: Color,
    warnings: &mut Vec<RenderWarning>,
    element_id: Option<&str>,
    context: &str,
) -> Color {
    if let Some(color) = parse_color(raw) {
        return color;
    }
    push_warning(
        warnings,
        RenderWarning {
            kind: RenderWarningKind::InvalidColor,
            message: format!("Invalid {context} colour '{raw}'; using fallback."),
            element_id: element_id.map(str::to_string),
            source_key: None,
        },
    );
    fallback
}

fn push_warning(warnings: &mut Vec<RenderWarning>, warning: RenderWarning) {
    let key = warning.dedup_key();
    if warnings.iter().any(|existing| existing.dedup_key() == key) {
        return;
    }
    warnings.push(warning);
}

fn warn_unsupported(
    warnings: &mut Vec<RenderWarning>,
    element_id: &str,
    source_key: &str,
    kind: &str,
) {
    push_warning(
        warnings,
        RenderWarning::unsupported(
            format!(
                "{kind} is unavailable or not implemented in Phase 3 (source '{source_key}'); drawn as a labelled placeholder."
            ),
            Some(element_id.to_string()),
        )
        .with_source(source_key),
    );
}

fn with_alpha(color: Color, alpha: f32) -> Color {
    Color::from_rgba(
        color.red(),
        color.green(),
        color.blue(),
        (color.alpha() * alpha.clamp(0.0, 1.0)).clamp(0.0, 1.0),
    )
    .unwrap_or(color)
}

fn parse_weight(value: &str) -> Weight {
    let weight = match value.trim().to_ascii_lowercase().as_str() {
        "thin" | "100" => 100,
        "extralight" | "extra-light" | "200" => 200,
        "light" | "300" => 300,
        "regular" | "normal" | "400" | "" => 400,
        "medium" | "500" => 500,
        "semibold" | "semi-bold" | "600" => 600,
        "bold" | "700" => 700,
        "extrabold" | "extra-bold" | "800" => 800,
        "black" | "900" => 900,
        other => other.parse::<u16>().unwrap_or(400),
    };
    Weight(weight.clamp(1, 1000))
}

/// Compose an element's rotation/scale/animation transform around its centre.
fn element_transform(
    layer: &LayerPlan,
    fx: f32,
    fy: f32,
    fw: f32,
    fh: f32,
    sx: f32,
    sy: f32,
) -> Transform {
    let rotation = layer.frame.rotation.unwrap_or(0.0) + layer.transform.rotate;
    let angle = rotation.to_radians();
    let cos = angle.cos();
    let sin = angle.sin();
    let scale = if layer.transform.scale.is_finite() {
        layer.transform.scale
    } else {
        1.0
    };
    let mx = fx + fw / 2.0;
    let my = fy + fh / 2.0;
    let cx = mx + layer.transform.translate_x * sx;
    let cy = my + layer.transform.translate_y * sy;
    let a = cos * scale;
    let b = sin * scale;
    let tx = cx - (a * mx - b * my);
    let ty = cy - (b * mx + a * my);
    Transform::from_row(a, b, -b, a, tx, ty)
}

/// Matrix mapping layer-local pixel coordinates to parent coordinates,
/// including the element transform and the rounded layer bounds.
fn local_frame_to_parent(
    element_transform: Transform,
    fx: f32,
    fy: f32,
    fw: f32,
    fh: f32,
    lw: u32,
    lh: u32,
) -> Transform {
    let local_to_frame =
        Transform::from_translate(fx, fy).pre_scale(fw / lw as f32, fh / lh as f32);
    element_transform.pre_concat(local_to_frame)
}

fn composite_layer(parent: &mut Pixmap, layer: &Pixmap, transform: Transform, opacity: f32) {
    // Bilinear resampling is needed for rotation and scaling, but a 1:1 layer
    // blit (text, images, nested scenes at native output scale) is dramatically
    // faster with nearest sampling and avoids unnecessary interpolation blur.
    let unit_scale = (transform.sx - 1.0).abs() < 1e-3
        && (transform.sy - 1.0).abs() < 1e-3
        && transform.kx.abs() < 1e-5
        && transform.ky.abs() < 1e-5;
    let paint = PixmapPaint {
        opacity: opacity.clamp(0.0, 1.0),
        quality: if unit_scale {
            FilterQuality::Nearest
        } else {
            FilterQuality::Bilinear
        },
        ..PixmapPaint::default()
    };
    parent.draw_pixmap(0, 0, layer.as_ref(), &paint, transform, None);
}

fn rounded_rect_path(x: f32, y: f32, w: f32, h: f32, radius: f32) -> Option<Path> {
    if !x.is_finite() || !y.is_finite() || !w.is_finite() || !h.is_finite() || w <= 0.0 || h <= 0.0
    {
        return None;
    }
    let r = if radius.is_finite() {
        radius.max(0.0).min(w / 2.0).min(h / 2.0)
    } else {
        0.0
    };
    if r <= 0.25 {
        return Rect::from_xywh(x, y, w, h).map(PathBuilder::from_rect);
    }
    let k = r * 0.5522848;
    let mut builder = PathBuilder::new();
    builder.move_to(x + r, y);
    builder.line_to(x + w - r, y);
    builder.cubic_to(x + w - r + k, y, x + w, y + r - k, x + w, y + r);
    builder.line_to(x + w, y + h - r);
    builder.cubic_to(x + w, y + h - r + k, x + w - r + k, y + h, x + w - r, y + h);
    builder.line_to(x + r, y + h);
    builder.cubic_to(x + r - k, y + h, x, y + h - r + k, x, y + h - r);
    builder.line_to(x, y + r);
    builder.cubic_to(x, y + r - k, x + r - k, y, x + r, y);
    builder.close();
    builder.finish()
}

fn shape_path(kind: ShapeKind, x: f32, y: f32, w: f32, h: f32, radius: f32) -> Option<Path> {
    match kind {
        ShapeKind::Rect => rounded_rect_path(x, y, w, h, radius),
        ShapeKind::Circle => {
            let rect = Rect::from_xywh(x, y, w, h)?;
            PathBuilder::from_oval(rect)
        }
    }
}

fn fill_rounded_rect(
    pixmap: &mut Pixmap,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    radius: f32,
    color: Color,
) {
    if let Some(path) = rounded_rect_path(x, y, w, h, radius) {
        let paint = Paint {
            shader: Color::from_rgba(color.red(), color.green(), color.blue(), color.alpha())
                .map(tiny_skia::Shader::SolidColor)
                .unwrap_or_else(|| tiny_skia::Shader::SolidColor(Color::TRANSPARENT)),
            anti_alias: true,
            ..Paint::default()
        };
        pixmap.fill_path(
            &path,
            &paint,
            FillRule::Winding,
            Transform::identity(),
            None,
        );
    }
}

#[allow(clippy::too_many_arguments)]
fn shape_paint(
    fill: &str,
    fill_type: FillType,
    gradient_from: Option<&str>,
    gradient_to: Option<&str>,
    gradient_angle: Option<f32>,
    fill_opacity: f32,
    layer_opacity: f32,
    fx: f32,
    fy: f32,
    fw: f32,
    fh: f32,
    warnings: &mut Vec<RenderWarning>,
    element_id: Option<&str>,
) -> Option<Paint<'static>> {
    let alpha = fill_opacity.clamp(0.0, 1.0) * layer_opacity.clamp(0.0, 1.0);
    let fallback = Color::from_rgba8(255, 255, 255, 255);
    let base = parse_color_or_warn(fill, fallback, warnings, element_id, "shape fill");
    let shader = match fill_type {
        FillType::Solid => tiny_skia::Shader::SolidColor(with_alpha(base, alpha)),
        FillType::Linear => {
            let from_raw = gradient_from.unwrap_or(fill);
            let to_raw = gradient_to.unwrap_or(fill);
            let from = with_alpha(
                parse_color_or_warn(from_raw, base, warnings, element_id, "gradient stop"),
                alpha,
            );
            let to = with_alpha(
                parse_color_or_warn(to_raw, base, warnings, element_id, "gradient stop"),
                alpha,
            );
            let angle = gradient_angle.unwrap_or(90.0).to_radians();
            let cx = fx + fw / 2.0;
            let cy = fy + fh / 2.0;
            let half = fw.max(fh) / 2.0;
            let dx = angle.cos() * half;
            let dy = angle.sin() * half;
            let stops = vec![GradientStop::new(0.0, from), GradientStop::new(1.0, to)];
            LinearGradient::new(
                Point::from_xy(cx - dx, cy - dy),
                Point::from_xy(cx + dx, cy + dy),
                stops,
                SpreadMode::Pad,
                Transform::identity(),
            )
            .unwrap_or_else(|| tiny_skia::Shader::SolidColor(with_alpha(base, alpha)))
        }
        FillType::Radial => {
            let from_raw = gradient_from.unwrap_or(fill);
            let to_raw = gradient_to.unwrap_or(fill);
            let from = with_alpha(
                parse_color_or_warn(from_raw, base, warnings, element_id, "gradient stop"),
                alpha,
            );
            let to = with_alpha(
                parse_color_or_warn(to_raw, base, warnings, element_id, "gradient stop"),
                alpha,
            );
            let cx = fx + fw / 2.0;
            let cy = fy + fh / 2.0;
            let radius = fw.max(fh) / 2.0;
            let stops = vec![GradientStop::new(0.0, from), GradientStop::new(1.0, to)];
            RadialGradient::new(
                Point::from_xy(cx, cy),
                0.0,
                Point::from_xy(cx, cy),
                radius,
                stops,
                SpreadMode::Pad,
                Transform::identity(),
            )
            .unwrap_or_else(|| tiny_skia::Shader::SolidColor(with_alpha(base, alpha)))
        }
    };
    Some(Paint {
        shader,
        anti_alias: true,
        ..Paint::default()
    })
}

#[allow(clippy::too_many_arguments)]
fn draw_image_into(
    pixmap: &mut Pixmap,
    image: &Pixmap,
    layer: &LayerPlan,
    fit: Fit,
    fx: f32,
    fy: f32,
    fw: f32,
    fh: f32,
    radius_px: f32,
    opacity: f32,
    alpha_scale: f32,
    transform: Transform,
    mirror_horizontal: bool,
) {
    let source_w = image.width() as f32;
    let source_h = image.height() as f32;
    if source_w <= 0.0 || source_h <= 0.0 {
        return;
    }
    let crop = layer.crop.as_ref().map(|crop| crop.fractions());
    let left = crop.as_ref().map(|c| c.left.clamp(0.0, 0.9)).unwrap_or(0.0);
    let top = crop.as_ref().map(|c| c.top.clamp(0.0, 0.9)).unwrap_or(0.0);
    let right = crop
        .as_ref()
        .map(|c| c.right.clamp(0.0, 0.9 - left))
        .unwrap_or(0.0);
    let bottom = crop
        .as_ref()
        .map(|c| c.bottom.clamp(0.0, 0.9 - top))
        .unwrap_or(0.0);
    let sx_src = source_w * left;
    let sy_src = source_h * top;
    let sw_src = (source_w * (1.0 - left - right)).max(1.0);
    let sh_src = (source_h * (1.0 - top - bottom)).max(1.0);
    let scale = match fit {
        Fit::Cover => (fw / sw_src).max(fh / sh_src),
        Fit::Contain => (fw / sw_src).min(fh / sh_src),
    };
    if !scale.is_finite() || scale <= 0.0 {
        return;
    }
    let dw = sw_src * scale;
    let dh = sh_src * scale;
    let dx = fx + (fw - dw) / 2.0;
    let dy = fy + (fh - dh) / 2.0;
    let scale_x = dw / sw_src;
    let scale_y = dh / sh_src;
    let pattern_transform = if layer.flip_vertical || mirror_horizontal {
        let sx_map = if mirror_horizontal { -scale_x } else { scale_x };
        let sy_map = if layer.flip_vertical {
            -scale_y
        } else {
            scale_y
        };
        let tx = if mirror_horizontal {
            dx + dw + sx_src * scale_x
        } else {
            dx - sx_src * scale_x
        };
        let ty = if layer.flip_vertical {
            dy + dh + sy_src * scale_y
        } else {
            dy - sy_src * scale_y
        };
        Transform::from_row(sx_map, 0.0, 0.0, sy_map, tx, ty)
    } else {
        Transform::from_translate(dx, dy)
            .pre_scale(scale_x, scale_y)
            .pre_translate(-sx_src, -sy_src)
    };
    let shader = Pattern::new(
        image.as_ref(),
        SpreadMode::Pad,
        FilterQuality::Bilinear,
        opacity.clamp(0.0, 1.0) * alpha_scale.clamp(0.0, 1.0),
        pattern_transform,
    );
    let paint = Paint {
        shader,
        anti_alias: true,
        ..Paint::default()
    };
    if let Some(path) = rounded_rect_path(fx, fy, fw, fh, radius_px) {
        pixmap.fill_path(&path, &paint, FillRule::Winding, transform, None);
    }
}

fn clip_pixmap_rounded(pixmap: &mut Pixmap, radius: f32) {
    if radius <= 0.25 || !radius.is_finite() {
        return;
    }
    let w = pixmap.width();
    let h = pixmap.height();
    let Some(mut mask) = Mask::new(w, h) else {
        return;
    };
    let Some(path) = rounded_rect_path(0.0, 0.0, w as f32, h as f32, radius) else {
        return;
    };
    mask.fill_path(&path, FillRule::Winding, true, Transform::identity());
    let mask_data = mask.data();
    for (index, px) in pixmap.data_mut().chunks_exact_mut(4).enumerate() {
        let m = mask_data[index] as u32;
        if m != 255 {
            px[0] = (px[0] as u32 * m / 255) as u8;
            px[1] = (px[1] as u32 * m / 255) as u8;
            px[2] = (px[2] as u32 * m / 255) as u8;
            px[3] = (px[3] as u32 * m / 255) as u8;
        }
    }
}

fn box_blur(pixmap: &mut Pixmap, radius: f32) {
    let r = radius.round().clamp(1.0, 80.0) as i32;
    if r <= 0 {
        return;
    }
    let w = pixmap.width() as usize;
    let h = pixmap.height() as usize;
    if w == 0 || h == 0 {
        return;
    }
    let data = pixmap.data_mut();
    let mut temp = vec![0u8; data.len()];
    for _ in 0..2 {
        horizontal_box_blur(data, &mut temp, w, h, r as usize);
        vertical_box_blur(&temp, data, w, h, r as usize);
    }
}

/// Reciprocal multiplier for dividing by `window` with a 16-bit fixed-point
/// shift. Window sums never exceed `255 * window`, so the product fits `u32`.
fn blur_reciprocal(window: usize) -> u32 {
    ((1u32 << 16) + window as u32 - 1) / window as u32
}

#[inline(always)]
fn blurred_channel(sum: u32, reciprocal: u32) -> u8 {
    ((sum.saturating_mul(reciprocal)) >> 16).min(255) as u8
}

fn horizontal_box_blur(src: &[u8], dst: &mut [u8], w: usize, h: usize, r: usize) {
    if w == 0 || h == 0 {
        return;
    }
    let window = 2 * r + 1;
    let reciprocal = blur_reciprocal(window);
    let ri = r as isize;
    let last = w as isize - 1;
    for y in 0..h {
        let row = y * w * 4;
        let mut s0 = 0u32;
        let mut s1 = 0u32;
        let mut s2 = 0u32;
        let mut s3 = 0u32;
        for offset in -ri..=ri {
            let x = offset.clamp(0, last) as usize;
            let i = row + x * 4;
            s0 += src[i] as u32;
            s1 += src[i + 1] as u32;
            s2 += src[i + 2] as u32;
            s3 += src[i + 3] as u32;
        }
        for x in 0..w {
            let o = row + x * 4;
            dst[o] = blurred_channel(s0, reciprocal);
            dst[o + 1] = blurred_channel(s1, reciprocal);
            dst[o + 2] = blurred_channel(s2, reciprocal);
            dst[o + 3] = blurred_channel(s3, reciprocal);
            let remove = row + ((x as isize - ri).clamp(0, last) as usize) * 4;
            let add = row + ((x as isize + ri + 1).clamp(0, last) as usize) * 4;
            s0 = s0 - src[remove] as u32 + src[add] as u32;
            s1 = s1 - src[remove + 1] as u32 + src[add + 1] as u32;
            s2 = s2 - src[remove + 2] as u32 + src[add + 2] as u32;
            s3 = s3 - src[remove + 3] as u32 + src[add + 3] as u32;
        }
    }
}

fn vertical_box_blur(src: &[u8], dst: &mut [u8], w: usize, h: usize, r: usize) {
    if w == 0 || h == 0 {
        return;
    }
    let window = 2 * r + 1;
    let reciprocal = blur_reciprocal(window);
    let ri = r as isize;
    let last = h as isize - 1;
    let mut sums = vec![0u32; w * 4];
    for offset in -ri..=ri {
        let y = offset.clamp(0, last) as usize;
        let row = y * w * 4;
        for (sum, &value) in sums.iter_mut().zip(&src[row..row + w * 4]) {
            *sum += value as u32;
        }
    }
    for y in 0..h {
        let out_row = y * w * 4;
        for x in 0..w {
            let o = x * 4;
            dst[out_row + o] = blurred_channel(sums[o], reciprocal);
            dst[out_row + o + 1] = blurred_channel(sums[o + 1], reciprocal);
            dst[out_row + o + 2] = blurred_channel(sums[o + 2], reciprocal);
            dst[out_row + o + 3] = blurred_channel(sums[o + 3], reciprocal);
        }
        let remove_row = ((y as isize - ri).clamp(0, last) as usize) * w * 4;
        let add_row = ((y as isize + ri + 1).clamp(0, last) as usize) * w * 4;
        for x in 0..w * 4 {
            sums[x] = sums[x] - src[remove_row + x] as u32 + src[add_row + x] as u32;
        }
    }
}

struct TextBlock<'a> {
    text: &'a str,
    font_family: &'a str,
    font_size_px: f32,
    weight: Weight,
    italic: bool,
    color: Color,
    align: TextAlign,
    vertical: VerticalAlign,
    line_height: f32,
    letter_spacing_em: f32,
    shadow: bool,
    shadow_offset: f32,
    padding_x: f32,
    padding_y: f32,
    inner_width: f32,
    inner_height: f32,
    fit_shrink: bool,
    min_font_px: f32,
}

fn render_text_block(
    font_system: &mut FontSystem,
    swash: &mut SwashCache,
    pixmap: &mut Pixmap,
    block: &TextBlock<'_>,
) {
    if block.text.is_empty() {
        return;
    }
    let family = if block.font_family.trim().is_empty() {
        Family::SansSerif
    } else {
        Family::Name(block.font_family.trim())
    };
    let style = if block.italic {
        CosmicStyle::Italic
    } else {
        CosmicStyle::Normal
    };
    let align = match block.align {
        TextAlign::Left => CosmicAlign::Left,
        TextAlign::Center => CosmicAlign::Center,
        TextAlign::Right => CosmicAlign::Right,
    };
    let attrs = Attrs::new()
        .family(family)
        .weight(block.weight)
        .style(style)
        .letter_spacing(block.letter_spacing_em);

    let mut font_px = block.font_size_px.max(1.0);
    let width = block.inner_width.max(1.0);
    let height = block.inner_height.max(1.0);
    let mut buffer: Option<Buffer> = None;
    let mut total_height = 0.0f32;
    for attempt in 0..24 {
        let line_px = (font_px * block.line_height).max(1.0);
        let metrics = Metrics::new(font_px, line_px);
        let mut candidate = Buffer::new_empty(metrics);
        candidate.set_size(Some(width), None);
        candidate.set_text(block.text, &attrs, Shaping::Advanced, Some(align));
        candidate.shape_until_scroll(font_system, false);
        let mut measured = 0.0f32;
        for run in candidate.layout_runs() {
            measured = measured.max(run.line_top + run.line_height);
        }
        total_height = if measured > 0.0 { measured } else { line_px };
        let fits = total_height <= height + 0.5 || !block.fit_shrink;
        buffer = Some(candidate);
        if fits || font_px <= block.min_font_px || attempt == 23 {
            break;
        }
        let step = (font_px * 0.06).max(2.0).round();
        font_px = (font_px - step).max(block.min_font_px);
    }
    let Some(buffer) = buffer else {
        return;
    };
    let y_offset = match block.vertical {
        VerticalAlign::Top => block.padding_y,
        VerticalAlign::Middle => block.padding_y + (height - total_height) / 2.0,
        VerticalAlign::Bottom => block.padding_y + (height - total_height).max(0.0),
    };
    let x_offset = block.padding_x;

    if block.shadow {
        let mut shadow = match Pixmap::new(pixmap.width(), pixmap.height()) {
            Some(pixmap) => pixmap,
            None => return,
        };
        let shadow_color = Color::from_rgba8(0, 0, 0, 255);
        rasterize_buffer(
            &buffer,
            font_system,
            swash,
            &mut shadow,
            shadow_color,
            0.55,
            x_offset,
            y_offset + block.shadow_offset,
        );
        box_blur(&mut shadow, (block.shadow_offset * 0.75).clamp(1.0, 12.0));
        let paint = PixmapPaint {
            opacity: 1.0,
            quality: FilterQuality::Nearest,
            ..PixmapPaint::default()
        };
        pixmap.draw_pixmap(0, 0, shadow.as_ref(), &paint, Transform::identity(), None);
    }
    rasterize_buffer(
        &buffer,
        font_system,
        swash,
        pixmap,
        block.color,
        1.0,
        x_offset,
        y_offset,
    );
}

fn rasterize_buffer(
    buffer: &Buffer,
    font_system: &mut FontSystem,
    swash: &mut SwashCache,
    target: &mut Pixmap,
    color: Color,
    alpha_scale: f32,
    x_offset: f32,
    y_offset: f32,
) {
    let r = (color.red().clamp(0.0, 1.0) * 255.0).round() as u8;
    let g = (color.green().clamp(0.0, 1.0) * 255.0).round() as u8;
    let b = (color.blue().clamp(0.0, 1.0) * 255.0).round() as u8;
    let base_alpha = (color.alpha().clamp(0.0, 1.0) * alpha_scale.clamp(0.0, 1.0)).clamp(0.0, 1.0);
    let w = target.width() as i32;
    let h = target.height() as i32;
    let data = target.data_mut();
    for run in buffer.layout_runs() {
        for glyph in run.glyphs {
            let physical = glyph.physical((x_offset, y_offset + run.line_y), 1.0);
            let Some(image) = swash.get_image(font_system, physical.cache_key) else {
                continue;
            };
            let gx = physical.x + image.placement.left;
            let gy = physical.y - image.placement.top;
            match image.content {
                SwashContent::Mask => {
                    let mut i = 0usize;
                    for off_y in 0..image.placement.height as i32 {
                        for off_x in 0..image.placement.width as i32 {
                            let coverage = image.data[i] as f32 / 255.0 * base_alpha;
                            i += 1;
                            if coverage <= 0.0 {
                                continue;
                            }
                            let a = (coverage * 255.0).round() as u8;
                            blend_premultiplied_pixel(
                                data,
                                w,
                                h,
                                gx + off_x,
                                gy + off_y,
                                r,
                                g,
                                b,
                                a,
                            );
                        }
                    }
                }
                SwashContent::Color => {
                    let mut i = 0usize;
                    for off_y in 0..image.placement.height as i32 {
                        for off_x in 0..image.placement.width as i32 {
                            let sr = image.data[i];
                            let sg = image.data[i + 1];
                            let sb = image.data[i + 2];
                            let sa = image.data[i + 3] as f32 / 255.0 * base_alpha;
                            i += 4;
                            if sa <= 0.0 {
                                continue;
                            }
                            let a = (sa * 255.0).round() as u8;
                            blend_premultiplied_pixel(
                                data,
                                w,
                                h,
                                gx + off_x,
                                gy + off_y,
                                sr,
                                sg,
                                sb,
                                a,
                            );
                        }
                    }
                }
                SwashContent::SubpixelMask => {}
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn blend_premultiplied_pixel(
    data: &mut [u8],
    w: i32,
    h: i32,
    x: i32,
    y: i32,
    r: u8,
    g: u8,
    b: u8,
    a: u8,
) {
    if x < 0 || y < 0 || x >= w || y >= h || a == 0 {
        return;
    }
    let index = ((y as usize * w as usize) + x as usize) * 4;
    if a == 255 {
        data[index] = r;
        data[index + 1] = g;
        data[index + 2] = b;
        data[index + 3] = 255;
        return;
    }
    let src_a = a as u32;
    let inv = 255 - src_a;
    let sr = r as u32 * src_a / 255;
    let sg = g as u32 * src_a / 255;
    let sb = b as u32 * src_a / 255;
    data[index] = (sr + data[index] as u32 * inv / 255).min(255) as u8;
    data[index + 1] = (sg + data[index + 1] as u32 * inv / 255).min(255) as u8;
    data[index + 2] = (sb + data[index + 2] as u32 * inv / 255).min(255) as u8;
    data[index + 3] = (src_a + data[index + 3] as u32 * inv / 255).min(255) as u8;
}

fn placeholder_pixmap(
    font_system: &mut FontSystem,
    swash: &mut SwashCache,
    w: u32,
    h: u32,
    radius: f32,
    label: &str,
    scale: f32,
) -> Pixmap {
    let mut pixmap = match Pixmap::new(w, h) {
        Some(pixmap) => pixmap,
        None => return empty_pixmap(),
    };
    let radius = radius.max(0.0).min(w as f32 / 2.0).min(h as f32 / 2.0);
    fill_rounded_rect(
        &mut pixmap,
        0.0,
        0.0,
        w as f32,
        h as f32,
        radius,
        Color::from_rgba8(22, 22, 26, 255),
    );
    // Subtle inner border so placeholders read as explicit non-content.
    let border_color = Color::from_rgba8(58, 58, 68, 200);
    if let (Some(outer), Some(inner)) = (
        rounded_rect_path(0.5, 0.5, w as f32 - 1.0, h as f32 - 1.0, radius),
        rounded_rect_path(1.5, 1.5, w as f32 - 3.0, h as f32 - 3.0, radius),
    ) {
        let _ = inner;
        let paint = Paint {
            shader: tiny_skia::Shader::SolidColor(border_color),
            anti_alias: true,
            ..Paint::default()
        };
        let mut stroke = tiny_skia::Stroke::default();
        stroke.width = 1.0;
        pixmap.stroke_path(&outer, &paint, &stroke, Transform::identity(), None);
    }
    let font_px = (h as f32 * 0.075)
        .max(11.0 * scale)
        .min(48.0 * scale.max(0.5));
    let block = TextBlock {
        text: label,
        font_family: "Inter",
        font_size_px: font_px,
        weight: Weight(500),
        italic: false,
        color: Color::from_rgba8(212, 212, 216, 235),
        align: TextAlign::Center,
        vertical: VerticalAlign::Middle,
        line_height: 1.25,
        letter_spacing_em: 0.0,
        shadow: false,
        shadow_offset: 0.0,
        padding_x: (w as f32 * 0.06).max(6.0),
        padding_y: (h as f32 * 0.06).max(6.0),
        inner_width: (w as f32 * 0.88).max(1.0),
        inner_height: (h as f32 * 0.88).max(1.0),
        fit_shrink: true,
        min_font_px: 8.0,
    };
    render_text_block(font_system, swash, &mut pixmap, &block);
    clip_pixmap_rounded(&mut pixmap, radius);
    pixmap
}

// ---------------------------------------------------------------------------
// Nested cache helpers
// ---------------------------------------------------------------------------

fn layers_are_static(layers: &[LayerPlan]) -> bool {
    layers.iter().all(|layer| {
        let identity_transform = layer.transform.translate_x.abs() < 1e-4
            && layer.transform.translate_y.abs() < 1e-4
            && (layer.transform.scale - 1.0).abs() < 1e-4
            && layer.transform.rotate.abs() < 1e-4;
        let base_opacity = layer.frame.effective_opacity();
        let opacity_matches = (layer.opacity - base_opacity).abs() < 1e-4;
        identity_transform && opacity_matches && layers_are_static(layer.content.children())
    })
}

// ---------------------------------------------------------------------------
// Image source decoding
// ---------------------------------------------------------------------------

fn decode_image_source(src: &str) -> Result<Vec<u8>, String> {
    if let Some(rest) = src.strip_prefix("data:") {
        let Some((meta, payload)) = rest.split_once(',') else {
            return Err("Malformed data URI image source.".into());
        };
        if meta.to_ascii_lowercase().contains(";base64") {
            let cleaned: String = payload.chars().filter(|c| !c.is_whitespace()).collect();
            return base64::engine::general_purpose::STANDARD
                .decode(cleaned.as_bytes())
                .map_err(|error| format!("Invalid base64 image data: {error}"));
        }
        return Ok(percent_decode(payload));
    }
    let lower = src.to_ascii_lowercase();
    if lower.starts_with("http://") || lower.starts_with("https://") {
        return Err(format!(
            "Remote image '{src}' is not fetched by the native renderer."
        ));
    }
    let path = src.strip_prefix("file://").unwrap_or(src);
    std::fs::read(path).map_err(|error| format!("Image source '{src}' could not be read: {error}"))
}

fn percent_decode(input: &str) -> Vec<u8> {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            let hi = (bytes[i + 1] as char).to_digit(16);
            let lo = (bytes[i + 2] as char).to_digit(16);
            if let (Some(hi), Some(lo)) = (hi, lo) {
                out.push(((hi << 4) | lo) as u8);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::compositor::{
        CompositionOptions, CompositionPlan, RenderRequest, SurfaceKind, TransitionOverlay,
    };
    use crate::scene::model::{
        BackgroundKind as ModelBackgroundKind, SceneBackground, SceneCanvas, SceneDocument,
        SceneElement, TransitionKind, create_image_element, create_scene, create_shape_element,
        create_text_element,
    };

    fn simple_scene(id: &str) -> SceneDocument {
        let mut scene = create_scene("Software test");
        scene.id = id.into();
        scene.canvas = SceneCanvas {
            width: 320.0,
            height: 180.0,
            background: SceneBackground {
                kind: ModelBackgroundKind::Solid,
                color: Some("#224466".into()),
                ..SceneBackground::default()
            },
        };
        let text = create_text_element(|element| {
            element.content = "Hello".into();
            element.font_size = 36.0;
            element.color = "#ffffff".into();
            element.base.frame = tiny_frame(20.0, 40.0, 280.0, 100.0);
        });
        scene.elements.push(SceneElement::Text(text));
        scene
    }

    fn tiny_frame(x: f32, y: f32, w: f32, h: f32) -> crate::scene::model::SceneFrame {
        crate::scene::model::SceneFrame::new(x, y, w, h)
    }

    fn request_for(
        scene: &SceneDocument,
        library: &[SceneDocument],
        width: u32,
        height: u32,
        time_ms: f32,
        generation: u64,
    ) -> RenderRequest {
        let options = CompositionOptions {
            time_ms,
            width,
            height,
            ..CompositionOptions::default()
        };
        let plan = CompositionPlan::build(scene, library, &options);
        RenderRequest {
            surface: SurfaceKind::Preview,
            scene_id: scene.id.clone(),
            plan,
            from_plan: None,
            transition: None,
            time_ms,
            generation,
        }
    }

    #[test]
    fn renders_real_pixels_with_expected_dimensions_and_format() {
        let mut backend = SoftwareBackend::new();
        let scene = simple_scene("scene-1");
        let request = request_for(&scene, std::slice::from_ref(&scene), 160, 90, 0.0, 1);
        let frame = backend.compose(request).unwrap();
        let (width, height, bytes) = frame.rgba().unwrap();
        assert_eq!((width, height), (160, 90));
        assert_eq!(bytes.len(), 160 * 90 * 4);
        assert_eq!(frame.pixel_format, PixelFormat::Rgba8Srgb);
        assert!(!frame.is_black());
        // Background pixel is the configured #224466 colour.
        let idx = (10 * 160 + 10) * 4;
        assert_eq!(&bytes[idx..idx + 3], &[0x22, 0x44, 0x66]);
        assert_eq!(bytes[idx + 3], 255);
        let diag = backend.diagnostics();
        assert_eq!(diag.frames_rendered, 1);
        assert_eq!(diag.last_width, 160);
        assert_eq!(diag.last_height, 90);
    }

    #[test]
    fn rejects_invalid_output_dimensions_without_panicking() {
        let mut backend = SoftwareBackend::new();
        let scene = simple_scene("scene-1");
        let mut request = request_for(&scene, std::slice::from_ref(&scene), 160, 90, 0.0, 1);
        request.plan.output_width = 0;
        assert!(matches!(
            backend.compose(request),
            Err(CompositorError::Backend(_))
        ));
        assert_eq!(backend.diagnostics().frames_failed, 1);
    }

    #[test]
    fn renders_shapes_and_cycles_are_reported_not_fatal() {
        let mut backend = SoftwareBackend::new();
        let mut scene = simple_scene("scene-a");
        let shape = create_shape_element(|shape| {
            shape.kind = crate::scene::model::ShapeKind::Rect;
            shape.fill = "#ff0000".into();
            shape.radius = 0.0;
            shape.base.frame = tiny_frame(0.0, 0.0, 100.0, 60.0);
        });
        scene.elements.push(SceneElement::Shape(shape));
        // Nested scene pointing back at itself.
        let nested = SceneElement::Scene(crate::scene::model::create_scene_source_element(
            |element| {
                element.scene_id = "scene-a".into();
                element.base.frame = tiny_frame(200.0, 0.0, 100.0, 100.0);
            },
        ));
        scene.elements.push(nested);
        let request = request_for(&scene, std::slice::from_ref(&scene), 320, 180, 0.0, 1);
        let frame = backend.compose(request).unwrap();
        assert!(
            frame
                .warnings
                .iter()
                .any(|warning| warning.kind == RenderWarningKind::CircularSceneGraph)
        );
        let bytes = frame.rgba().unwrap().2;
        let idx = (10 * 320 + 10) * 4;
        assert_eq!(&bytes[idx..idx + 3], &[0xff, 0x00, 0x00]);
        assert_eq!(idx % 4, 0);
        let _ = create_image_element(|_| {});
    }

    #[test]
    fn embedded_png_image_is_decoded_and_cached() {
        // Encode a real 2x2 red PNG with the image crate rather than relying on
        // a hand-written byte literal.
        let mut rgba = image::RgbaImage::new(2, 2);
        for px in rgba.pixels_mut() {
            *px = image::Rgba([255, 0, 0, 255]);
        }
        let mut png_bytes = Vec::new();
        image::DynamicImage::ImageRgba8(rgba)
            .write_to(
                &mut std::io::Cursor::new(&mut png_bytes),
                image::ImageFormat::Png,
            )
            .unwrap();
        let src = format!(
            "data:image/png;base64,{}",
            base64::engine::general_purpose::STANDARD.encode(&png_bytes)
        );
        let mut scene = simple_scene("scene-img");
        let image = create_image_element(|image| {
            image.src = src.clone();
            image.fit = Fit::Cover;
            image.radius = 0.0;
            image.base.frame = tiny_frame(0.0, 0.0, 320.0, 180.0);
        });
        scene.elements.push(SceneElement::Image(image));
        let mut backend = SoftwareBackend::new();
        for generation in 1..=2 {
            let request = request_for(
                &scene,
                std::slice::from_ref(&scene),
                64,
                36,
                0.0,
                generation,
            );
            let frame = backend.compose(request).unwrap();
            let bytes = frame.rgba().unwrap().2;
            assert_eq!(&bytes[0..3], &[255, 0, 0]);
        }
        let snapshot = backend.source_snapshot();
        assert_eq!(snapshot.image_cache_misses, 1);
        assert_eq!(snapshot.image_cache_hits, 1);
        assert_eq!(snapshot.cached_images, 1);
    }

    #[test]
    fn transitions_blend_two_plans_without_black_gaps() {
        let mut backend = SoftwareBackend::new();
        let mut a = simple_scene("scene-a");
        a.canvas.background.color = Some("#ff0000".into());
        let mut b = simple_scene("scene-b");
        b.canvas.background.color = Some("#0000ff".into());
        let library = vec![a.clone(), b.clone()];
        let options = CompositionOptions {
            time_ms: 100.0,
            width: 64,
            height: 36,
            ..CompositionOptions::default()
        };
        let mut request = request_for(&b, &library, 64, 36, 100.0, 4);
        request.surface = SurfaceKind::Programme;
        request.from_plan = Some(CompositionPlan::build(&a, &library, &options));
        request.transition = Some(TransitionOverlay {
            kind: TransitionKind::Dissolve,
            progress: 0.5,
            duration_ms: 400,
            from_scene_id: "scene-a".into(),
            to_scene_id: "scene-b".into(),
        });
        let frame = backend.compose(request).unwrap();
        let bytes = frame.rgba().unwrap().2;
        assert!(
            bytes[0] > 80 && bytes[2] > 80,
            "dissolve midpoint blends both scenes"
        );
        assert_eq!(bytes[3], 255);
    }

    #[test]
    fn source_lifecycle_releases_and_shares_keys() {
        let mut backend = SoftwareBackend::new();
        let mut a = simple_scene("scene-a");
        a.elements.push(SceneElement::Camera(
            crate::scene::model::create_camera_element(|camera| {
                camera.device_id = "cam-1".into();
                camera.base.frame = tiny_frame(0.0, 0.0, 100.0, 80.0);
            }),
        ));
        let mut b = simple_scene("scene-b");
        b.elements.push(SceneElement::Camera(
            crate::scene::model::create_camera_element(|camera| {
                camera.device_id = "cam-1".into();
                camera.base.frame = tiny_frame(0.0, 0.0, 100.0, 80.0);
            }),
        ));
        let library = vec![a.clone(), b.clone()];

        let mut preview = request_for(&a, &library, 64, 36, 0.0, 1);
        preview.surface = SurfaceKind::Preview;
        backend.compose(preview).unwrap();
        let mut programme = request_for(&b, &library, 64, 36, 0.0, 1);
        programme.surface = SurfaceKind::Programme;
        backend.compose(programme).unwrap();
        let snapshot = backend.source_snapshot();
        assert_eq!(
            snapshot.active_source_keys,
            vec!["camera:cam-1".to_string()]
        );
        assert_eq!(snapshot.acquired_count, 1, "shared source acquired once");
        assert!(snapshot.reused_count >= 1);
        assert_eq!(
            snapshot.failed_acquires, 0,
            "camera sources are supported in Phase 3 (capture availability is reported by the media engine)"
        );

        // Switch Programme to a scene without the camera; Preview still holds it.
        let plain = simple_scene("scene-plain");
        let request = request_for(&plain, &library, 64, 36, 0.0, 2);
        let mut programme = request;
        programme.surface = SurfaceKind::Programme;
        backend.compose(programme).unwrap();
        assert_eq!(backend.source_snapshot().active_source_keys.len(), 1);

        // Drop preview reference; the source is released.
        let mut empty = simple_scene("scene-empty");
        empty.elements.clear();
        let request = request_for(&empty, &library, 64, 36, 0.0, 3);
        let mut preview = request;
        preview.surface = SurfaceKind::Preview;
        backend.compose(preview).unwrap();
        let snapshot = backend.source_snapshot();
        assert!(snapshot.active_source_keys.is_empty());
        assert!(snapshot.acquired_keys.is_empty());
        assert_eq!(snapshot.released_count, 1);
    }
}
