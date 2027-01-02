//! Native presentation rendering pipeline.
//!
//! The pipeline composes slide backgrounds, formatted text, images and video
//! reference placeholders entirely in process using `tiny-skia` rasterization
//! and `ab_glyph` glyph outlines. It never creates a browser view, loads HTML
//! or delegates text layout to the operating system. Output frames are
//! straight-alpha RGBA buffers with explicit resolution and aspect-ratio
//! configuration, suitable for native output windows or PNG snapshots.

mod fonts;

use std::collections::HashMap;
use std::f32::consts::PI;
use std::sync::Arc;

use ab_glyph::{Font, PxScale, ScaleFont};
use content::{
    AspectRatio, Background, BorderStyle, Color, ElementKind, HorizontalAlign, ImageFit,
    MediaAssetKind, MediaBackground, OutputContent, OutputPlan, OutputResolution, Presentation,
    PresentationSlide, ShapeElement, ShapeKind, TextElement, TextStyle, Theme, Transition,
    TransitionKind, VerticalAlign, resolve_effective_background, theme_background_blur,
};
use content::slide_settings::TextTransform;
use fonts::Fonts;
use image::RgbaImage;
use thiserror::Error;
use tiny_skia::{
    FillRule, IntSize, LinearGradient, LineCap, LineJoin, Mask, MaskType, Paint, Path, PathBuilder,
    Pixmap, PixmapPaint, Point, Rect, SpreadMode, Stroke, StrokeDash, Transform,
};

pub use fonts::Fonts as FontBook;

/// Rendering failure.
#[derive(Debug, Error, Clone, PartialEq, Eq)]
pub enum RenderError {
    /// A render configuration, geometry or style value is invalid.
    #[error("invalid render input: {0}")]
    Invalid(String),
    /// The requested font could not be loaded.
    #[error("font error: {0}")]
    Font(String),
    /// An image file could not be read or decoded.
    #[error("image error: {0}")]
    Image(String),
    /// Output could not be written.
    #[error("output error: {0}")]
    Output(String),
}

/// Borrowed RGBA video frame supplied to a slide render for video backgrounds.
#[derive(Clone, Copy, Debug)]
pub struct VideoFrameView<'a> {
    /// Frame width in pixels.
    pub width: u32,
    /// Frame height in pixels.
    pub height: u32,
    /// Straight-alpha RGBA8 pixels.
    pub rgba: &'a [u8],
}

impl VideoFrameView<'_> {
    fn is_valid(self) -> bool {
        self.width > 0
            && self.height > 0
            && self.rgba.len() == self.width as usize * self.height as usize * 4
    }
}

/// Optional media layers and decoded video frame for one slide render.
#[derive(Clone, Copy, Debug, Default)]
pub struct RenderContext<'a> {
    /// Item-level background layer behind this slide.
    pub item_background: Option<&'a MediaBackground>,
    /// Service-wide background layer behind this slide.
    pub global_background: Option<&'a MediaBackground>,
    /// Latest decoded frame when the effective background is a video.
    pub video_frame: Option<VideoFrameView<'a>>,
}

/// Resolution and aspect-ratio configuration for a rendered surface.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RenderConfig {
    /// Physical output resolution.
    pub resolution: OutputResolution,
    /// Aspect-ratio policy applied inside the physical surface.
    pub aspect_ratio: AspectRatio,
    /// Colour of letterbox bars around the slide.
    pub letterbox: Color,
}

impl Default for RenderConfig {
    fn default() -> Self {
        Self::full_hd()
    }
}

impl RenderConfig {
    /// 1920 × 1080 at 16:9 with black letterbox bars.
    #[must_use]
    pub const fn full_hd() -> Self {
        Self {
            resolution: OutputResolution::FULL_HD,
            aspect_ratio: AspectRatio::Ratio16x9,
            letterbox: Color::BLACK,
        }
    }

    /// 1280 × 720 at 16:9 with black letterbox bars.
    #[must_use]
    pub const fn hd() -> Self {
        Self {
            resolution: OutputResolution::HD,
            aspect_ratio: AspectRatio::Ratio16x9,
            letterbox: Color::BLACK,
        }
    }

    /// Build a configuration for an output plan's surface.
    #[must_use]
    pub fn from_surface(resolution: OutputResolution, aspect_ratio: AspectRatio) -> Self {
        Self {
            resolution,
            aspect_ratio,
            letterbox: Color::BLACK,
        }
    }

    /// Validate the resolution and aspect ratio.
    ///
    /// # Errors
    ///
    /// Returns [`RenderError::Invalid`] for an invalid configuration.
    pub fn validate(&self) -> Result<(), RenderError> {
        self.resolution
            .validate()
            .map_err(|error| RenderError::Invalid(error.to_string()))?;
        if let AspectRatio::Custom { width, height } = self.aspect_ratio
            && (width == 0 || height == 0)
        {
            return Err(RenderError::Invalid(
                "custom aspect ratio must be positive".to_owned(),
            ));
        }
        Ok(())
    }

    /// Physical output size.
    #[must_use]
    pub const fn surface_size(&self) -> (u32, u32) {
        (self.resolution.width, self.resolution.height)
    }

    /// PresentationSlide viewport within the physical surface.
    pub fn layout(&self) -> Result<SlideLayout, RenderError> {
        self.validate()?;
        let (width, height) = self.surface_size();
        let canvas = self.aspect_ratio.fit_into(width, height);
        // Slides are authored at 16:9. Preserve that ratio inside the configured
        // canvas and centre it; the area outside is letterboxed.
        let scale = (canvas.canvas_width as f32 / content::presentation::SLIDE_WIDTH)
            .min(canvas.canvas_height as f32 / content::presentation::SLIDE_HEIGHT);
        let viewport_width = (content::presentation::SLIDE_WIDTH * scale)
            .round()
            .max(1.0) as u32;
        let viewport_height = (content::presentation::SLIDE_HEIGHT * scale)
            .round()
            .max(1.0) as u32;
        let viewport_x = canvas.canvas_x + canvas.canvas_width.saturating_sub(viewport_width) / 2;
        let viewport_y = canvas.canvas_y + canvas.canvas_height.saturating_sub(viewport_height) / 2;
        Ok(SlideLayout {
            surface_width: width,
            surface_height: height,
            viewport_x,
            viewport_y,
            viewport_width: viewport_width.min(canvas.canvas_width.max(1)),
            viewport_height: viewport_height.min(canvas.canvas_height.max(1)),
        })
    }
}

/// Resolved geometry of a slide inside a physical surface.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SlideLayout {
    /// Full surface width.
    pub surface_width: u32,
    /// Full surface height.
    pub surface_height: u32,
    /// PresentationSlide viewport left offset.
    pub viewport_x: u32,
    /// PresentationSlide viewport top offset.
    pub viewport_y: u32,
    /// PresentationSlide viewport width.
    pub viewport_width: u32,
    /// PresentationSlide viewport height.
    pub viewport_height: u32,
}

/// A rendered frame in straight-alpha RGBA order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RenderFrame {
    /// Frame width.
    pub width: u32,
    /// Frame height.
    pub height: u32,
    /// Row-major RGBA pixels, four bytes per pixel.
    pub rgba: Vec<u8>,
}

impl RenderFrame {
    /// Build a transparent frame.
    #[must_use]
    pub fn transparent(width: u32, height: u32) -> Self {
        Self {
            width,
            height,
            rgba: vec![0; width as usize * height as usize * 4],
        }
    }

    /// Build a frame filled with an opaque colour.
    #[must_use]
    pub fn solid(width: u32, height: u32, color: Color) -> Self {
        let mut rgba = Vec::with_capacity(width as usize * height as usize * 4);
        for _ in 0..width as usize * height as usize {
            rgba.extend_from_slice(&[color.r, color.g, color.b, color.a]);
        }
        Self {
            width,
            height,
            rgba,
        }
    }

    /// Convert from a premultiplied tiny-skia pixmap into straight-alpha RGBA.
    fn from_premultiplied(pixmap: &Pixmap) -> Self {
        let width = pixmap.width();
        let height = pixmap.height();
        let mut rgba = Vec::with_capacity(pixmap.data().len());
        for pixel in pixmap.data().as_chunks::<4>().0 {
            let alpha = pixel[3];
            if alpha == 0 {
                rgba.extend_from_slice(&[0, 0, 0, 0]);
            } else if alpha == 255 {
                rgba.extend_from_slice(pixel);
            } else {
                let scale = 255.0 / f32::from(alpha);
                rgba.push((f32::from(pixel[0]) * scale).round().clamp(0.0, 255.0) as u8);
                rgba.push((f32::from(pixel[1]) * scale).round().clamp(0.0, 255.0) as u8);
                rgba.push((f32::from(pixel[2]) * scale).round().clamp(0.0, 255.0) as u8);
                rgba.push(alpha);
            }
        }
        Self {
            width,
            height,
            rgba,
        }
    }

    /// Width / height ratio.
    #[must_use]
    pub fn aspect_ratio(&self) -> f32 {
        self.width as f32 / self.height.max(1) as f32
    }

    /// Whether every pixel is fully transparent.
    #[must_use]
    pub fn is_transparent(&self) -> bool {
        self.rgba
            .as_chunks::<4>()
            .0
            .iter()
            .all(|pixel| pixel[3] == 0)
    }

    /// Save this frame as an RGBA PNG.
    ///
    /// # Errors
    ///
    /// Returns [`RenderError::Output`] when the image cannot be encoded or
    /// written.
    pub fn save_png(&self, path: &std::path::Path) -> Result<(), RenderError> {
        let image =
            RgbaImage::from_raw(self.width, self.height, self.rgba.clone()).ok_or_else(|| {
                RenderError::Invalid("frame dimensions do not match pixel buffer".to_owned())
            })?;
        if let Some(parent) = path.parent()
            && !parent.as_os_str().is_empty()
        {
            std::fs::create_dir_all(parent)
                .map_err(|error| RenderError::Output(format!("{}: {error}", parent.display())))?;
        }
        image
            .save(path)
            .map_err(|error| RenderError::Output(format!("{}: {error}", path.display())))
    }
}

/// Shared per-render image cache.
#[derive(Default)]
struct ImageCache {
    images: HashMap<String, Arc<Pixmap>>,
}

impl ImageCache {
    fn load(&mut self, source: &str) -> Result<Arc<Pixmap>, RenderError> {
        if let Some(cached) = self.images.get(source) {
            return Ok(Arc::clone(cached));
        }
        let decoded = image::open(source)
            .map_err(|error| RenderError::Image(format!("{source}: {error}")))?
            .to_rgba8();
        let (width, height) = decoded.dimensions();
        let mut bytes = decoded.into_raw();
        // Convert straight RGBA to premultiplied pixels for tiny-skia.
        for pixel in bytes.as_chunks_mut::<4>().0 {
            let alpha = f32::from(pixel[3]) / 255.0;
            for channel in &mut pixel[..3] {
                *channel = (f32::from(*channel) * alpha).round().clamp(0.0, 255.0) as u8;
            }
        }
        let size = IntSize::from_wh(width, height)
            .ok_or_else(|| RenderError::Image(format!("{source}: invalid image dimensions")))?;
        let pixmap = Pixmap::from_vec(bytes, size)
            .ok_or_else(|| RenderError::Image(format!("{source}: image is too large")))?;
        let pixmap = Arc::new(pixmap);
        self.images.insert(source.to_owned(), Arc::clone(&pixmap));
        Ok(pixmap)
    }
}

fn sk_color(color: Color) -> tiny_skia::Color {
    tiny_skia::Color::from_rgba8(color.r, color.g, color.b, color.a)
}

fn fill_solid(canvas: &mut Pixmap, color: Color) {
    canvas.fill(sk_color(color));
}

fn fill_rect_solid(
    canvas: &mut Pixmap,
    x: f32,
    y: f32,
    width: f32,
    height: f32,
    color: Color,
    opacity: f32,
) {
    if width <= 0.0 || height <= 0.0 || opacity <= 0.0 {
        return;
    }
    let Some(rect) = Rect::from_xywh(x, y, width, height) else {
        return;
    };
    let mut paint = Paint::default();
    paint.set_color(sk_color(color));
    paint.anti_alias = true;
    // A Paint's opacity is encoded in the shader colour; scale alpha instead.
    let alpha = (f32::from(color.a) * opacity.clamp(0.0, 1.0)).round() as u8;
    paint.set_color(tiny_skia::Color::from_rgba8(
        color.r, color.g, color.b, alpha,
    ));
    canvas.fill_rect(rect, &paint, Transform::identity(), None);
}

struct RenderedSlideBackground {
    is_media: bool,
    is_pure_media: bool,
}

fn draw_theme_fallback(
    canvas: &mut Pixmap,
    theme: &Theme,
    cache: &mut ImageCache,
) -> Result<bool, RenderError> {
    match &theme.background {
        Background::Theme => {
            fill_solid(canvas, Color::rgb(10, 10, 10));
            Ok(false)
        }
        other => draw_background(canvas, other, theme, cache),
    }
}

fn draw_rgba_frame(
    canvas: &mut Pixmap,
    frame: VideoFrameView<'_>,
    fit: ImageFit,
) -> Result<(), RenderError> {
    if !frame.is_valid() {
        return Err(RenderError::Invalid("video background frame is invalid".to_owned()));
    }
    let mut bytes = frame.rgba.to_vec();
    for pixel in bytes.as_chunks_mut::<4>().0 {
        let alpha = f32::from(pixel[3]) / 255.0;
        for channel in &mut pixel[..3] {
            *channel = (f32::from(*channel) * alpha).round().clamp(0.0, 255.0) as u8;
        }
    }
    let size = IntSize::from_wh(frame.width, frame.height)
        .ok_or_else(|| RenderError::Invalid("video frame dimensions overflow".to_owned()))?;
    let pixmap = Pixmap::from_vec(bytes, size)
        .ok_or_else(|| RenderError::Invalid("video frame is too large".to_owned()))?;
    fill_image(canvas, &pixmap, fit, 1.0);
    Ok(())
}

fn draw_slide_background(
    canvas: &mut Pixmap,
    theme: &Theme,
    slide: &PresentationSlide,
    context: RenderContext<'_>,
    cache: &mut ImageCache,
) -> Result<RenderedSlideBackground, RenderError> {
    // Explicit native color/gradient slide backgrounds remain slide-specific.
    if matches!(slide.background, Background::Solid { .. } | Background::Gradient { .. }) {
        let is_media = draw_background(canvas, &slide.background, theme, cache)?;
        return Ok(RenderedSlideBackground {
            is_media,
            is_pure_media: false,
        });
    }
    let effective = resolve_effective_background(
        Some(slide),
        theme,
        context.item_background,
        context.global_background,
    );
    if let Some(effective) = effective {
        let pure = effective.is_pure_media;
        let fit = if pure { ImageFit::Contain } else { ImageFit::Cover };
        match effective.kind {
            MediaAssetKind::Image => match cache.load(&effective.source) {
                Ok(image) => {
                    fill_image(canvas, image.as_ref(), fit, 1.0);
                    return Ok(RenderedSlideBackground {
                        is_media: true,
                        is_pure_media: pure,
                    });
                }
                Err(_) => {
                    draw_theme_fallback(canvas, theme, cache)?;
                    return Ok(RenderedSlideBackground {
                        is_media: false,
                        is_pure_media: pure,
                    });
                }
            },
            MediaAssetKind::Video => {
                if let Some(frame) = context.video_frame {
                    if draw_rgba_frame(canvas, frame, fit).is_ok() {
                        return Ok(RenderedSlideBackground {
                            is_media: true,
                            is_pure_media: pure,
                        });
                    }
                }
                draw_theme_fallback(canvas, theme, cache)?;
                return Ok(RenderedSlideBackground {
                    is_media: false,
                    is_pure_media: pure,
                });
            }
        }
    }
    let is_media = draw_theme_fallback(canvas, theme, cache)?;
    Ok(RenderedSlideBackground {
        is_media,
        is_pure_media: false,
    })
}

fn draw_background(
    canvas: &mut Pixmap,
    background: &Background,
    theme: &Theme,
    cache: &mut ImageCache,
) -> Result<bool, RenderError> {
    let background = match background {
        Background::Theme => {
            if let Some(url) = theme
                .background_url
                .as_deref()
                .map(str::trim)
                .filter(|url| !url.is_empty())
            {
                if theme.background_type.as_deref() == Some("video") {
                    // Native content rendering has no video decoder in this
                    // layer; fall back to the theme's designed scene gradient
                    // while still keeping the URL in metadata for media
                    // surfaces that do support motion loops.
                    match &theme.background {
                        Background::Theme => return Ok(false),
                        other => return draw_background(canvas, other, theme, cache),
                    }
                }
                match cache.load(url) {
                    Ok(image) => {
                        let width = canvas.width() as f32;
                        let height = canvas.height() as f32;
                        let _ = (width, height);
                        fill_image(canvas, image.as_ref(), ImageFit::Cover, 1.0);
                        return Ok(true);
                    }
                    Err(_) => match &theme.background {
                        Background::Theme => {
                            fill_solid(canvas, Color::rgb(10, 10, 10));
                            return Ok(false);
                        }
                        other => return draw_background(canvas, other, theme, cache),
                    },
                }
            }
            &theme.background
        }
        other => other,
    };
    let width = canvas.width() as f32;
    let height = canvas.height() as f32;
    let mut loaded_image = false;
    match background {
        Background::Solid { color } => fill_solid(canvas, *color),
        Background::Gradient {
            start,
            end,
            angle_degrees,
        } => {
            let angle = angle_degrees.rem_euclid(360.0) * PI / 180.0;
            let (sin, cos) = angle.sin_cos();
            let length = (width * cos.abs() + height * sin.abs()).max(1.0);
            let half = length / 2.0;
            let cx = width / 2.0;
            let cy = height / 2.0;
            let from = Point::from_xy(cx - cos * half, cy - sin * half);
            let to = Point::from_xy(cx + cos * half, cy + sin * half);
            let shader = LinearGradient::new(
                from,
                to,
                vec![
                    tiny_skia::GradientStop::new(0.0, sk_color(*start)),
                    tiny_skia::GradientStop::new(1.0, sk_color(*end)),
                ],
                SpreadMode::Pad,
                Transform::identity(),
            )
            .ok_or_else(|| RenderError::Invalid("gradient has zero length".to_owned()))?;
            let paint = Paint {
                shader,
                ..Paint::default()
            };
            if let Some(rect) = Rect::from_xywh(0.0, 0.0, width, height) {
                canvas.fill_rect(rect, &paint, Transform::identity(), None);
            }
        }
        Background::Image {
            source,
            fit,
            overlay,
        } => {
            match cache.load(source) {
                Ok(image) => {
                    fill_image(canvas, image.as_ref(), *fit, 1.0);
                    loaded_image = true;
                }
                Err(_) => {
                    // Offline/missing theme media falls back to a dark gradient
                    // instead of failing the entire slide render.
                    if let Background::Gradient { start, end, .. } = &theme.background {
                        let mut builder = PathBuilder::new();
                        builder.push_rect(Rect::from_xywh(0.0, 0.0, width, height).unwrap());
                        if let Some(path) = builder.finish() {
                            if let Some(shader) = LinearGradient::new(
                                Point::from_xy(0.0, 0.0),
                                Point::from_xy(width, height),
                                vec![
                                    tiny_skia::GradientStop::new(0.0, sk_color(*start)),
                                    tiny_skia::GradientStop::new(1.0, sk_color(*end)),
                                ],
                                SpreadMode::Pad,
                                Transform::identity(),
                            ) {
                                canvas.fill_path(
                                    &path,
                                    &Paint { shader, ..Paint::default() },
                                    tiny_skia::FillRule::Winding,
                                    Transform::identity(),
                                    None,
                                );
                            }
                        }
                    } else {
                        fill_solid(canvas, Color::rgb(15, 23, 42));
                    }
                }
            }
            if let Some(overlay) = overlay {
                fill_rect_solid(canvas, 0.0, 0.0, width, height, *overlay, 1.0);
            }
        }
        Background::Theme => fill_solid(canvas, Color::rgb(18, 22, 28)),
    }
    Ok(loaded_image)
}

/// Blend a straight-alpha premultiplied pixmap with a fast separable box blur.
/// Three passes approximate the CSS Gaussian blur used by the reference UI.
fn blur_pixmap(pixmap: &mut Pixmap, radius_px: f32) {
    if radius_px < 0.25 {
        return;
    }
    let width = pixmap.width() as i32;
    let height = pixmap.height() as i32;
    if width <= 1 || height <= 1 {
        return;
    }
    let radius = ((radius_px * 0.9).round() as i32).clamp(1, 128);
    let window = (radius * 2 + 1) as u32;
    let mut source = pixmap.data().to_vec();
    let mut scratch = vec![0u8; source.len()];
    let pass = |src: &[u8], dst: &mut [u8], horizontal: bool| {
        let (outer, inner) = if horizontal {
            (height, width)
        } else {
            (width, height)
        };
        for o in 0..outer {
            let mut sums = [0u32; 4];
            for offset in -radius..=radius {
                let i = offset.clamp(0, inner - 1);
                let index = if horizontal {
                    ((o * width + i) * 4) as usize
                } else {
                    ((i * width + o) * 4) as usize
                };
                for c in 0..4 {
                    sums[c] += u32::from(src[index + c]);
                }
            }
            for i in 0..inner {
                let index = if horizontal {
                    ((o * width + i) * 4) as usize
                } else {
                    ((i * width + o) * 4) as usize
                };
                for c in 0..4 {
                    dst[index + c] = (sums[c] / window).min(255) as u8;
                }
                let remove = (i - radius).clamp(0, inner - 1);
                let add = (i + radius + 1).clamp(0, inner - 1);
                let remove_index = if horizontal {
                    ((o * width + remove) * 4) as usize
                } else {
                    ((remove * width + o) * 4) as usize
                };
                let add_index = if horizontal {
                    ((o * width + add) * 4) as usize
                } else {
                    ((add * width + o) * 4) as usize
                };
                for c in 0..4 {
                    sums[c] = sums[c]
                        .saturating_sub(u32::from(src[remove_index + c]))
                        .saturating_add(u32::from(src[add_index + c]));
                }
            }
        }
    };
    for _ in 0..3 {
        pass(&source, &mut scratch, true);
        pass(&scratch, &mut source, false);
    }
    pixmap.data_mut().copy_from_slice(&source);
}

fn fill_image(canvas: &mut Pixmap, image: &Pixmap, fit: ImageFit, opacity: f32) {
    let (width, height) = (canvas.width() as f32, canvas.height() as f32);
    let (src_width, src_height) = (image.width() as f32, image.height() as f32);
    if src_width <= 0.0 || src_height <= 0.0 {
        return;
    }
    let (scale_x, scale_y, offset_x, offset_y) = match fit {
        ImageFit::Stretch => (width / src_width, height / src_height, 0.0, 0.0),
        ImageFit::Contain => {
            let scale = (width / src_width).min(height / src_height);
            (
                scale,
                scale,
                (width - src_width * scale) / 2.0,
                (height - src_height * scale) / 2.0,
            )
        }
        ImageFit::Cover => {
            let scale = (width / src_width).max(height / src_height);
            (
                scale,
                scale,
                (width - src_width * scale) / 2.0,
                (height - src_height * scale) / 2.0,
            )
        }
    };
    let paint = PixmapPaint {
        opacity: opacity.clamp(0.0, 1.0),
        ..PixmapPaint::default()
    };
    let transform = Transform::from_row(scale_x, 0.0, 0.0, scale_y, offset_x, offset_y);
    canvas.draw_pixmap(0, 0, image.as_ref(), &paint, transform, None);
}

fn measure_line(font: &ab_glyph::FontVec, scale: PxScale, line: &str, spacing: f32) -> f32 {
    let scaled = font.as_scaled(scale);
    let mut width = 0.0;
    for character in line.chars() {
        width += scaled.h_advance(font.glyph_id(character));
        width += spacing;
    }
    if line.is_empty() {
        0.0
    } else {
        width - spacing
    }
}

fn wrap_paragraph(
    font: &ab_glyph::FontVec,
    scale: PxScale,
    paragraph: &str,
    max_width: f32,
    spacing: f32,
) -> Vec<String> {
    let mut lines = Vec::new();
    let mut current = String::new();
    for word in paragraph.split_whitespace() {
        let candidate = if current.is_empty() {
            word.to_owned()
        } else {
            format!("{current} {word}")
        };
        if measure_line(font, scale, &candidate, spacing) <= max_width || current.is_empty() {
            if current.is_empty() && measure_line(font, scale, word, spacing) > max_width {
                // Break an over-long token at character boundaries.
                let mut chunk = String::new();
                for character in word.chars() {
                    let next = format!("{chunk}{character}");
                    if measure_line(font, scale, &next, spacing) > max_width && !chunk.is_empty() {
                        lines.push(std::mem::take(&mut chunk));
                    }
                    chunk.push(character);
                }
                current = chunk;
            } else {
                current = candidate;
            }
        } else {
            lines.push(std::mem::take(&mut current));
            current = word.to_owned();
        }
    }
    if !current.is_empty() || lines.is_empty() {
        lines.push(current);
    }
    lines
}

fn wrap_text(
    font: &ab_glyph::FontVec,
    scale: PxScale,
    text: &str,
    max_width: f32,
    spacing: f32,
) -> Vec<String> {
    let max_width = max_width.max(1.0);
    let mut lines = Vec::new();
    for paragraph in text.split('\n') {
        if paragraph.trim().is_empty() {
            lines.push(String::new());
        } else {
            lines.extend(wrap_paragraph(font, scale, paragraph, max_width, spacing));
        }
    }
    if lines.is_empty() {
        lines.push(String::new());
    }
    lines
}

/// Resolve wrapped lines and auto-fit scale for a text element within its
/// available pixel bounds. Shared by static rendering and lyric-motion
/// rendering so both shrink overflowing Bible/song text identically.
struct FittedTextLayout {
    scale: PxScale,
    lines: Vec<String>,
    font_size: f32,
    line_height: f32,
    letter_spacing: f32,
}

fn fit_text_layout(
    font: &ab_glyph::FontVec,
    content: &str,
    style: &TextStyle,
    available_width: f32,
    available_height: f32,
    scale_factor: f32,
) -> FittedTextLayout {
    let letter_spacing = style.letter_spacing * scale_factor;
    let line_height_factor = style.line_height;
    let min_font_size = (16.0 * scale_factor).max(1.0);
    let requested_size = (style.font_size * scale_factor).max(1.0);
    let compute = |size: f32| -> (PxScale, Vec<String>, f32, bool) {
        let scale = PxScale::from(size);
        let lines = if style.wrap {
            wrap_text(font, scale, content, available_width, letter_spacing)
        } else {
            content.split('\n').map(ToOwned::to_owned).collect()
        };
        let line_height = size * line_height_factor;
        let widest = lines
            .iter()
            .map(|line| measure_line(font, scale, line, letter_spacing))
            .fold(0.0_f32, f32::max);
        let fits = lines.len() as f32 * line_height <= available_height
            && widest <= available_width;
        (scale, lines, line_height, fits)
    };
    let (mut scale, mut lines, mut line_height, requested_fits) = compute(requested_size);
    let mut font_size = requested_size;
    if style.auto_fit && !requested_fits {
        // Find the largest size <= the requested size that fits, matching the
        // original app's binary-search auto-fit. This keeps the rendered size
        // monotonic as the operator drags the Main size slider instead of
        // occasionally shrinking when the requested size is increased.
        let lower = min_font_size.min(requested_size);
        let mut lo = lower;
        let mut hi = requested_size;
        let (mut best_scale, mut best_lines, mut best_lh, _) = compute(lower);
        let mut best_size = lower;
        for _ in 0..24 {
            if hi - lo <= 0.001 {
                break;
            }
            let mid = (lo + hi) * 0.5;
            let (candidate_scale, candidate_lines, candidate_lh, fits) = compute(mid);
            if fits {
                best_size = mid;
                best_scale = candidate_scale;
                best_lines = candidate_lines;
                best_lh = candidate_lh;
                lo = mid;
            } else {
                hi = mid;
            }
        }
        font_size = best_size;
        scale = best_scale;
        lines = best_lines;
        line_height = best_lh;
    }
    FittedTextLayout {
        scale,
        lines,
        font_size,
        line_height,
        letter_spacing,
    }
}

/// Blend one glyph coverage sample into a premultiplied layer.
///
/// `tiny_skia::Pixmap` stores premultiplied RGBA. Both the glyph source and the
/// existing layer pixels are composited with source-over in premultiplied
/// space; dividing by output alpha here would store straight colour in a
/// premultiplied buffer and turn anti-aliased glyph coverage into white blocks.
fn blend_glyph_pixel(layer: &mut Pixmap, x: i32, y: i32, alpha: f32, color: Color) {
    if x < 0 || y < 0 {
        return;
    }
    let (width, height) = (layer.width() as i32, layer.height() as i32);
    if x >= width || y >= height {
        return;
    }
    let source_alpha = (alpha.clamp(0.0, 1.0) * f32::from(color.a) / 255.0).clamp(0.0, 1.0);
    // Rasterizers can report tiny positive coverage noise outside the real
    // outline. Ignore samples that cannot contribute a visible pixel.
    if source_alpha <= 0.5 / 255.0 {
        return;
    }
    let index = ((y * width + x) * 4) as usize;
    let data = layer.data_mut();
    let inv = 1.0 - source_alpha;
    let src_r = f32::from(color.r) * source_alpha;
    let src_g = f32::from(color.g) * source_alpha;
    let src_b = f32::from(color.b) * source_alpha;
    let src_a = 255.0 * source_alpha;
    data[index] = (src_r + f32::from(data[index]) * inv)
        .round()
        .clamp(0.0, 255.0) as u8;
    data[index + 1] = (src_g + f32::from(data[index + 1]) * inv)
        .round()
        .clamp(0.0, 255.0) as u8;
    data[index + 2] = (src_b + f32::from(data[index + 2]) * inv)
        .round()
        .clamp(0.0, 255.0) as u8;
    data[index + 3] = (src_a + f32::from(data[index + 3]) * inv)
        .round()
        .clamp(0.0, 255.0) as u8;
}

#[allow(clippy::too_many_arguments)]
fn draw_text_pass(
    layer: &mut Pixmap,
    font: &ab_glyph::FontVec,
    scale: PxScale,
    lines: &[String],
    x_positions: &[f32],
    baselines: &[f32],
    letter_spacing: f32,
    color: Color,
    offset_x: f32,
    offset_y: f32,
    synthetic_italic: bool,
) {
    let scaled = font.as_scaled(scale);
    // Italic faces can be absent (notably the bundled upright Inter face).
    // Shear glyph coverage around the baseline so the Italic toggle always has
    // the expected visual effect.
    let slant = if synthetic_italic { 0.22_f32 } else { 0.0_f32 };
    for ((line, &x_start), &baseline) in lines.iter().zip(x_positions.iter()).zip(baselines.iter())
    {
        let mut cursor = x_start + offset_x;
        for character in line.chars() {
            let glyph_id = font.glyph_id(character);
            let advance = scaled.h_advance(glyph_id);
            if character != ' ' {
                let glyph_baseline = baseline + offset_y;
                let glyph = glyph_id
                    .with_scale_and_position(scale, ab_glyph::point(cursor, glyph_baseline));
                if let Some(outlined) = font.outline_glyph(glyph) {
                    let bounds = outlined.px_bounds();
                    outlined.draw(|gx, gy, coverage| {
                        let mut px = bounds.min.x.round() as i32 + gx as i32;
                        let py = bounds.min.y.round() as i32 + gy as i32;
                        if synthetic_italic {
                            px += (slant * (glyph_baseline - py as f32)).round() as i32;
                        }
                        blend_glyph_pixel(layer, px, py, coverage, color);
                    });
                }
            }
            cursor += advance + letter_spacing;
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_underline(
    layer: &mut Pixmap,
    lines: &[String],
    x_positions: &[f32],
    baselines: &[f32],
    font: &ab_glyph::FontVec,
    scale: PxScale,
    letter_spacing: f32,
    font_size: f32,
    color: Color,
) {
    let thickness = (font_size * 0.06).max(1.0);
    for ((line, &x_start), &baseline) in lines.iter().zip(x_positions.iter()).zip(baselines.iter())
    {
        let width = measure_line(font, scale, line, letter_spacing);
        if width <= 0.0 {
            continue;
        }
        fill_rect_solid(
            layer,
            x_start,
            baseline + font_size * 0.10,
            width,
            thickness,
            color,
            1.0,
        );
    }
}

fn transform_text_content(content: &str, transform: TextTransform) -> String {
    match transform {
        TextTransform::None => content.to_owned(),
        TextTransform::Uppercase => content.to_uppercase(),
        TextTransform::Lowercase => content.to_lowercase(),
        TextTransform::Capitalize => content
            .split('\n')
            .map(|line| {
                let mut capitalize = true;
                let mut output = String::with_capacity(line.len());
                for ch in line.chars() {
                    if ch.is_whitespace() {
                        capitalize = true;
                        output.push(ch);
                    } else if capitalize {
                        output.extend(ch.to_uppercase());
                        capitalize = false;
                    } else {
                        output.push(ch);
                    }
                }
                output
            })
            .collect::<Vec<_>>()
            .join("\n"),
    }
}

fn rounded_rect_path(x: f32, y: f32, width: f32, height: f32, radius: f32) -> Option<Path> {
    if width <= 0.0 || height <= 0.0 {
        return None;
    }
    let radius = radius.max(0.0).min(width / 2.0).min(height / 2.0);
    if radius <= 0.05 {
        let rect = Rect::from_xywh(x, y, width, height)?;
        return Some(PathBuilder::from_rect(rect));
    }
    let k = 0.552_284_8 * radius;
    let mut builder = PathBuilder::new();
    builder.move_to(x + radius, y);
    builder.line_to(x + width - radius, y);
    builder.cubic_to(x + width - radius + k, y, x + width, y + radius - k, x + width, y + radius);
    builder.line_to(x + width, y + height - radius);
    builder.cubic_to(x + width, y + height - radius + k, x + width - radius + k, y + height, x + width - radius, y + height);
    builder.line_to(x + radius, y + height);
    builder.cubic_to(x + radius - k, y + height, x, y + height - radius + k, x, y + height - radius);
    builder.line_to(x, y + radius);
    builder.cubic_to(x, y + radius - k, x + radius - k, y, x + radius, y);
    builder.close();
    builder.finish()
}

fn fill_path_with_color(canvas: &mut Pixmap, path: &Path, color: Color, opacity: f32, mask: Option<&Mask>) {
    if opacity <= 0.0 || color.a == 0 {
        return;
    }
    let mut paint = Paint::default();
    paint.anti_alias = true;
    let alpha = (f32::from(color.a) * opacity.clamp(0.0, 1.0)).round().clamp(0.0, 255.0) as u8;
    paint.set_color(tiny_skia::Color::from_rgba8(color.r, color.g, color.b, alpha));
    canvas.fill_path(path, &paint, FillRule::Winding, Transform::identity(), mask);
}

fn stroke_style(style: BorderStyle, width: f32) -> Stroke {
    let width = width.max(0.5);
    let dash = match style {
        BorderStyle::Solid => None,
        BorderStyle::Dashed => StrokeDash::new(vec![(width * 3.0).max(2.0), (width * 2.0).max(2.0)], 0.0),
        BorderStyle::Dotted => StrokeDash::new(vec![width.max(1.0), (width * 1.8).max(2.0)], 0.0),
    };
    Stroke {
        width,
        line_cap: LineCap::Round,
        line_join: LineJoin::Round,
        dash,
        ..Stroke::default()
    }
}

fn stroke_path_with_color(
    canvas: &mut Pixmap,
    path: &Path,
    color: Color,
    width: f32,
    style: BorderStyle,
    opacity: f32,
    mask: Option<&Mask>,
) {
    if width <= 0.0 || opacity <= 0.0 || color.a == 0 {
        return;
    }
    let mut paint = Paint::default();
    paint.anti_alias = true;
    let alpha = (f32::from(color.a) * opacity.clamp(0.0, 1.0)).round().clamp(0.0, 255.0) as u8;
    paint.set_color(tiny_skia::Color::from_rgba8(color.r, color.g, color.b, alpha));
    let stroke = stroke_style(style, width);
    canvas.stroke_path(path, &paint, &stroke, Transform::identity(), mask);
}

fn gradient_paint(
    from: Point,
    to: Point,
    start: Color,
    end: Color,
) -> Result<Paint<'static>, RenderError> {
    let shader = LinearGradient::new(
        from,
        to,
        vec![
            tiny_skia::GradientStop::new(0.0, sk_color(start)),
            tiny_skia::GradientStop::new(1.0, sk_color(end)),
        ],
        SpreadMode::Pad,
        Transform::identity(),
    )
    .ok_or_else(|| RenderError::Invalid("gradient has zero length".to_owned()))?;
    Ok(Paint {
        shader,
        anti_alias: true,
        ..Paint::default()
    })
}

fn apply_rounded_mask(layer: &mut Pixmap, radius: f32) {
    if radius <= 0.05 {
        return;
    }
    let width = layer.width();
    let height = layer.height();
    let Some(path) = rounded_rect_path(0.0, 0.0, width as f32, height as f32, radius) else {
        return;
    };
    let Some(mut mask_pixmap) = Pixmap::new(width, height) else {
        return;
    };
    fill_path_with_color(&mut mask_pixmap, &path, Color::WHITE, 1.0, None);
    let mask = Mask::from_pixmap(mask_pixmap.as_ref(), MaskType::Alpha);
    layer.apply_mask(&mask);
}

fn draw_rounded_border(
    layer: &mut Pixmap,
    radius: f32,
    color: Color,
    width: f32,
    style: BorderStyle,
) {
    if width <= 0.0 || color.a == 0 {
        return;
    }
    let w = layer.width() as f32;
    let h = layer.height() as f32;
    let inset = (width / 2.0).max(0.5).min(w / 2.0).min(h / 2.0);
    if w <= inset * 2.0 || h <= inset * 2.0 {
        return;
    }
    let Some(path) = rounded_rect_path(
        inset,
        inset,
        w - inset * 2.0,
        h - inset * 2.0,
        (radius - inset).max(0.0),
    ) else {
        return;
    };
    stroke_path_with_color(layer, &path, color, width, style, 1.0, None);
}

fn draw_rect_shadow(
    layer: &mut Pixmap,
    radius: f32,
    shadow: &content::ShadowStyle,
    scale: f32,
) {
    if !shadow.enabled {
        return;
    }
    let w = layer.width() as f32;
    let h = layer.height() as f32;
    let offset_x = shadow.offset_x * scale;
    let offset_y = shadow.offset_y * scale;
    let Some(path) = rounded_rect_path(
        offset_x,
        offset_y,
        w,
        h,
        (radius + shadow.blur * scale * 0.25).max(0.0),
    ) else {
        return;
    };
    fill_path_with_color(layer, &path, shadow.color, 0.55, None);
}

fn render_text_layer(
    text: &TextElement,
    pixel_width: u32,
    pixel_height: u32,
    scale_factor: f32,
    fonts: &Fonts,
) -> Result<Pixmap, RenderError> {
    text.style
        .validate()
        .map_err(|error| RenderError::Invalid(error.to_string()))?;
    let width = pixel_width.max(1);
    let height = pixel_height.max(1);
    let mut layer = Pixmap::new(width, height)
        .ok_or_else(|| RenderError::Invalid("text layer dimensions overflow".to_owned()))?;
    if let Some(background) = text.style.background_color
        && text.style.background_opacity > 0.0
        && let Some(path) = rounded_rect_path(
            0.0,
            0.0,
            width as f32,
            height as f32,
            text.style.radius * scale_factor,
        )
    {
        fill_path_with_color(
            &mut layer,
            &path,
            background,
            text.style.background_opacity,
            None,
        );
    }
    let content = transform_text_content(&text.content, text.style.text_transform);
    let (font, synthetic_bold, synthetic_italic) =
        fonts.resolve(&text.style.font_family, text.style.bold, text.style.italic)?;
    let padding = (text.style.padding * scale_factor).max(scale_factor);
    let available_width = (width as f32 - padding * 2.0).max(1.0);
    let available_height = (height as f32 - padding * 2.0).max(1.0);
    let FittedTextLayout {
        scale,
        lines,
        font_size,
        line_height,
        letter_spacing,
    } = fit_text_layout(
        &font,
        &content,
        &text.style,
        available_width,
        available_height,
        scale_factor,
    );
    let font_ascent = font.as_scaled(scale).ascent();
    let total_height = lines.len() as f32 * line_height;
    let top = match text.style.vertical_align {
        VerticalAlign::Top => padding,
        VerticalAlign::Middle => padding + ((available_height - total_height) / 2.0).max(0.0),
        VerticalAlign::Bottom => (height as f32 - total_height - padding).max(0.0),
    };
    let mut x_positions = Vec::with_capacity(lines.len());
    let mut baselines = Vec::with_capacity(lines.len());
    for (index, line) in lines.iter().enumerate() {
        let line_width = measure_line(&font, scale, line, letter_spacing);
        let x = match text.style.align {
            HorizontalAlign::Left | HorizontalAlign::Justify => padding,
            HorizontalAlign::Center => padding + (available_width - line_width).max(0.0) / 2.0,
            HorizontalAlign::Right => padding + (available_width - line_width).max(0.0),
        };
        x_positions.push(x);
        baselines.push(top + font_ascent + index as f32 * line_height);
    }

    // Shadow first, then outline, then the fill so glyph edges stay crisp.
    if let Some(shadow) = &text.style.shadow {
        draw_text_pass(
            &mut layer,
            &font,
            scale,
            &lines,
            &x_positions,
            &baselines,
            letter_spacing,
            shadow.color,
            shadow.offset_x * scale_factor,
            shadow.offset_y * scale_factor,
            synthetic_italic,
        );
    }
    if let Some(outline) = &text.style.outline {
        let width_px = (outline.width * scale_factor).max(0.5);
        let steps = 8u8;
        for step in 0..steps {
            let angle = f32::from(step) / f32::from(steps) * 2.0 * PI;
            let (sin, cos) = angle.sin_cos();
            draw_text_pass(
                &mut layer,
                &font,
                scale,
                &lines,
                &x_positions,
                &baselines,
                letter_spacing,
                outline.color,
                cos * width_px,
                sin * width_px,
                synthetic_italic,
            );
        }
    }
    draw_text_pass(
        &mut layer,
        &font,
        scale,
        &lines,
        &x_positions,
        &baselines,
        letter_spacing,
        text.style.color,
        0.0,
        0.0,
        synthetic_italic,
    );
    if text.style.underline {
        draw_underline(
            &mut layer,
            &lines,
            &x_positions,
            &baselines,
            &font,
            scale,
            letter_spacing,
            font_size,
            text.style.color,
        );
    }
    if text.style.strikethrough {
        let thickness = (font_size * 0.06).max(1.0);
        for ((line, &x_start), &baseline) in
            lines.iter().zip(x_positions.iter()).zip(baselines.iter())
        {
            let width = measure_line(&font, scale, line, letter_spacing);
            if width > 0.0 {
                fill_rect_solid(
                    &mut layer,
                    x_start,
                    baseline - font_size * 0.3,
                    width,
                    thickness,
                    text.style.color,
                    1.0,
                );
            }
        }
    }
    if synthetic_bold {
        draw_text_pass(
            &mut layer,
            &font,
            scale,
            &lines,
            &x_positions,
            &baselines,
            letter_spacing,
            text.style.color,
            (font_size * 0.035).max(0.6),
            0.0,
            synthetic_italic,
        );
    }
    Ok(layer)
}

fn fill_image_with_crop(
    canvas: &mut Pixmap,
    image: &Pixmap,
    fit: ImageFit,
    crop: content::ImageCrop,
    opacity: f32,
) {
    let (width, height) = (canvas.width() as f32, canvas.height() as f32);
    let (src_width, src_height) = (image.width() as f32, image.height() as f32);
    if src_width <= 0.0 || src_height <= 0.0 {
        return;
    }
    let left = src_width * crop.left / 100.0;
    let right = src_width * (1.0 - crop.right / 100.0);
    let top = src_height * crop.top / 100.0;
    let bottom = src_height * (1.0 - crop.bottom / 100.0);
    let crop_width = (right - left).max(1.0);
    let crop_height = (bottom - top).max(1.0);
    let (scale_x, scale_y, offset_dest_x, offset_dest_y) = match fit {
        ImageFit::Stretch => (width / crop_width, height / crop_height, 0.0, 0.0),
        ImageFit::Contain => {
            let scale = (width / crop_width).min(height / crop_height);
            (
                scale,
                scale,
                (width - crop_width * scale) / 2.0,
                (height - crop_height * scale) / 2.0,
            )
        }
        ImageFit::Cover => {
            let scale = (width / crop_width).max(height / crop_height);
            (
                scale,
                scale,
                (width - crop_width * scale) / 2.0,
                (height - crop_height * scale) / 2.0,
            )
        }
    };
    let paint = PixmapPaint {
        opacity: opacity.clamp(0.0, 1.0),
        ..PixmapPaint::default()
    };
    // Map the cropped source rectangle onto the destination; source pixels
    // outside the crop land outside the layer bounds and are clipped.
    let transform = Transform::from_row(
        scale_x,
        0.0,
        0.0,
        scale_y,
        offset_dest_x - left * scale_x,
        offset_dest_y - top * scale_y,
    );
    canvas.draw_pixmap(0, 0, image.as_ref(), &paint, transform, None);
}

fn render_image_layer(
    image: &content::presentation::ImageElement,
    pixel_width: u32,
    pixel_height: u32,
    scale: f32,
    cache: &mut ImageCache,
) -> Result<Pixmap, RenderError> {
    let width = pixel_width.max(1);
    let height = pixel_height.max(1);
    let mut layer = Pixmap::new(width, height)
        .ok_or_else(|| RenderError::Invalid("image layer dimensions overflow".to_owned()))?;
    if image.source.trim().is_empty() {
        // Empty image placeholder from layouts: neutral checker-like card.
        fill_solid(&mut layer, Color::rgb(24, 31, 42));
        let inset = (width.min(height) as f32 * 0.18).max(6.0);
        let mut builder = PathBuilder::new();
        builder.move_to(inset, height as f32 - inset);
        builder.line_to(inset + (width as f32 - inset * 2.0) * 0.35, inset + (height as f32 - inset * 2.0) * 0.35);
        builder.line_to(inset + (width as f32 - inset * 2.0) * 0.55, inset + (height as f32 - inset * 2.0) * 0.6);
        builder.line_to(inset + (width as f32 - inset * 2.0) * 0.75, inset + (height as f32 - inset * 2.0) * 0.45);
        builder.line_to(width as f32 - inset, height as f32 - inset);
        builder.close();
        if let Some(path) = builder.finish() {
            fill_path_with_color(&mut layer, &path, Color::rgb(64, 78, 96), 0.8, None);
        }
    } else {
        let source = cache.load(&image.source)?;
        fill_image_with_crop(&mut layer, source.as_ref(), image.fit, image.crop, 1.0);
    }
    let radius = image.radius * scale;
    apply_rounded_mask(&mut layer, radius);
    // Shadow and border are drawn on top of the clipped image; shadow offset
    // remains within the layer for predictability.
    draw_rect_shadow(&mut layer, image.radius * scale, &image.shadow, scale);
    draw_rounded_border(
        &mut layer,
        radius,
        image.border_color,
        image.border_width * scale,
        image.border_style,
    );
    Ok(layer)
}

fn render_video_layer(
    video: &content::presentation::VideoElement,
    pixel_width: u32,
    pixel_height: u32,
    scale: f32,
    fonts: &Fonts,
    cache: &mut ImageCache,
) -> Result<Pixmap, RenderError> {
    let width = pixel_width.max(1);
    let height = pixel_height.max(1);
    let mut layer = Pixmap::new(width, height)
        .ok_or_else(|| RenderError::Invalid("video layer dimensions overflow".to_owned()))?;
    fill_solid(&mut layer, Color::rgb(12, 16, 22));
    if let Some(poster) = video.poster.as_deref()
        && let Ok(image) = cache.load(poster)
    {
        fill_image_with_crop(
            &mut layer,
            image.as_ref(),
            video.fit,
            content::ImageCrop::default(),
            0.55,
        );
    }
    // Play glyph.
    let triangle_size = (width.min(height) as f32 * 0.16).max(8.0);
    let center_x = width as f32 / 2.0;
    let center_y = height as f32 / 2.0 - height as f32 * 0.06;
    let mut builder = PathBuilder::new();
    builder.move_to(
        center_x - triangle_size / 2.0,
        center_y - triangle_size / 2.0,
    );
    builder.line_to(center_x + triangle_size / 2.0, center_y);
    builder.line_to(
        center_x - triangle_size / 2.0,
        center_y + triangle_size / 2.0,
    );
    builder.close();
    if let Some(path) = builder.finish() {
        fill_path_with_color(&mut layer, &path, Color::WHITE, 1.0, None);
    }
    let label = format!(
        "Video reference\n{}",
        std::path::Path::new(&video.source)
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or(&video.source)
    );
    let label_size = (width as f32 * 0.035).clamp(12.0, 90.0);
    let mut style = TextStyle::for_theme("Inter", label_size / width as f32 * 1920.0, Color::WHITE);
    style.align = HorizontalAlign::Center;
    style.vertical_align = VerticalAlign::Bottom;
    let label_text = TextElement {
        content: label,
        style,
    };
    let label_layer = render_text_layer(&label_text, width, height, width as f32 / 1920.0, fonts)?;
    let paint = PixmapPaint::default();
    layer.draw_pixmap(
        0,
        0,
        label_layer.as_ref(),
        &paint,
        Transform::identity(),
        None,
    );
    let radius = video.radius * scale;
    apply_rounded_mask(&mut layer, radius);
    draw_rect_shadow(&mut layer, radius, &video.shadow, scale);
    draw_rounded_border(
        &mut layer,
        radius,
        video.border_color,
        video.border_width * scale,
        video.border_style,
    );
    Ok(layer)
}

fn shape_path(shape: &ShapeElement, width: f32, height: f32, scale: f32) -> Vec<Path> {
    let mut paths = Vec::new();
    match shape.shape {
        ShapeKind::Rect => {
            if let Some(path) = rounded_rect_path(0.0, 0.0, width, height, shape.radius * scale) {
                paths.push(path);
            }
        }
        ShapeKind::Ellipse => {
            if let Some(rect) = Rect::from_xywh(0.0, 0.0, width, height) {
                let mut builder = PathBuilder::new();
                builder.push_oval(rect);
                if let Some(path) = builder.finish() {
                    paths.push(path);
                }
            }
        }
        ShapeKind::Triangle => {
            let mut builder = PathBuilder::new();
            builder.move_to(width / 2.0, 0.0);
            builder.line_to(width, height);
            builder.line_to(0.0, height);
            builder.close();
            if let Some(path) = builder.finish() {
                paths.push(path);
            }
        }
        ShapeKind::Line => {
            let mut builder = PathBuilder::new();
            builder.move_to(0.0, height / 2.0);
            builder.line_to(width, height / 2.0);
            if let Some(path) = builder.finish() {
                paths.push(path);
            }
        }
        ShapeKind::Arrow => {
            let head = (width * 0.28).min(height * 1.2).max(4.0);
            let mut builder = PathBuilder::new();
            builder.move_to(0.0, height * 0.35);
            builder.line_to(width - head, height * 0.35);
            builder.line_to(width - head, 0.0);
            builder.line_to(width, height / 2.0);
            builder.line_to(width - head, height);
            builder.line_to(width - head, height * 0.65);
            builder.line_to(0.0, height * 0.65);
            builder.close();
            if let Some(path) = builder.finish() {
                paths.push(path);
            }
        }
        ShapeKind::Star => {
            let cx = width / 2.0;
            let cy = height / 2.0;
            let outer = cx.min(cy);
            let inner = outer * 0.42;
            let mut builder = PathBuilder::new();
            for index in 0..10 {
                let angle = -PI / 2.0 + index as f32 * PI / 5.0;
                let radius = if index % 2 == 0 { outer } else { inner };
                let x = cx + angle.cos() * radius;
                let y = cy + angle.sin() * radius;
                if index == 0 {
                    builder.move_to(x, y);
                } else {
                    builder.line_to(x, y);
                }
            }
            builder.close();
            if let Some(path) = builder.finish() {
                paths.push(path);
            }
        }
    }
    paths
}

fn render_shape_layer(
    shape: &ShapeElement,
    pixel_width: u32,
    pixel_height: u32,
    scale: f32,
) -> Result<Pixmap, RenderError> {
    let width = pixel_width.max(1) as f32;
    let height = pixel_height.max(1) as f32;
    let mut layer = Pixmap::new(pixel_width.max(1), pixel_height.max(1))
        .ok_or_else(|| RenderError::Invalid("shape layer dimensions overflow".to_owned()))?;
    let paths = shape_path(shape, width, height, scale);
    if paths.is_empty() {
        return Ok(layer);
    }
    if shape.shadow.enabled {
        let offset_x = shape.shadow.offset_x * scale;
        let offset_y = shape.shadow.offset_y * scale;
        for path in &paths {
            let transform = Transform::from_translate(offset_x, offset_y);
            let mut paint = Paint::default();
            paint.anti_alias = true;
            let alpha = (f32::from(shape.shadow.color.a) * 0.55).round() as u8;
            paint.set_color(tiny_skia::Color::from_rgba8(
                shape.shadow.color.r,
                shape.shadow.color.g,
                shape.shadow.color.b,
                alpha,
            ));
            layer.fill_path(path, &paint, FillRule::Winding, transform, None);
        }
    }
    for path in &paths {
        if shape.shape == ShapeKind::Line {
            let stroke_width = (shape.border_width.max(6.0) * scale).max(1.0);
            stroke_path_with_color(
                &mut layer,
                path,
                shape.fill,
                stroke_width,
                BorderStyle::Solid,
                1.0,
                None,
            );
            continue;
        }
        if shape.gradient.enabled {
            let angle = shape.gradient.angle_degrees.rem_euclid(360.0) * PI / 180.0;
            let (sin, cos) = angle.sin_cos();
            let length = (width * cos.abs() + height * sin.abs()).max(1.0);
            let half = length / 2.0;
            let cx = width / 2.0;
            let cy = height / 2.0;
            let from = Point::from_xy(cx - cos * half, cy - sin * half);
            let to = Point::from_xy(cx + cos * half, cy + sin * half);
            let paint = gradient_paint(from, to, shape.gradient.from, shape.gradient.to)?;
            layer.fill_path(path, &paint, FillRule::Winding, Transform::identity(), None);
        } else {
            fill_path_with_color(&mut layer, path, shape.fill, 1.0, None);
        }
        if shape.border_width > 0.0 {
            stroke_path_with_color(
                &mut layer,
                path,
                shape.border_color,
                shape.border_width * scale,
                shape.border_style,
                1.0,
                None,
            );
        }
    }
    Ok(layer)
}

fn render_element_layer(
    element: &content::Element,
    pixel_width: u32,
    pixel_height: u32,
    scale: f32,
    fonts: &Fonts,
    cache: &mut ImageCache,
) -> Result<Option<Pixmap>, RenderError> {
    match &element.kind {
        ElementKind::Text(text) => Ok(Some(render_text_layer(
            text,
            pixel_width,
            pixel_height,
            scale,
            fonts,
        )?)),
        ElementKind::Image(image) => Ok(Some(render_image_layer(
            image,
            pixel_width,
            pixel_height,
            scale,
            cache,
        )?)),
        ElementKind::Video(video) => Ok(Some(render_video_layer(
            video,
            pixel_width,
            pixel_height,
            scale,
            fonts,
            cache,
        )?)),
        ElementKind::Shape(shape) => Ok(Some(render_shape_layer(
            shape,
            pixel_width,
            pixel_height,
            scale,
        )?)),
    }
}

fn composite_layer(
    canvas: &mut Pixmap,
    layer: &Pixmap,
    left: f32,
    top: f32,
    rotation_degrees: f32,
    opacity: f32,
) {
    let width = layer.width() as f32;
    let height = layer.height() as f32;
    let transform = if rotation_degrees.abs() < 0.001 {
        Transform::from_translate(left, top)
    } else {
        Transform::from_rotate_at(rotation_degrees, left + width / 2.0, top + height / 2.0)
            .pre_translate(-width / 2.0, -height / 2.0)
    };
    let paint = PixmapPaint {
        opacity: opacity.clamp(0.0, 1.0),
        ..PixmapPaint::default()
    };
    canvas.draw_pixmap(0, 0, layer.as_ref(), &paint, transform, None);
}

/// Render each slide of a presentation as a PNG frame at the given config.
///
/// # Errors
///
/// Returns [`RenderError`] for invalid slides, unreadable media or missing
/// fonts.
pub fn render_presentation_frames(
    theme: &Theme,
    presentation: &Presentation,
    config: &RenderConfig,
    fonts: &Fonts,
) -> Result<Vec<RenderFrame>, RenderError> {
    presentation
        .validate()
        .map_err(|error| RenderError::Invalid(error.to_string()))?;
    presentation
        .slides
        .iter()
        .map(|slide| render_slide(theme, slide, config, fonts))
        .collect()
}

fn pdf_object(objects: &mut Vec<Vec<u8>>, body: Vec<u8>) -> usize {
    objects.push(body);
    objects.len()
}

/// Render a presentation to a self-contained PDF document with one page per
/// slide. Each page embeds the rendered slide as a Flate-compressed RGB image
/// XObject; no external PDF or browser runtime is required.
///
/// # Errors
///
/// Returns [`RenderError`] for invalid slides, unreadable media, missing fonts
/// or stream encoding failure.
pub fn render_presentation_pdf(
    theme: &Theme,
    presentation: &Presentation,
    config: &RenderConfig,
    fonts: &Fonts,
) -> Result<Vec<u8>, RenderError> {
    use std::io::Write;
    let frames = render_presentation_frames(theme, presentation, config, fonts)?;
    let mut objects: Vec<Vec<u8>> = Vec::new();
    // Reserve 1 = Catalog, 2 = Pages.
    let _ = pdf_object(&mut objects, Vec::new());
    let _ = pdf_object(&mut objects, Vec::new());
    let mut page_ids = Vec::new();
    for frame in &frames {
        let width = frame.width.max(1) as usize;
        let height = frame.height.max(1) as usize;
        let mut rgb = Vec::with_capacity(width * height * 3);
        for pixel in frame.rgba.chunks_exact(4) {
            rgb.extend_from_slice(&pixel[..3]);
        }
        let mut encoder =
            flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::default());
        encoder
            .write_all(&rgb)
            .map_err(|error| RenderError::Output(format!("pdf image compression: {error}")))?;
        let compressed = encoder
            .finish()
            .map_err(|error| RenderError::Output(format!("pdf image compression: {error}")))?;
        let mut image = Vec::new();
        image.extend_from_slice(
            format!(
                "<< /Type /XObject /Subtype /Image /Width {width} /Height {height} \
                 /ColorSpace /DeviceRGB /BitsPerComponent 8 /Filter /FlateDecode /Length {} >>\nstream\n",
                compressed.len()
            )
            .as_bytes(),
        );
        image.extend_from_slice(&compressed);
        image.extend_from_slice(b"\nendstream");
        let image_id = pdf_object(&mut objects, image);
        let page_width = frame.width as f32 / 2.0;
        let page_height = frame.height as f32 / 2.0;
        let content = format!(
            "q\n{page_width:.2} 0 0 {page_height:.2} 0 0 cm\n/Im0 Do\nQ\n"
        );
        let mut content_stream = Vec::new();
        content_stream.extend_from_slice(
            format!("<< /Length {} >>\nstream\n", content.len()).as_bytes(),
        );
        content_stream.extend_from_slice(content.as_bytes());
        content_stream.extend_from_slice(b"endstream");
        let content_id = pdf_object(&mut objects, content_stream);
        let page = format!(
            "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 {page_width:.2} {page_height:.2}] \
             /Resources << /XObject << /Im0 {image_id} 0 R >> >> /Contents {content_id} 0 R >>"
        );
        page_ids.push(pdf_object(&mut objects, page.into_bytes()));
    }
    let kids = page_ids
        .iter()
        .map(|id| format!("{id} 0 R"))
        .collect::<Vec<_>>()
        .join(" ");
    objects[0] = b"<< /Type /Catalog /Pages 2 0 R >>".to_vec();
    objects[1] = format!(
        "<< /Type /Pages /Kids [{kids}] /Count {} >>",
        page_ids.len()
    )
    .into_bytes();
    let mut pdf = b"%PDF-1.4\n%\xE2\xE3\xCF\xD3\n".to_vec();
    let mut offsets = Vec::with_capacity(objects.len());
    for (index, object) in objects.iter().enumerate() {
        offsets.push(pdf.len());
        pdf.extend_from_slice(format!("{} 0 obj\n", index + 1).as_bytes());
        pdf.extend_from_slice(object);
        pdf.extend_from_slice(b"\nendobj\n");
    }
    let xref_start = pdf.len();
    pdf.extend_from_slice(format!("xref\n0 {}\n", objects.len() + 1).as_bytes());
    pdf.extend_from_slice(b"0000000000 65535 f \n");
    for offset in &offsets {
        pdf.extend_from_slice(format!("{offset:010} 00000 n \n").as_bytes());
    }
    pdf.extend_from_slice(
        format!(
            "trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{xref_start}\n%%EOF\n",
            objects.len() + 1
        )
        .as_bytes(),
    );
    Ok(pdf)
}

/// Render a single slide at the configured resolution.
///
/// # Errors
///
/// Returns [`RenderError`] for invalid geometry, unreadable images or missing
/// fonts.
pub fn render_slide(
    theme: &Theme,
    slide: &PresentationSlide,
    config: &RenderConfig,
    fonts: &Fonts,
) -> Result<RenderFrame, RenderError> {
    render_slide_with_motion(theme, slide, config, fonts, None)
}

/// Render a slide with optional lyric/scripture entrance motion evaluated at
/// `elapsed_ms`. Passing `None` (or a time past the motion deadline) produces
/// the exact static slide.
///
/// # Errors
///
/// Returns [`RenderError`] for invalid theme/slide content or media failures.
pub fn render_slide_with_motion(
    theme: &Theme,
    slide: &PresentationSlide,
    config: &RenderConfig,
    fonts: &Fonts,
    elapsed_ms: Option<u64>,
) -> Result<RenderFrame, RenderError> {
    render_slide_with_motion_and_context(
        theme,
        slide,
        config,
        fonts,
        elapsed_ms,
        RenderContext::default(),
    )
}

/// Render a slide with optional lyric motion, item/global media backgrounds
/// and a decoded video frame for video backgrounds.
///
/// # Errors
///
/// Returns [`RenderError`] for invalid geometry or media failures.
pub fn render_slide_with_motion_and_context(
    theme: &Theme,
    slide: &PresentationSlide,
    config: &RenderConfig,
    fonts: &Fonts,
    elapsed_ms: Option<u64>,
    context: RenderContext<'_>,
) -> Result<RenderFrame, RenderError> {
    let pixmap = render_slide_pixmap(theme, slide, config, fonts, elapsed_ms, context)?;
    Ok(RenderFrame::from_premultiplied(&pixmap))
}

fn render_slide_pixmap(
    theme: &Theme,
    slide: &PresentationSlide,
    config: &RenderConfig,
    fonts: &Fonts,
    elapsed_ms: Option<u64>,
    context: RenderContext<'_>,
) -> Result<Pixmap, RenderError> {
    theme
        .validate()
        .map_err(|error| RenderError::Invalid(error.to_string()))?;
    slide
        .validate()
        .map_err(|error| RenderError::Invalid(error.to_string()))?;
    let layout = config.layout()?;
    let mut surface = Pixmap::new(layout.surface_width, layout.surface_height)
        .ok_or_else(|| RenderError::Invalid("surface dimensions overflow".to_owned()))?;
    fill_solid(&mut surface, config.letterbox);
    let mut cache = ImageCache::default();
    let mut slide_pixmap = Pixmap::new(layout.viewport_width, layout.viewport_height)
        .ok_or_else(|| RenderError::Invalid("slide viewport dimensions overflow".to_owned()))?;
    let background = draw_slide_background(
        &mut slide_pixmap,
        theme,
        slide,
        context,
        &mut cache,
    )?;
    if background.is_media && !background.is_pure_media {
        let blur = theme_background_blur(theme, None);
        if blur > 0.0 {
            let scale = layout.viewport_width as f32 / content::presentation::SLIDE_WIDTH;
            blur_pixmap(&mut slide_pixmap, (blur * scale).max(0.5));
        }
    }
    if !background.is_pure_media && theme.scrim_opacity > 0.0 {
        let alpha = (theme.scrim_opacity.clamp(0.0, 1.0) * 255.0).round() as u8;
        fill_rect_solid(
            &mut slide_pixmap,
            0.0,
            0.0,
            layout.viewport_width as f32,
            layout.viewport_height as f32,
            Color::rgba(0, 0, 0, alpha),
            1.0,
        );
    }
    let scale_x = layout.viewport_width as f32 / content::presentation::SLIDE_WIDTH;
    let scale_y = layout.viewport_height as f32 / content::presentation::SLIDE_HEIGHT;
    let motion_main = elapsed_ms.and_then(|_| main_motion_element(slide, theme));
    for element in &slide.elements {
        if !element.visible || element.opacity <= 0.0 {
            continue;
        }
        if let Some(elapsed) = elapsed_ms
            && motion_main.is_some_and(|main_id| main_id == element.id.as_str())
            && let ElementKind::Text(text) = &element.kind
            && render_animated_text_element(
                &mut slide_pixmap,
                element,
                text,
                scale_x,
                scale_y,
                layout.viewport_height as f32,
                fonts,
                elapsed,
                theme,
            )?
        {
            continue;
        }
        let pixel_width = (element.bounds.width * scale_x).round().max(1.0) as u32;
        let pixel_height = (element.bounds.height * scale_y).round().max(1.0) as u32;
        let Some(layer) = render_element_layer(
            element,
            pixel_width,
            pixel_height,
            scale_y,
            fonts,
            &mut cache,
        )?
        else {
            continue;
        };
        let left = element.bounds.x * scale_x;
        let top = element.bounds.y * scale_y;
        composite_layer(
            &mut slide_pixmap,
            &layer,
            left,
            top,
            element.rotation_degrees,
            element.opacity,
        );
    }
    let paint = PixmapPaint::default();
    surface.draw_pixmap(
        0,
        0,
        slide_pixmap.as_ref(),
        &paint,
        Transform::from_translate(layout.viewport_x as f32, layout.viewport_y as f32),
        None,
    );
    Ok(surface)
}

/// Render the church logo standby screen.
///
/// # Errors
///
/// Returns [`RenderError`] for invalid geometry or output failures.
pub fn render_logo_screen(
    name: &str,
    tagline: &str,
    logo_source: Option<&str>,
    config: &RenderConfig,
    fonts: &Fonts,
) -> Result<RenderFrame, RenderError> {
    config.validate()?;
    let layout = config.layout()?;
    let mut surface = Pixmap::new(layout.surface_width, layout.surface_height)
        .ok_or_else(|| RenderError::Invalid("surface dimensions overflow".to_owned()))?;
    fill_solid(&mut surface, Color::BLACK);
    let width = layout.viewport_width;
    let height = layout.viewport_height;
    let mut canvas = Pixmap::new(width, height)
        .ok_or_else(|| RenderError::Invalid("logo viewport dimensions overflow".to_owned()))?;
    fill_solid(&mut canvas, Color::rgb(2, 3, 6));
    let scale = height as f32 / content::presentation::SLIDE_HEIGHT;
    let w = width as f32;
    let h = height as f32;

    let mut drew_logo = false;
    if let Some(source) = logo_source.map(str::trim).filter(|source| !source.is_empty()) {
        let mut cache = ImageCache::default();
        if let Ok(image) = cache.load(source) {
            let box_w = (w * 0.62).round().max(1.0) as u32;
            let box_h = (h * 0.44).round().max(1.0) as u32;
            if let Some(mut boxed) = Pixmap::new(box_w, box_h) {
                fill_image(&mut boxed, image.as_ref(), ImageFit::Contain, 1.0);
                let left = (w - box_w as f32) / 2.0;
                let top = h * 0.12;
                composite_layer(&mut canvas, &boxed, left, top, 0.0, 1.0);
                drew_logo = true;
            }
        }
    }
    if !drew_logo {
        let center_x = w / 2.0;
        let center_y = h * 0.34;
        let radius = (h * 0.10).max(8.0);
        let mut builder = PathBuilder::new();
        builder.push_circle(center_x, center_y, radius);
        if let Some(path) = builder.finish() {
            fill_path_with_color(&mut canvas, &path, Color::rgb(230, 120, 40), 1.0, None);
        }
    }

    let render_center_line = |content: &str,
                              font_size: f32,
                              color: Color,
                              y: f32,
                              line_height: f32,
                              canvas: &mut Pixmap|
     -> Result<(), RenderError> {
        if content.trim().is_empty() {
            return Ok(());
        }
        let style = TextStyle {
            font_family: "Inter".to_owned(),
            font_size,
            color,
            bold: true,
            italic: false,
            underline: false,
            align: HorizontalAlign::Center,
            vertical_align: VerticalAlign::Middle,
            line_height,
            letter_spacing: 0.08,
            outline: None,
            shadow: None,
            strikethrough: false,
            text_transform: TextTransform::Uppercase,
            background_color: None,
            background_opacity: 0.0,
            padding: 0.0,
            wrap: true,
            auto_fit: true,
            radius: 0.0,
        };
        let text = TextElement {
            content: content.to_owned(),
            style,
        };
        let layer_h = (h * 0.16).round().max(1.0) as u32;
        let layer_w = (w * 0.86).round().max(1.0) as u32;
        let layer = render_text_layer(&text, layer_w, layer_h, scale, fonts)?;
        let left = (w - layer_w as f32) / 2.0;
        composite_layer(canvas, &layer, left, y, 0.0, 1.0);
        Ok(())
    };
    render_center_line(name, 92.0, Color::WHITE, h * 0.53, 1.05, &mut canvas)?;
    render_center_line(
        tagline,
        44.0,
        Color::rgba(255, 255, 255, 150),
        h * 0.73,
        1.1,
        &mut canvas,
    )?;
    let paint = PixmapPaint::default();
    surface.draw_pixmap(
        0,
        0,
        canvas.as_ref(),
        &paint,
        Transform::from_translate(layout.viewport_x as f32, layout.viewport_y as f32),
        None,
    );
    Ok(RenderFrame::from_premultiplied(&surface))
}

/// Render a blank state: black for blackout, transparent for cleared output.
#[must_use]
pub fn render_blank(config: &RenderConfig, black: bool) -> RenderFrame {
    let (width, height) = config.surface_size();
    if black {
        RenderFrame::solid(width, height, Color::BLACK)
    } else {
        RenderFrame::transparent(width, height)
    }
}

fn main_motion_element<'a>(
    slide: &'a PresentationSlide,
    theme: &Theme,
) -> Option<&'a str> {
    if !theme.lyric_motion.enabled() {
        return None;
    }
    slide
        .elements
        .iter()
        .filter(|element| element.visible && element.is_text())
        .find(|element| {
            !matches!(
                element.name.to_ascii_lowercase().as_str(),
                "song title" | "scripture reference" | "song footer" | "translation"
            )
        })
        .map(|element| element.id.as_str())
}

fn render_motion_unit_layer(
    text: &str,
    font: &ab_glyph::FontVec,
    scale: PxScale,
    font_size: f32,
    letter_spacing: f32,
    style: &TextStyle,
    scale_factor: f32,
    synthetic_bold: bool,
    synthetic_italic: bool,
    unit: &content::lyric_motion::LyricMotionUnitState,
) -> Option<(Pixmap, f32, f32, f32)> {
    if text.trim().is_empty() || text.is_empty() {
        return None;
    }
    if unit.clip_x.is_some_and(|clip| clip <= 0.0001)
        || unit.clip_y.is_some_and(|clip| clip <= 0.0001)
    {
        return None;
    }
    let measured = measure_line(font, scale, text, letter_spacing).max(1.0);
    let blur_pad = (unit.blur_em.abs() * font_size).ceil().clamp(0.0, 96.0);
    let pad = (font_size * 0.18).ceil() + 4.0 + blur_pad + (font_size * 0.04).max(1.0);
    let ascent = font.as_scaled(scale).ascent().max(0.0);
    let height_f = (ascent + font_size * 0.55 + pad * 2.0).ceil().max(2.0);
    let width_f = (measured + pad * 2.0).ceil().max(2.0);
    let width = width_f as u32;
    let height = height_f as u32;
    let mut layer = Pixmap::new(width, height)?;
    let baseline = pad + ascent;
    let lines = vec![text.to_owned()];
    let x_positions = vec![pad];
    let baselines = vec![baseline];
    if let Some(shadow) = &style.shadow {
        draw_text_pass(
            &mut layer,
            font,
            scale,
            &lines,
            &x_positions,
            &baselines,
            letter_spacing,
            shadow.color,
            shadow.offset_x * scale_factor,
            shadow.offset_y * scale_factor,
            synthetic_italic,
        );
    }
    if let Some(outline) = &style.outline {
        let width_px = (outline.width * scale_factor).max(0.5);
        let steps = 8u8;
        for step in 0..steps {
            let angle = f32::from(step) / f32::from(steps) * 2.0 * PI;
            let (sin, cos) = angle.sin_cos();
            draw_text_pass(
                &mut layer,
                font,
                scale,
                &lines,
                &x_positions,
                &baselines,
                letter_spacing,
                outline.color,
                cos * width_px,
                sin * width_px,
                synthetic_italic,
            );
        }
    }
    draw_text_pass(
        &mut layer,
        font,
        scale,
        &lines,
        &x_positions,
        &baselines,
        letter_spacing,
        style.color,
        0.0,
        0.0,
        synthetic_italic,
    );
    if synthetic_bold {
        draw_text_pass(
            &mut layer,
            font,
            scale,
            &lines,
            &x_positions,
            &baselines,
            letter_spacing,
            style.color,
            (font_size * 0.035).max(0.6),
            0.0,
            synthetic_italic,
        );
    }
    // Screen-space clipping windows (Unveil / Curtain).
    if let Some(clip_x) = unit.clip_x
        && clip_x < 0.999
    {
        let center = pad + measured / 2.0;
        let half = (measured / 2.0 + font_size) * clip_x.clamp(0.0, 1.0);
        let left = (center - half).floor() as i32;
        let right = (center + half).ceil() as i32;
        mask_layer_columns(&mut layer, left, right);
    }
    if let Some(clip_y) = unit.clip_y
        && clip_y < 0.999
    {
        let top = (baseline - font_size * 0.9).max(0.0);
        let bottom = top + font_size * 1.5 * clip_y.clamp(0.0, 1.0);
        mask_layer_rows(&mut layer, top.ceil() as i32, bottom.floor() as i32);
    }
    if unit.blur_em > 0.001 {
        blur_pixmap(&mut layer, unit.blur_em * font_size);
    }
    Some((layer, measured, pad, baseline))
}

fn mask_layer_columns(layer: &mut Pixmap, left: i32, right: i32) {
    let width = layer.width() as i32;
    let height = layer.height() as i32;
    for y in 0..height {
        for x in 0..width {
            if x < left || x > right {
                let index = ((y * width + x) * 4) as usize;
                layer.data_mut()[index..index + 4].fill(0);
            }
        }
    }
}

fn mask_layer_rows(layer: &mut Pixmap, top: i32, bottom: i32) {
    let width = layer.width() as i32;
    let height = layer.height() as i32;
    for y in 0..height {
        if y < top || y > bottom {
            for x in 0..width {
                let index = ((y * width + x) * 4) as usize;
                layer.data_mut()[index..index + 4].fill(0);
            }
        }
    }
}

fn render_motion_unit(
    canvas: &mut Pixmap,
    text: &str,
    base_left: f32,
    base_baseline: f32,
    font: &ab_glyph::FontVec,
    scale: PxScale,
    font_size: f32,
    letter_spacing: f32,
    style: &TextStyle,
    scale_factor: f32,
    synthetic_bold: bool,
    synthetic_italic: bool,
    unit: &content::lyric_motion::LyricMotionUnitState,
    drift: (f32, f32, f32, f32),
    stage_height: f32,
) {
    if unit.opacity <= 0.002 {
        return;
    }
    let Some((layer, measured, pad, baseline_local)) = render_motion_unit_layer(
        text,
        font,
        scale,
        font_size,
        letter_spacing,
        style,
        scale_factor,
        synthetic_bold,
        synthetic_italic,
        unit,
    ) else {
        return;
    };
    let dx = unit.dx_em * font_size;
    let dy = unit.dy_em * font_size + unit.dy_height * stage_height;
    let local_cx = pad + measured / 2.0;
    let local_cy = baseline_local - font_size * 0.35;
    let mut target_cx = base_left + measured / 2.0 + dx;
    let mut target_cy = base_baseline - font_size * 0.35 + dy;
    // After-motion drift (Grow/Shrink/Up/Down) pivots on the settled block.
    let (block_cx, block_cy, drift_scale, drift_dy) = drift;
    target_cx = block_cx + (target_cx - block_cx) * drift_scale;
    target_cy = block_cy + (target_cy - block_cy) * drift_scale + drift_dy;
    let sx = unit.scale_x;
    let sy = unit.scale_y;
    let cos = unit.rotate.cos();
    let sin = unit.rotate.sin();
    let a = cos * sx;
    let b = sin * sx;
    let c = -sin * sy;
    let d = cos * sy;
    let tx = target_cx - (a * local_cx + c * local_cy);
    let ty = target_cy - (b * local_cx + d * local_cy);
    let transform = Transform::from_row(a, b, c, d, tx, ty);
    let paint = PixmapPaint {
        opacity: unit.opacity.clamp(0.0, 1.0),
        ..PixmapPaint::default()
    };
    canvas.draw_pixmap(0, 0, layer.as_ref(), &paint, transform, None);
}

#[allow(clippy::too_many_arguments)]
fn render_animated_text_element(
    canvas: &mut Pixmap,
    element: &content::Element,
    text: &TextElement,
    scale_x: f32,
    scale_y: f32,
    viewport_height: f32,
    fonts: &Fonts,
    elapsed_ms: u64,
    theme: &Theme,
) -> Result<bool, RenderError> {
    text.style
        .validate()
        .map_err(|error| RenderError::Invalid(error.to_string()))?;
    if !theme.lyric_motion.enabled() {
        return Ok(false);
    }
    let content = transform_text_content(&text.content, text.style.text_transform);
    let (font, synthetic_bold, synthetic_italic) =
        fonts.resolve(&text.style.font_family, text.style.bold, text.style.italic)?;
    let pixel_width = (element.bounds.width * scale_x).round().max(1.0) as u32;
    let pixel_height = (element.bounds.height * scale_y).round().max(1.0) as u32;
    let padding = (text.style.padding * scale_y).max(scale_y);
    let available_width = (pixel_width as f32 - padding * 2.0).max(1.0);
    let available_height = (pixel_height as f32 - padding * 2.0).max(1.0);
    let FittedTextLayout {
        scale,
        lines,
        font_size,
        line_height,
        letter_spacing,
    } = fit_text_layout(
        &font,
        &content,
        &text.style,
        available_width,
        available_height,
        scale_y,
    );
    let motion_text = lines.join("\n");
    let motion_plan = content::lyric_motion::build_lyric_motion_plan_from_lines(
        &lines,
        &theme.lyric_motion,
    );
    if motion_plan.unit_count == 0 || motion_plan.duration_ms == 0 {
        return Ok(false);
    }
    if elapsed_ms >= u64::from(motion_plan.total_duration_ms) {
        return Ok(false);
    }
    let frame = content::lyric_motion::evaluate_lyric_motion(&motion_plan, elapsed_ms as f32);
    let _ = motion_text;
    let font_ascent = font.as_scaled(scale).ascent();
    let total_height = lines.len() as f32 * line_height;
    let top = match text.style.vertical_align {
        VerticalAlign::Top => padding,
        VerticalAlign::Middle => padding + ((available_height - total_height) / 2.0).max(0.0),
        VerticalAlign::Bottom => (pixel_height as f32 - total_height - padding).max(0.0),
    };
    let element_left = element.bounds.x * scale_x;
    let element_top = element.bounds.y * scale_y;
    let block_cx = element_left + pixel_width as f32 / 2.0;
    let block_cy = element_top + pixel_height as f32 / 2.0;
    let carousel_shift = frame.carousel.map_or(0.0, |carousel| {
        carousel.offset_fraction * (lines.len().max(1) as f32 * line_height + font_size)
    });
    let drift = (
        block_cx,
        block_cy,
        frame.drift_scale,
        frame.drift_dy_height * viewport_height,
    );
    for (line_index, line) in motion_plan.lines.iter().enumerate() {
        let base_y = element_top + top + font_ascent + line_index as f32 * line_height + carousel_shift;
        if line.text.is_empty() {
            continue;
        }
        let line_width = measure_line(&font, scale, &line.text, letter_spacing);
        let line_left = match text.style.align {
            HorizontalAlign::Left | HorizontalAlign::Justify => element_left + padding,
            HorizontalAlign::Center => {
                element_left + padding + (available_width - line_width).max(0.0) / 2.0
            }
            HorizontalAlign::Right => {
                element_left + padding + (available_width - line_width).max(0.0)
            }
        };
        if motion_plan.group == content::lyric_motion::LyricMotionGroup::Line {
            let Some(unit_index) = line.unit_indices.first().copied() else {
                continue;
            };
            let Some(unit) = frame.units.get(unit_index) else {
                continue;
            };
            let unit = *unit;
            let spacing = letter_spacing + unit.letter_spacing_em.max(0.0) * font_size;
            // Re-centre lines when animated tracking widens them.
            let animated_measure = measure_line(&font, scale, &line.text, spacing);
            let adjusted_left = match text.style.align {
                HorizontalAlign::Center => line_left - (animated_measure - line_width) / 2.0,
                HorizontalAlign::Right => line_left - (animated_measure - line_width),
                _ => line_left,
            };
            render_motion_unit(
                canvas,
                &line.text,
                adjusted_left,
                base_y,
                &font,
                scale,
                font_size,
                spacing,
                &text.style,
                scale_y,
                synthetic_bold,
                synthetic_italic,
                &unit,
                drift,
                viewport_height,
            );
            continue;
        }
        let mut cursor = line_left;
        let token_count = line.tokens.len();
        for (token_index, token) in line.tokens.iter().enumerate() {
            let token_width = measure_line(&font, scale, &token.text, letter_spacing);
            if let Some(unit_index) = token.unit_index
                && let Some(unit) = frame.units.get(unit_index)
            {
                render_motion_unit(
                    canvas,
                    &token.text,
                    cursor,
                    base_y,
                    &font,
                    scale,
                    font_size,
                    letter_spacing,
                    &text.style,
                    scale_y,
                    synthetic_bold,
                    synthetic_italic,
                    unit,
                    drift,
                    viewport_height,
                );
            }
            cursor += token_width;
            if token_index + 1 < token_count {
                cursor += letter_spacing;
            }
        }
    }
    Ok(true)
}

/// Render a transition between two slides at the supplied progress (0..=1).
///
/// # Errors
///
/// Returns [`RenderError`] for invalid progress or failed slide renders.
pub fn render_transition(
    theme: &Theme,
    from: Option<&PresentationSlide>,
    to: &PresentationSlide,
    transition: &Transition,
    progress: f32,
    config: &RenderConfig,
    fonts: &Fonts,
) -> Result<RenderFrame, RenderError> {
    render_transition_with_context(
        theme,
        from,
        to,
        transition,
        progress,
        config,
        fonts,
        RenderContext::default(),
    )
}

/// Render a transition with item/global backgrounds and a decoded video frame.
///
/// # Errors
///
/// Returns [`RenderError`] for invalid transition input or media failures.
pub fn render_transition_with_context(
    theme: &Theme,
    from: Option<&PresentationSlide>,
    to: &PresentationSlide,
    transition: &Transition,
    progress: f32,
    config: &RenderConfig,
    fonts: &Fonts,
    context: RenderContext<'_>,
) -> Result<RenderFrame, RenderError> {
    if !progress.is_finite() {
        return Err(RenderError::Invalid(
            "transition progress must be finite".to_owned(),
        ));
    }
    let progress = progress.clamp(0.0, 1.0);
    if progress >= 1.0 || transition.kind == TransitionKind::None {
        return render_slide_with_motion_and_context(theme, to, config, fonts, None, context);
    }
    let Some(from) = from else {
        return render_slide_with_motion_and_context(theme, to, config, fonts, None, context);
    };
    if progress <= 0.0 {
        return render_slide_with_motion_and_context(theme, from, config, fonts, None, context);
    }
    let left = render_slide_with_motion_and_context(theme, from, config, fonts, None, context)?;
    let right = render_slide_with_motion_and_context(theme, to, config, fonts, None, context)?;
    let width = left.width as usize;
    let height = left.height as usize;
    let mut output = RenderFrame {
        width: left.width,
        height: left.height,
        rgba: vec![0; left.rgba.len()],
    };
    match transition.kind {
        TransitionKind::Fade | TransitionKind::Dissolve => {
            let dissolve = transition.kind == TransitionKind::Dissolve;
            for y in 0..height {
                for x in 0..width {
                    let index = (y * width + x) * 4;
                    // Deterministic 16-pixel cell pattern for dissolve so frames
                    // are reproducible across runs.
                    let threshold = if dissolve {
                        let hash = (x / 16)
                            .wrapping_mul(73_856_093)
                            .wrapping_add((y / 16).wrapping_mul(19_349_663));
                        ((hash >> 8) & 0xFF) as f32 / 255.0
                    } else {
                        progress
                    };
                    let mix = if dissolve {
                        if threshold < progress { 1.0 } else { 0.0 }
                    } else {
                        progress
                    };
                    for channel in 0..4 {
                        let a = f32::from(left.rgba[index + channel]);
                        let b = f32::from(right.rgba[index + channel]);
                        output.rgba[index + channel] =
                            (a + (b - a) * mix).round().clamp(0.0, 255.0) as u8;
                    }
                }
            }
        }
        TransitionKind::SlideLeft
        | TransitionKind::SlideRight
        | TransitionKind::SlideUp
        | TransitionKind::SlideDown => {
            let (dx, dy) = match transition.kind {
                TransitionKind::SlideLeft => ((-(width as f32 * progress)) as i64, 0),
                TransitionKind::SlideRight => ((width as f32 * progress) as i64, 0),
                TransitionKind::SlideUp => (0, (-(height as f32 * progress)) as i64),
                TransitionKind::SlideDown => (0, (height as f32 * progress) as i64),
                _ => (0, 0),
            };
            // Outgoing frame moves by (dx, dy); incoming starts one full
            // surface away and moves into place.
            let incoming_dx = match transition.kind {
                TransitionKind::SlideLeft => (width as f32 * (1.0 - progress)) as i64,
                TransitionKind::SlideRight => -((width as f32 * (1.0 - progress)) as i64),
                TransitionKind::SlideUp => 0,
                TransitionKind::SlideDown => 0,
                _ => 0,
            };
            let incoming_dy = match transition.kind {
                TransitionKind::SlideUp => (height as f32 * (1.0 - progress)) as i64,
                TransitionKind::SlideDown => -((height as f32 * (1.0 - progress)) as i64),
                _ => 0,
            };
            for y in 0..height {
                for x in 0..width {
                    let dst_index = (y * width + x) * 4;
                    let sx = x as i64 - dx;
                    let sy = y as i64 - dy;
                    if sx >= 0 && sy >= 0 && (sx as usize) < width && (sy as usize) < height {
                        let src = ((sy as usize) * width + sx as usize) * 4;
                        output.rgba[dst_index..dst_index + 4]
                            .copy_from_slice(&left.rgba[src..src + 4]);
                    }
                    let ix = x as i64 - incoming_dx;
                    let iy = y as i64 - incoming_dy;
                    if ix >= 0 && iy >= 0 && (ix as usize) < width && (iy as usize) < height {
                        let src = ((iy as usize) * width + ix as usize) * 4;
                        // Incoming content covers outgoing content where present.
                        if right.rgba[src + 3] > 0 {
                            output.rgba[dst_index..dst_index + 4]
                                .copy_from_slice(&right.rgba[src..src + 4]);
                        }
                    }
                }
            }
        }
        TransitionKind::None => unreachable!("handled above"),
    }
    Ok(output)
}

/// Render an output plan (audience slide, black/clear or stage display).
///
/// # Errors
///
/// Returns [`RenderError`] for failed slide rendering or invalid content.
pub fn render_output_plan(plan: &OutputPlan, fonts: &Fonts) -> Result<RenderFrame, RenderError> {
    let config = RenderConfig::from_surface(plan.surface.resolution, plan.surface.aspect_ratio);
    match &plan.content {
        OutputContent::Audience {
            slide,
            theme,
            black,
            cleared,
            ..
        } => {
            if *cleared {
                return Ok(render_blank(&config, false));
            }
            if *black {
                return Ok(render_blank(&config, true));
            }
            match slide {
                Some(slide) => render_slide(theme, slide, &config, fonts),
                None => Ok(render_blank(&config, true)),
            }
        }
        OutputContent::Stage {
            current,
            next,
            theme,
            audience_black,
            audience_cleared,
            ..
        } => render_stage(
            current.as_ref(),
            next.as_ref(),
            theme,
            &config,
            fonts,
            *audience_black,
            *audience_cleared,
        ),
    }
}

/// Render a stage display with current/next previews and presenter notes.
///
/// # Errors
///
/// Returns [`RenderError`] for failed slide rendering or invalid dimensions.
#[allow(clippy::too_many_arguments)]
pub fn render_stage(
    current: Option<&PresentationSlide>,
    next: Option<&PresentationSlide>,
    theme: &Theme,
    config: &RenderConfig,
    fonts: &Fonts,
    audience_black: bool,
    audience_cleared: bool,
) -> Result<RenderFrame, RenderError> {
    let layout = config.layout()?;
    let width = layout.surface_width;
    let height = layout.surface_height;
    let mut surface = Pixmap::new(width, height)
        .ok_or_else(|| RenderError::Invalid("stage surface dimensions overflow".to_owned()))?;
    fill_solid(&mut surface, Color::rgb(9, 13, 19));
    let scale = width as f32 / 1920.0;
    let margin = 40.0 * scale;
    let header_height = 72.0 * scale;
    let body_top = header_height + margin;
    let body_height = height as f32 - body_top - margin;
    let gutter = 32.0 * scale;
    let left_width = (width as f32 - margin * 2.0 - gutter) * 0.62;
    let right_x = margin + left_width + gutter;
    let right_width = width as f32 - margin - right_x;

    let mut cache = ImageCache::default();
    // Header.
    draw_simple_text(
        &mut surface,
        "STAGE DISPLAY",
        margin,
        margin * 0.4,
        left_width * 0.7,
        header_height,
        30.0 * scale,
        Color::rgb(232, 181, 72),
        true,
        HorizontalAlign::Left,
        fonts,
        &mut cache,
    )?;
    let stage_status = if audience_black {
        "AUDIENCE: BLACK"
    } else if audience_cleared {
        "AUDIENCE: CLEARED"
    } else {
        "AUDIENCE: LIVE"
    };
    draw_simple_text(
        &mut surface,
        stage_status,
        margin + left_width * 0.7,
        margin * 0.4,
        width as f32 - margin * 2.0 - left_width * 0.7,
        header_height,
        22.0 * scale,
        if audience_black || audience_cleared {
            Color::rgb(238, 122, 122)
        } else {
            Color::rgb(132, 205, 148)
        },
        true,
        HorizontalAlign::Right,
        fonts,
        &mut cache,
    )?;

    // Current pane.
    fill_rect_solid(
        &mut surface,
        margin,
        body_top,
        left_width,
        body_height,
        Color::rgb(16, 22, 30),
        1.0,
    );
    let preview_height = (left_width * 9.0 / 16.0).min(body_height * 0.68);
    let preview_width = (preview_height * 16.0 / 9.0).min(left_width);
    let preview_x = margin + (left_width - preview_width) / 2.0;
    let preview_y = body_top + 54.0 * scale;
    draw_slide_preview(
        &mut surface,
        current,
        theme,
        preview_x,
        preview_y,
        preview_width,
        preview_height,
        fonts,
    )?;
    draw_simple_text(
        &mut surface,
        "CURRENT",
        margin + 20.0 * scale,
        body_top + 12.0 * scale,
        left_width - 40.0 * scale,
        30.0 * scale,
        20.0 * scale,
        Color::rgb(155, 170, 186),
        true,
        HorizontalAlign::Left,
        fonts,
        &mut cache,
    )?;
    if let Some(slide) = current {
        let notes = if slide.notes.trim().is_empty() {
            "No presenter notes for this slide."
        } else {
            slide.notes.as_str()
        };
        draw_simple_text(
            &mut surface,
            notes,
            margin + 24.0 * scale,
            preview_y + preview_height + 24.0 * scale,
            left_width - 48.0 * scale,
            (body_top + body_height - (preview_y + preview_height + 40.0 * scale)).max(40.0),
            24.0 * scale,
            Color::rgb(208, 216, 226),
            false,
            HorizontalAlign::Left,
            fonts,
            &mut cache,
        )?;
    }

    // Next pane.
    fill_rect_solid(
        &mut surface,
        right_x,
        body_top,
        right_width,
        body_height,
        Color::rgb(16, 22, 30),
        1.0,
    );
    draw_simple_text(
        &mut surface,
        "NEXT",
        right_x + 20.0 * scale,
        body_top + 12.0 * scale,
        right_width - 40.0 * scale,
        30.0 * scale,
        20.0 * scale,
        Color::rgb(155, 170, 186),
        true,
        HorizontalAlign::Left,
        fonts,
        &mut cache,
    )?;
    let next_height = right_width * 9.0 / 16.0;
    let next_y = body_top + 54.0 * scale;
    draw_slide_preview(
        &mut surface,
        next,
        theme,
        right_x + 14.0 * scale,
        next_y,
        right_width - 28.0 * scale,
        next_height,
        fonts,
    )?;
    if let Some(slide) = next {
        draw_simple_text(
            &mut surface,
            &slide.name,
            right_x + 20.0 * scale,
            next_y + next_height + 22.0 * scale,
            right_width - 40.0 * scale,
            120.0 * scale,
            28.0 * scale,
            Color::rgb(236, 240, 245),
            true,
            HorizontalAlign::Left,
            fonts,
            &mut cache,
        )?;
    } else {
        draw_simple_text(
            &mut surface,
            "End of presentation",
            right_x + 20.0 * scale,
            next_y + next_height + 22.0 * scale,
            right_width - 40.0 * scale,
            120.0 * scale,
            26.0 * scale,
            Color::rgb(155, 170, 186),
            false,
            HorizontalAlign::Left,
            fonts,
            &mut cache,
        )?;
    }
    Ok(RenderFrame::from_premultiplied(&surface))
}

#[allow(clippy::too_many_arguments)]
fn draw_slide_preview(
    surface: &mut Pixmap,
    slide: Option<&PresentationSlide>,
    theme: &Theme,
    x: f32,
    y: f32,
    width: f32,
    height: f32,
    fonts: &Fonts,
) -> Result<(), RenderError> {
    let target_width = width.round().max(1.0) as u32;
    let target_height = height.round().max(1.0) as u32;
    let preview_config = RenderConfig {
        resolution: OutputResolution {
            width: target_width,
            height: target_height,
        },
        aspect_ratio: AspectRatio::Ratio16x9,
        letterbox: Color::BLACK,
    };
    let Some(slide) = slide else {
        fill_rect_solid(surface, x, y, width, height, Color::rgb(24, 31, 41), 1.0);
        return Ok(());
    };
    let preview = render_slide_pixmap(
        theme,
        slide,
        &preview_config,
        fonts,
        None,
        RenderContext::default(),
    )?;
    let paint = PixmapPaint::default();
    surface.draw_pixmap(
        0,
        0,
        preview.as_ref(),
        &paint,
        Transform::from_translate(x, y),
        None,
    );
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn draw_simple_text(
    surface: &mut Pixmap,
    text: &str,
    x: f32,
    y: f32,
    width: f32,
    height: f32,
    font_size: f32,
    color: Color,
    bold: bool,
    align: HorizontalAlign,
    fonts: &Fonts,
    cache: &mut ImageCache,
) -> Result<(), RenderError> {
    let _ = cache;
    let style = TextStyle {
        font_family: "Inter".to_owned(),
        font_size,
        color,
        bold,
        italic: false,
        underline: false,
        align,
        vertical_align: VerticalAlign::Top,
        line_height: 1.2,
        letter_spacing: 0.0,
        outline: None,
        shadow: None,
        strikethrough: false,
        text_transform: TextTransform::None,
        background_color: None,
        background_opacity: 0.0,
        padding: 0.0,
        wrap: true,
        auto_fit: false,
        radius: 0.0,
    };
    let text_element = TextElement {
        content: text.to_owned(),
        style,
    };
    let layer = render_text_layer(
        &text_element,
        width.round().max(1.0) as u32,
        height.round().max(1.0) as u32,
        1.0,
        fonts,
    )?;
    let paint = PixmapPaint::default();
    surface.draw_pixmap(
        0,
        0,
        layer.as_ref(),
        &paint,
        Transform::from_translate(x, y),
        None,
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use content::presentation::{Bounds, Element, Presentation, builtin_themes};

    fn slide_with_text() -> PresentationSlide {
        let mut slide = PresentationSlide::new("Test");
        let mut style = TextStyle::for_theme("Inter", 120.0, Color::WHITE);
        style.bold = true;
        slide.elements.push(Element::text(
            "Grace and peace",
            Bounds::new(200.0, 350.0, 1520.0, 380.0),
            style,
        ));
        slide
    }

    fn solid_test_theme() -> Theme {
        let mut theme = Theme::default();
        theme.background = Background::Solid {
            color: Color::rgb(24, 40, 80),
        };
        theme.background_url = None;
        theme.background_type = None;
        theme.scrim_opacity = 0.0;
        theme
    }

    #[test]
    fn render_slide_produces_correctly_sized_opaque_frame() {
        let fonts = Fonts::embedded_only();
        let theme = solid_test_theme();
        let slide = slide_with_text();
        let frame = render_slide(&theme, &slide, &RenderConfig::hd(), &fonts).expect("render");
        assert_eq!(frame.width, 1280);
        assert_eq!(frame.height, 720);
        assert_eq!(frame.rgba.len(), 1280 * 720 * 4);
        assert!(
            frame
                .rgba
                .as_chunks::<4>()
                .0
                .iter()
                .all(|pixel| pixel[3] == 255)
        );
        // Background and text both contribute non-background pixels.
        let background = theme.background.clone();
        let Background::Solid { color } = background else {
            panic!("expected solid theme background");
        };
        let different = frame
            .rgba
            .as_chunks::<4>()
            .0
            .iter()
            .filter(|pixel| pixel[..3] != [color.r, color.g, color.b])
            .count();
        assert!(different > 1_000, "text pixels: {different}");
    }

    #[test]
    fn glyph_blending_stays_premultiplied_and_does_not_fill_glyph_bounds() {
        let fonts = Fonts::embedded_only();
        let style = TextStyle::for_theme("Inter", 100.0, Color::WHITE);
        let text = TextElement {
            content: "o".to_owned(),
            style,
        };
        let layer = render_text_layer(&text, 130, 130, 1.0, &fonts).expect("text layer");
        let mut opaque = 0usize;
        for pixel in layer.pixels() {
            let alpha = pixel.alpha();
            if alpha > 0 {
                opaque += 1;
            }
            assert!(
                pixel.red() <= alpha && pixel.green() <= alpha && pixel.blue() <= alpha,
                "premultiplied glyph pixel exceeds alpha: {:?}",
                pixel
            );
        }
        assert!(opaque > 100, "glyph should draw visible pixels");
        assert!(
            opaque < 130 * 130 / 4,
            "glyph should not fill its bounding rectangle ({opaque} pixels)"
        );
    }

    #[test]
    fn aspect_ratio_and_resolution_are_honoured() {
        let fonts = Fonts::embedded_only();
        let theme = &builtin_themes()[0];
        let slide = slide_with_text();
        let config = RenderConfig {
            resolution: OutputResolution {
                width: 1440,
                height: 1080,
            },
            aspect_ratio: AspectRatio::Ratio4x3,
            letterbox: Color::rgb(4, 5, 6),
        };
        let layout = config.layout().expect("layout");
        assert_eq!(layout.viewport_width, 1440);
        assert_eq!(layout.viewport_height, 810);
        assert_eq!(layout.viewport_y, 135);
        let frame = render_slide(theme, &slide, &config, &fonts).expect("render");
        assert_eq!((frame.width, frame.height), (1440, 1080));
        // Top letterbox bar.
        assert_eq!(&frame.rgba[..4], &[4, 5, 6, 255]);
        // 16:9 inside a native 4:3 surface is letterboxed horizontally.
        let native = RenderConfig {
            resolution: OutputResolution {
                width: 1024,
                height: 768,
            },
            aspect_ratio: AspectRatio::Native,
            letterbox: Color::BLACK,
        };
        let native_layout = native.layout().expect("native layout");
        assert_eq!(native_layout.viewport_height, 576);
        assert_eq!(native_layout.viewport_width, 1024);
    }

    #[test]
    fn transparent_and_black_outputs_are_distinct() {
        let fonts = Fonts::embedded_only();
        let black = render_blank(&RenderConfig::hd(), true);
        assert!(
            black
                .rgba
                .as_chunks::<4>()
                .0
                .iter()
                .all(|pixel| pixel[..3] == [0, 0, 0] && pixel[3] == 255)
        );
        let cleared = render_blank(&RenderConfig::hd(), false);
        assert!(cleared.is_transparent());
        let _ = fonts;
    }

    #[test]
    fn text_formatting_and_position_change_the_output() {
        let fonts = Fonts::embedded_only();
        let theme = &builtin_themes()[2];
        let base = slide_with_text();
        let frame = render_slide(theme, &base, &RenderConfig::hd(), &fonts).expect("render");
        let mut modified = base.clone();
        if let ElementKind::Text(text) = &mut modified.elements[0].kind {
            text.style.font_size = 48.0;
            text.style.color = Color::rgb(200, 20, 20);
            text.style.align = HorizontalAlign::Left;
        }
        modified.elements[0].bounds = Bounds::new(100.0, 100.0, 900.0, 300.0);
        let other = render_slide(theme, &modified, &RenderConfig::hd(), &fonts).expect("render");
        assert_ne!(frame.rgba, other.rgba);
    }

    #[test]
    fn synthetic_italic_changes_rendered_output_without_italic_face() {
        let fonts = Fonts::embedded_only();
        let theme = &builtin_themes()[2];
        let base = slide_with_text();
        let frame = render_slide(theme, &base, &RenderConfig::hd(), &fonts).expect("render");
        let mut italic = base.clone();
        if let ElementKind::Text(text) = &mut italic.elements[0].kind {
            text.style.italic = true;
        }
        let italic_frame =
            render_slide(theme, &italic, &RenderConfig::hd(), &fonts).expect("italic render");
        assert_ne!(
            frame.rgba, italic_frame.rgba,
            "Italic toggle must visibly slant glyphs even when the family has no italic face"
        );
    }

    #[test]
    fn unavailable_preset_family_falls_back_to_a_distinct_face() {
        let fonts = Fonts::new();
        let theme = &builtin_themes()[2];
        let base = slide_with_text();
        let inter_frame = render_slide(theme, &base, &RenderConfig::hd(), &fonts).expect("render");
        let mut serif = base.clone();
        if let ElementKind::Text(text) = &mut serif.elements[0].kind {
            text.style.font_family = "Playfair Display".to_owned();
        }
        let serif_frame = render_slide(theme, &serif, &RenderConfig::hd(), &fonts).expect("render");
        assert_ne!(
            inter_frame.rgba, serif_frame.rgba,
            "an unavailable serif preset must resolve to an installed serif fallback"
        );
    }

    #[test]
    fn transitions_blend_and_slide() {
        let fonts = Fonts::embedded_only();
        let theme = &builtin_themes()[0];
        let mut first = slide_with_text();
        first.background = Background::Solid {
            color: Color::rgb(160, 30, 30),
        };
        let mut second = PresentationSlide::new("Second");
        second.background = Background::Solid {
            color: Color::rgb(20, 60, 170),
        };
        second.elements.push(Element::text(
            "Second slide",
            Bounds::new(200.0, 350.0, 1520.0, 380.0),
            TextStyle::for_theme("Inter", 120.0, Color::WHITE),
        ));
        let start = render_slide(theme, &first, &RenderConfig::hd(), &fonts).expect("start");
        let end = render_slide(theme, &second, &RenderConfig::hd(), &fonts).expect("end");
        let fade = render_transition(
            theme,
            Some(&first),
            &second,
            &Transition {
                kind: TransitionKind::Fade,
                duration_ms: 400,
            },
            0.5,
            &RenderConfig::hd(),
            &fonts,
        )
        .expect("fade");
        assert_ne!(fade.rgba, start.rgba);
        assert_ne!(fade.rgba, end.rgba);
        let pushed = render_transition(
            theme,
            Some(&first),
            &second,
            &Transition {
                kind: TransitionKind::SlideLeft,
                duration_ms: 400,
            },
            0.5,
            &RenderConfig::hd(),
            &fonts,
        )
        .expect("push");
        // The right half now shows incoming content while the left half still
        // shows the outgoing slide.
        let width = 1280usize;
        let sample_left = (100 * width + 100) * 4;
        let sample_right = (100 * width + 1180) * 4;
        assert_eq!(
            &pushed.rgba[sample_left..sample_left + 4],
            &start.rgba[sample_left..sample_left + 4]
        );
        assert_eq!(
            &pushed.rgba[sample_right..sample_right + 4],
            &end.rgba[sample_right..sample_right + 4]
        );
        let cut = render_transition(
            theme,
            Some(&first),
            &second,
            &Transition {
                kind: TransitionKind::None,
                duration_ms: 0,
            },
            0.2,
            &RenderConfig::hd(),
            &fonts,
        )
        .expect("cut");
        assert_eq!(cut.rgba, end.rgba);
    }

    #[test]
    fn stage_renders_current_and_next_information() {
        let fonts = Fonts::embedded_only();
        let theme = &builtin_themes()[0];
        let current = slide_with_text();
        let mut next = PresentationSlide::new("Next up");
        next.notes = "Remember the illustration".to_owned();
        let config = RenderConfig::hd();
        let stage = render_stage(
            Some(&current),
            Some(&next),
            theme,
            &config,
            &fonts,
            false,
            false,
        )
        .expect("stage");
        assert_eq!((stage.width, stage.height), (1280, 720));
        let plain =
            render_stage(None, None, theme, &config, &fonts, true, false).expect("empty stage");
        assert_ne!(stage.rgba, plain.rgba);
    }

    #[test]
    fn empty_slide_still_renders_background() {
        let fonts = Fonts::embedded_only();
        let theme = solid_test_theme();
        let slide = PresentationSlide::new("Blank");
        let frame = render_slide(&theme, &slide, &RenderConfig::hd(), &fonts).expect("render");
        let Background::Solid { color } = theme.background else {
            panic!("expected solid background");
        };
        assert!(
            frame
                .rgba
                .as_chunks::<4>()
                .0
                .iter()
                .all(|pixel| pixel[..3] == [color.r, color.g, color.b] && pixel[3] == 255)
        );
    }

    #[test]
    fn shapes_borders_shadows_and_text_boxes_render() {
        let fonts = Fonts::embedded_only();
        let theme = solid_test_theme();
        let mut slide = PresentationSlide::new("Shapes");
        let mut rect = Element::shape(
            content::ShapeKind::Rect,
            Bounds::new(160.0, 160.0, 520.0, 300.0),
            Color::rgb(220, 40, 60),
        );
        if let ElementKind::Shape(shape) = &mut rect.kind {
            shape.radius = 36.0;
            shape.border_color = Color::rgb(255, 230, 120);
            shape.border_width = 8.0;
            shape.shadow = content::ShadowStyle {
                enabled: true,
                color: Color::rgba(0, 0, 0, 180),
                blur: 24.0,
                offset_x: 18.0,
                offset_y: 18.0,
            };
        }
        slide.elements.push(rect);
        let mut ellipse = Element::shape(
            content::ShapeKind::Ellipse,
            Bounds::new(760.0, 160.0, 300.0, 300.0),
            Color::rgb(40, 160, 220),
        );
        if let ElementKind::Shape(shape) = &mut ellipse.kind {
            shape.gradient = content::ShapeGradient {
                enabled: true,
                from: Color::rgb(40, 160, 220),
                to: Color::rgb(160, 40, 220),
                angle_degrees: 45.0,
            };
            shape.border_width = 4.0;
            shape.border_style = BorderStyle::Dashed;
        }
        slide.elements.push(ellipse);
        slide.elements.push(Element::shape(
            content::ShapeKind::Star,
            Bounds::new(1140.0, 160.0, 300.0, 300.0),
            Color::rgb(240, 200, 50),
        ));
        slide.elements.push(Element::shape(
            content::ShapeKind::Arrow,
            Bounds::new(160.0, 560.0, 500.0, 80.0),
            Color::rgb(120, 220, 130),
        ));
        let mut style = TextStyle::for_theme("Inter", 90.0, Color::rgba(255, 255, 255, 220));
        style.text_transform = TextTransform::Uppercase;
        style.strikethrough = true;
        style.background_color = Some(Color::rgba(20, 30, 50, 255));
        style.background_opacity = 0.7;
        style.padding = 30.0;
        style.radius = 24.0;
        style.auto_fit = true;
        let mut text = Element::text("shapes and text", Bounds::new(720.0, 520.0, 1000.0, 300.0), style);
        text.name = "Styled text".to_owned();
        slide.elements.push(text);
        slide.validate().expect("slide validates");
        let frame = render_slide(&theme, &slide, &RenderConfig::hd(), &fonts).expect("render");
        let Background::Solid { color } = theme.background else {
            panic!("expected solid theme background");
        };
        let changed = frame
            .rgba
            .as_chunks::<4>()
            .0
            .iter()
            .filter(|pixel| pixel[..3] != [color.r, color.g, color.b])
            .count();
        assert!(changed > 30_000, "shape/text pixels: {changed}");

        // Rounded corners leave background visible at the corner while the
        // centre receives fill.
        let corner = frame.rgba[((160 / 2) as usize * 1280 + (160 / 2) as usize) * 4..][..3].to_vec();
        assert_ne!(corner, vec![220, 40, 60]);
        let centre = frame.rgba[((300 / 2) as usize * 1280 + (300 / 2) as usize) * 4..][..3].to_vec();
        assert_eq!(centre, vec![220, 40, 60]);

        // Changing the case transform changes the raster output.
        let mut lower_style = TextStyle::for_theme("Inter", 90.0, Color::WHITE);
        lower_style.text_transform = TextTransform::None;
        let mut lower = PresentationSlide::new("Lower");
        lower.elements.push(Element::text(
            "shapes and text",
            Bounds::new(720.0, 520.0, 1000.0, 300.0),
            lower_style,
        ));
        let lower_frame = render_slide(&theme, &lower, &RenderConfig::hd(), &fonts).expect("render");
        assert_ne!(
            lower_frame.rgba,
            render_slide(&theme, &{
                let mut upper = PresentationSlide::new("Upper");
                let mut style = TextStyle::for_theme("Inter", 90.0, Color::WHITE);
                style.text_transform = TextTransform::Uppercase;
                upper.elements.push(Element::text(
                    "shapes and text",
                    Bounds::new(720.0, 520.0, 1000.0, 300.0),
                    style,
                ));
                upper
            }, &RenderConfig::hd(), &fonts)
                .expect("render")
                .rgba
        );
    }

    #[test]
    fn image_crop_radius_border_and_empty_placeholder_render() {
        let fonts = Fonts::embedded_only();
        let theme = builtin_themes()[0].clone();
        let directory = tempfile::tempdir().expect("tempdir");
        let image_path = directory.path().join("color.png");
        let mut image = RgbaImage::new(40, 40);
        for (x, _y, pixel) in image.enumerate_pixels_mut() {
            *pixel = if x < 20 {
                image::Rgba([240, 30, 30, 255])
            } else {
                image::Rgba([30, 30, 240, 255])
            };
        }
        image.save(&image_path).expect("save fixture");

        let mut slide = PresentationSlide::new("Image FX");
        let mut image_element = Element::image(
            image_path.to_string_lossy().to_string(),
            Bounds::new(200.0, 150.0, 800.0, 500.0),
            ImageFit::Stretch,
        );
        if let ElementKind::Image(data) = &mut image_element.kind {
            data.crop.left = 45.0;
            data.radius = 40.0;
            data.border_color = Color::rgb(255, 255, 0);
            data.border_width = 12.0;
            data.shadow = content::ShadowStyle {
                enabled: true,
                ..content::ShadowStyle::default()
            };
        }
        slide.elements.push(image_element);
        slide.validate().expect("slide validates");
        let frame = render_slide(&theme, &slide, &RenderConfig::hd(), &fonts).expect("render");
        // Only the blue right-hand side of the source image remains after a
        // 45% left crop, while the border is yellow.
        let pixel = |x: usize, y: usize| -> [u8; 3] {
            let index = (y * 1280 + x) * 4;
            [frame.rgba[index], frame.rgba[index + 1], frame.rgba[index + 2]]
        };
        let centre = pixel(700, 300);
        assert!(centre[2] > centre[0], "expected blue centre, got {centre:?}");
        assert!(
            (0..1280).any(|x| (0..720).any(|y| {
                let p = pixel(x, y);
                p[0] > 200 && p[1] > 200 && p[2] < 80
            })),
            "expected yellow border pixels"
        );

        // Empty layout image placeholders render as a card instead of failing.
        let mut placeholder = PresentationSlide::new("Placeholder");
        placeholder
            .elements
            .push(Element::image("", Bounds::new(100.0, 100.0, 600.0, 400.0), ImageFit::Cover));
        render_slide(&theme, &placeholder, &RenderConfig::hd(), &fonts)
            .expect("empty image placeholder renders");
    }

    #[test]
    fn presentation_pdf_export_contains_pages_for_every_slide() {
        let fonts = Fonts::embedded_only();
        let theme = builtin_themes()[0].clone();
        let mut presentation = Presentation::new("PDF export");
        let mut second = PresentationSlide::new("Second");
        second.background = Background::Solid {
            color: Color::rgb(30, 80, 140),
        };
        second.elements.push(Element::shape(
            content::ShapeKind::Rect,
            Bounds::new(400.0, 300.0, 1000.0, 400.0),
            Color::rgb(250, 210, 80),
        ));
        presentation.slides.push(second);
        presentation.validate().expect("valid");
        let frames =
            render_presentation_frames(&theme, &presentation, &RenderConfig::hd(), &fonts)
                .expect("frames");
        assert_eq!(frames.len(), 2);
        let pdf =
            render_presentation_pdf(&theme, &presentation, &RenderConfig::hd(), &fonts)
                .expect("pdf");
        assert!(pdf.starts_with(b"%PDF-1.4"));
        let text = String::from_utf8_lossy(&pdf);
        assert!(text.contains("/Type /Pages"));
        assert!(text.contains("/Count 2"));
        assert!(text.contains("/Subtype /Image"));
        assert!(text.trim_end().ends_with("%%EOF"));
    }

    #[test]
    fn output_plan_renders_audience_and_stage() {
        use content::runtime::{
            AspectRatio, Display, OutputManager, OutputResolution, OutputRole, PreviewProgram,
        };
        let fonts = Fonts::embedded_only();
        let theme = builtin_themes()[0].clone();
        let mut presentation = Presentation::new("Output");
        let mut slide = slide_with_text();
        slide.notes = "Live note".to_owned();
        presentation.slides = vec![slide, PresentationSlide::new("Following")];
        let mut runtime = PreviewProgram::default();
        runtime
            .load_preview(&presentation, &theme)
            .expect("preview");
        runtime.send_preview_to_program().expect("send");
        let mut manager = OutputManager::default();
        let display = Display {
            id: "display-1".to_owned(),
            name: "Projector".to_owned(),
            width: 1920,
            height: 1080,
            x: 0,
            y: 0,
            scale_factor: None,
            primary: true,
            connected: false,
        };
        manager.refresh_displays(std::slice::from_ref(&display));
        manager
            .assign(
                "display-1",
                OutputRole::Audience,
                Some(OutputResolution::FULL_HD),
                AspectRatio::Ratio16x9,
                true,
            )
            .expect("audience");
        let plans = manager.output_plans(&runtime);
        let frame = render_output_plan(&plans[0], &fonts).expect("frame");
        assert_eq!((frame.width, frame.height), (1920, 1080));
        runtime.set_black(true);
        let plans = manager.output_plans(&runtime);
        let black = render_output_plan(&plans[0], &fonts).expect("black");
        assert!(
            black
                .rgba
                .as_chunks::<4>()
                .0
                .iter()
                .all(|pixel| pixel[..3] == [0, 0, 0] && pixel[3] == 255)
        );
    }
    #[test]
    fn blur_pixmap_blurs_non_square_layers_without_panicking() {
        let mut pixmap = Pixmap::new(8, 20).expect("pixmap");
        let index = ((10 * 8 + 4) * 4) as usize;
        pixmap.data_mut()[index..index + 4].copy_from_slice(&[255, 255, 255, 255]);
        blur_pixmap(&mut pixmap, 2.0);
        let vertical_neighbor = ((11 * 8 + 4) * 4) as usize;
        assert!(pixmap.data()[vertical_neighbor + 3] > 0);
        assert!(pixmap.data()[index + 3] < 255);
    }

    #[test]
    fn auto_fit_shrinks_wrapped_text_to_available_bounds() {
        let fonts = Fonts::embedded_only();
        let content = "Grace and peace from God our Father and the Lord Jesus Christ. ".repeat(12);
        let style = TextStyle {
            auto_fit: true,
            wrap: true,
            line_height: 1.25,
            ..TextStyle::for_theme("Inter", 120.0, Color::WHITE)
        };
        let font = fonts.resolve("Inter", true, false).expect("font").0;
        let layout = fit_text_layout(&font, &content, &style, 900.0, 300.0, 1.0);
        assert!(layout.font_size < 120.0, "long text must shrink");
        assert!(layout.lines.len() as f32 * layout.line_height <= 300.0);
        let widest = layout
            .lines
            .iter()
            .map(|line| measure_line(&font, layout.scale, line, layout.letter_spacing))
            .fold(0.0_f32, f32::max);
        assert!(widest <= 900.0 + 0.01);
    }

    #[test]
    fn auto_fit_size_is_monotonic_as_requested_size_increases() {
        let fonts = Fonts::embedded_only();
        let font = fonts.resolve("Inter", false, false).expect("font").0;
        let content = "Then Zerubbabel the son of Shealtiel, and Joshua the son of Jehozadak, the high priest, with all the remnant of the people, obeyed the voice of the Lord their God.";
        let mut last = 0.0_f32;
        for requested in [60.0_f32, 80.0, 100.0, 120.0, 140.0, 160.0, 180.0] {
            let mut style = TextStyle::for_theme("Inter", requested, Color::WHITE);
            style.wrap = true;
            style.auto_fit = true;
            let layout = fit_text_layout(&font, content, &style, 900.0, 420.0, 1.0);
            assert!(
                layout.font_size + 0.05 >= last,
                "requested {requested} produced {} below previous {last}",
                layout.font_size
            );
            last = layout.font_size;
        }
    }

    #[test]
    fn long_scripture_and_song_text_auto_fits_in_static_and_motion_frames() {
        let fonts = Fonts::embedded_only();
        let config = RenderConfig::hd();
        let long_text = "For God so loved the world, that he gave his only begotten Son, \
that whosoever believeth in him should not perish, but have everlasting life. \
Grace and peace be multiplied unto you through the knowledge of God and of Jesus our Lord. \
Blessed be the God and Father of our Lord Jesus Christ, which according to his abundant \
mercy hath begotten us again unto a lively hope by the resurrection of Jesus Christ.";
        for kind in ["scripture", "song"] {
            let mut slide = PresentationSlide::new(kind);
            let mut style = TextStyle::for_theme("Inter", kind.len() as f32 * 40.0, Color::WHITE);
            style.auto_fit = true;
            style.wrap = true;
            style.line_height = 1.2;
            style.padding = 24.0;
            let mut element =
                Element::text(long_text, Bounds::new(120.0, 200.0, 1400.0, 360.0), style);
            element.name = kind.to_owned();
            slide.elements.push(element);
            let mut theme = solid_test_theme();
            let static_frame =
                render_slide(&theme, &slide, &config, &fonts).expect("auto-fit static render");
            let pixels = static_frame.rgba.as_chunks::<4>().0;
            let background = [24u8, 40, 80];
            let non_background = pixels
                .iter()
                .filter(|pixel| pixel[..3] != background)
                .count();
            assert!(
                non_background > 5_000,
                "{kind}: auto-fit text should render visibly, got {non_background} pixels"
            );
            theme.lyric_motion = content::LyricMotionSettings {
                effect: content::LyricMotionEffect::Words,
                duration_ms: Some(800),
                direction: content::LyricRevealDirection::Start,
                after_motion: content::LyricAfterMotion::None,
                amount: content::LyricMotionAmount::Standard,
                adaptive: true,
                around_opacity: 35.0,
            };
            render_slide_with_motion(&theme, &slide, &config, &fonts, Some(300))
                .unwrap_or_else(|error| panic!("{kind}: auto-fit motion render failed: {error}"));
        }
    }

    #[test]
    fn every_lyric_motion_mood_preset_renders_mid_entrance() {
        let fonts = Fonts::embedded_only();
        let slide = slide_with_text();
        let config = RenderConfig::hd();
        for mood in content::lyric_motion::LYRIC_MOTION_MOODS {
            let mut theme = solid_test_theme();
            theme.lyric_motion = content::LyricMotionSettings {
                effect: mood.effect,
                duration_ms: Some(mood.duration_ms),
                direction: mood.direction,
                after_motion: content::LyricAfterMotion::None,
                amount: content::LyricMotionAmount::Subtle,
                adaptive: false,
                around_opacity: 35.0,
            }
            .normalized();
            render_slide_with_motion(
                &theme,
                &slide,
                &config,
                &fonts,
                Some(u64::from(mood.duration_ms / 2)),
            )
            .unwrap_or_else(|error| panic!("mood {} failed to render: {error}", mood.id));
        }
    }

    #[test]
    fn lyric_motion_animates_entrance_and_settles_to_static_frame() {
        let fonts = Fonts::embedded_only();
        let mut theme = solid_test_theme();
        theme.lyric_motion = content::LyricMotionSettings {
            effect: content::LyricMotionEffect::Words,
            duration_ms: Some(900),
            direction: content::LyricRevealDirection::Start,
            after_motion: content::LyricAfterMotion::None,
            amount: content::LyricMotionAmount::Standard,
            adaptive: false,
            around_opacity: 35.0,
        };
        let slide = slide_with_text();
        let config = RenderConfig::hd();
        let static_frame = render_slide(&theme, &slide, &config, &fonts).expect("static");
        let first = render_slide_with_motion(&theme, &slide, &config, &fonts, Some(0)).expect("first");
        let mid = render_slide_with_motion(&theme, &slide, &config, &fonts, Some(500)).expect("mid");
        let done = render_slide_with_motion(&theme, &slide, &config, &fonts, Some(1200)).expect("done");
        assert_ne!(first.rgba, static_frame.rgba, "entrance must animate");
        assert_ne!(mid.rgba, first.rgba, "animation must advance");
        assert_eq!(done.rgba, static_frame.rgba, "motion must settle exactly");
    }

    #[test]
    fn theme_background_image_applies_blur_and_offline_fallback_renders_gradient() {
        let fonts = Fonts::embedded_only();
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("bg.png");
        let mut image = RgbaImage::new(64, 36);
        for (x, _, pixel) in image.enumerate_pixels_mut() {
            *pixel = if x < 32 {
                image::Rgba([220, 40, 40, 255])
            } else {
                image::Rgba([30, 60, 220, 255])
            };
        }
        image.save(&path).expect("save background");
        let slide = PresentationSlide::new("Blank");
        let mut sharp = solid_test_theme();
        sharp.background = Background::Gradient {
            start: Color::rgb(20, 30, 40),
            end: Color::rgb(2, 4, 8),
            angle_degrees: 140.0,
        };
        sharp.background_url = Some(path.to_string_lossy().into_owned());
        sharp.background_type = Some("image".to_owned());
        sharp.blur_amount = 0.0;
        let mut blurred = sharp.clone();
        blurred.blur_amount = 18.0;
        let sharp_frame = render_slide(&sharp, &slide, &RenderConfig::hd(), &fonts).expect("sharp");
        let blur_frame = render_slide(&blurred, &slide, &RenderConfig::hd(), &fonts).expect("blur");
        assert_ne!(sharp_frame.rgba, blur_frame.rgba, "blur must soften image");
        // A missing HTTP/local URL falls back to the theme gradient rather
        // than failing the whole slide render.
        let mut missing = sharp;
        missing.background_url = Some("/definitely/missing/theme-bg.png".to_owned());
        let missing_frame =
            render_slide(&missing, &slide, &RenderConfig::hd(), &fonts).expect("fallback");
        let mut gradient_only = missing.clone();
        gradient_only.background_url = None;
        gradient_only.background_type = None;
        let gradient_frame =
            render_slide(&gradient_only, &slide, &RenderConfig::hd(), &fonts).expect("gradient");
        assert_eq!(missing_frame.rgba, gradient_frame.rgba);
    }

    #[test]
    fn media_background_precedence_video_frames_and_pure_media_blur_match_reference() {
        let fonts = Fonts::embedded_only();
        let dir = tempfile::tempdir().expect("tempdir");
        let red_path = dir.path().join("red.png");
        let green_path = dir.path().join("green.png");
        RgbaImage::from_pixel(32, 18, image::Rgba([220, 40, 40, 255]))
            .save(&red_path)
            .expect("red");
        RgbaImage::from_pixel(32, 18, image::Rgba([40, 190, 60, 255]))
            .save(&green_path)
            .expect("green");
        let red = content::MediaBackground {
            source: red_path.to_string_lossy().into_owned(),
            kind: content::MediaAssetKind::Image,
            asset_id: None,
        };
        let green = content::MediaBackground {
            source: green_path.to_string_lossy().into_owned(),
            kind: content::MediaAssetKind::Image,
            asset_id: None,
        };
        let mut theme = solid_test_theme();
        theme.scrim_opacity = 0.0;
        theme.blur_amount = 0.0;
        let config = RenderConfig {
            resolution: content::OutputResolution { width: 320, height: 180 },
            aspect_ratio: content::AspectRatio::Ratio16x9,
            letterbox: Color::BLACK,
        };
        let corner = |frame: &RenderFrame| {
            let index = ((10 * frame.width + 10) * 4) as usize;
            [frame.rgba[index], frame.rgba[index + 1], frame.rgba[index + 2]]
        };
        let mut slide = PresentationSlide::new("Text slide");
        slide.elements.push(Element::text(
            "Lyric".to_owned(),
            Bounds::new(40.0, 500.0, 500.0, 200.0),
            theme.body_style(),
        ));

        // Item layer renders when the slide follows the theme.
        let item_frame = render_slide_with_motion_and_context(
            &theme,
            &slide,
            &config,
            &fonts,
            None,
            RenderContext {
                item_background: Some(&red),
                global_background: Some(&green),
                video_frame: None,
            },
        )
        .expect("item render");
        assert_eq!(corner(&item_frame), [220, 40, 40]);

        // Slide layer wins over item and global layers.
        slide.background = Background::Image {
            source: green_path.to_string_lossy().into_owned(),
            fit: ImageFit::Cover,
            overlay: None,
        };
        let slide_frame = render_slide_with_motion_and_context(
            &theme,
            &slide,
            &config,
            &fonts,
            None,
            RenderContext {
                item_background: Some(&red),
                global_background: Some(&green),
                video_frame: None,
            },
        )
        .expect("slide render");
        assert_eq!(corner(&slide_frame), [40, 190, 60]);
        assert_eq!(corner(&item_frame), [220, 40, 40]);

        // A decoded video frame renders for video backgrounds.
        let video_frame = vec![10u8, 20, 240, 255].repeat(4 * 3);
        let mut video_slide = PresentationSlide::new("Pure video");
        video_slide.background = Background::Image {
            source: "clip.mp4".to_owned(),
            fit: ImageFit::Cover,
            overlay: None,
        };
        video_slide.background_media = Some(content::MediaBackground {
            source: "clip.mp4".to_owned(),
            kind: content::MediaAssetKind::Video,
            asset_id: None,
        });
        theme.blur_amount = 30.0;
        theme.scrim_opacity = 0.8;
        let video = render_slide_with_motion_and_context(
            &theme,
            &video_slide,
            &config,
            &fonts,
            None,
            RenderContext {
                item_background: Some(&red),
                global_background: None,
                video_frame: Some(VideoFrameView {
                    width: 4,
                    height: 3,
                    rgba: &video_frame,
                }),
            },
        )
        .expect("video render");
        // Textless pure media slide skips scrim and theme blur.
        let center_index =
            ((video.height as usize / 2) * video.width as usize + video.width as usize / 2) * 4;
        assert_eq!(
            [
                video.rgba[center_index],
                video.rgba[center_index + 1],
                video.rgba[center_index + 2]
            ],
            [10, 20, 240]
        );
    }

    #[test]
    fn seeded_welcome_slide_animates_on_small_preview_canvas() {
        let fonts = Fonts::embedded_only();
        let mut theme = builtin_themes()[0].clone();
        theme.lyric_motion = content::LyricMotionSettings {
            effect: content::LyricMotionEffect::Words,
            duration_ms: Some(10_000),
            direction: content::LyricRevealDirection::End,
            after_motion: content::LyricAfterMotion::None,
            amount: content::LyricMotionAmount::Subtle,
            adaptive: false,
            around_opacity: 35.0,
        };
        let presentation = Presentation::new("Welcome");
        let slide = &presentation.slides[0];
        let config = RenderConfig {
            resolution: content::OutputResolution { width: 480, height: 270 },
            aspect_ratio: content::AspectRatio::Ratio16x9,
            letterbox: content::Color::BLACK,
        };
        let static_frame = render_slide(&theme, slide, &config, &fonts).expect("static");
        let first = render_slide_with_motion(&theme, slide, &config, &fonts, Some(0)).expect("first");
        let mid = render_slide_with_motion(&theme, slide, &config, &fonts, Some(5000)).expect("mid");
        assert_ne!(first.rgba, static_frame.rgba, "first frame differs");
        assert_ne!(mid.rgba, static_frame.rgba, "mid frame differs");
    }

}
