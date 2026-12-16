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
    AspectRatio, Background, Color, ElementKind, HorizontalAlign, ImageFit, OutputContent,
    OutputPlan, OutputResolution, PresentationSlide, TextElement, TextStyle, Theme, Transition,
    TransitionKind, VerticalAlign,
};
use fonts::Fonts;
use image::RgbaImage;
use thiserror::Error;
use tiny_skia::{
    FillRule, IntSize, LinearGradient, Paint, PathBuilder, Pixmap, PixmapPaint, Point, Rect,
    SpreadMode, Transform,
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

fn draw_background(
    canvas: &mut Pixmap,
    background: &Background,
    theme: &Theme,
    cache: &mut ImageCache,
) -> Result<(), RenderError> {
    let background = match background {
        Background::Theme => &theme.background,
        other => other,
    };
    let width = canvas.width() as f32;
    let height = canvas.height() as f32;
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
            let image = cache.load(source)?;
            fill_image(canvas, image.as_ref(), *fit, 1.0);
            if let Some(overlay) = overlay {
                fill_rect_solid(canvas, 0.0, 0.0, width, height, *overlay, 1.0);
            }
        }
        Background::Theme => fill_solid(canvas, Color::rgb(18, 22, 28)),
    }
    Ok(())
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

fn line_height(style: &TextStyle) -> f32 {
    style.font_size * style.line_height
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

/// Blend one glyph coverage sample into a premultiplied layer.
fn blend_glyph_pixel(layer: &mut Pixmap, x: i32, y: i32, alpha: f32, color: Color) {
    if x < 0 || y < 0 {
        return;
    }
    let (width, height) = (layer.width() as i32, layer.height() as i32);
    if x >= width || y >= height {
        return;
    }
    let pixel_alpha = (alpha.clamp(0.0, 1.0) * f32::from(color.a) / 255.0).clamp(0.0, 1.0);
    if pixel_alpha <= 0.0 {
        return;
    }
    let index = ((y * width + x) * 4) as usize;
    let data = layer.data_mut();
    let dst_r = f32::from(data[index]);
    let dst_g = f32::from(data[index + 1]);
    let dst_b = f32::from(data[index + 2]);
    let dst_a = f32::from(data[index + 3]) / 255.0;
    let inv = 1.0 - pixel_alpha;
    let out_a = pixel_alpha + dst_a * inv;
    if out_a <= 0.0 {
        return;
    }
    data[index] = ((f32::from(color.r) * pixel_alpha + dst_r * inv) / out_a)
        .round()
        .clamp(0.0, 255.0) as u8;
    data[index + 1] = ((f32::from(color.g) * pixel_alpha + dst_g * inv) / out_a)
        .round()
        .clamp(0.0, 255.0) as u8;
    data[index + 2] = ((f32::from(color.b) * pixel_alpha + dst_b * inv) / out_a)
        .round()
        .clamp(0.0, 255.0) as u8;
    data[index + 3] = (out_a * 255.0).round().clamp(0.0, 255.0) as u8;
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
) {
    let scaled = font.as_scaled(scale);
    for ((line, &x_start), &baseline) in lines.iter().zip(x_positions.iter()).zip(baselines.iter())
    {
        let mut cursor = x_start + offset_x;
        for character in line.chars() {
            let glyph_id = font.glyph_id(character);
            let advance = scaled.h_advance(glyph_id);
            if character != ' ' {
                let glyph = glyph_id
                    .with_scale_and_position(scale, ab_glyph::point(cursor, baseline + offset_y));
                if let Some(outlined) = font.outline_glyph(glyph) {
                    let bounds = outlined.px_bounds();
                    outlined.draw(|gx, gy, coverage| {
                        let px = bounds.min.x.round() as i32 + gx as i32;
                        let py = bounds.min.y.round() as i32 + gy as i32;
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
    let font_size = (text.style.font_size * scale_factor).max(1.0);
    let (font, synthetic_bold, _synthetic_italic) =
        fonts.resolve(&text.style.font_family, text.style.bold, text.style.italic)?;
    let scale = PxScale::from(font_size);
    let letter_spacing = text.style.letter_spacing * scale_factor;
    let padding = scale_factor.max(1.0);
    let available_width = (width as f32 - padding * 2.0).max(1.0);
    let lines = wrap_text(&font, scale, &text.content, available_width, letter_spacing);
    let line_height = line_height(&text.style) * scale_factor;
    let font_ascent = font.as_scaled(scale).ascent();
    let total_height = lines.len() as f32 * line_height;
    let top = match text.style.vertical_align {
        VerticalAlign::Top => padding,
        VerticalAlign::Middle => ((height as f32 - total_height) / 2.0).max(0.0),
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
        );
    }
    let _ = total_height;
    Ok(layer)
}

fn render_image_layer(
    source: &str,
    pixel_width: u32,
    pixel_height: u32,
    fit: ImageFit,
    opacity: f32,
    cache: &mut ImageCache,
) -> Result<Pixmap, RenderError> {
    let width = pixel_width.max(1);
    let height = pixel_height.max(1);
    let mut layer = Pixmap::new(width, height)
        .ok_or_else(|| RenderError::Invalid("image layer dimensions overflow".to_owned()))?;
    let image = cache.load(source)?;
    fill_image(&mut layer, image.as_ref(), fit, opacity);
    Ok(layer)
}

fn render_video_layer(
    source: &str,
    poster: Option<&str>,
    pixel_width: u32,
    pixel_height: u32,
    fonts: &Fonts,
    cache: &mut ImageCache,
) -> Result<Pixmap, RenderError> {
    let width = pixel_width.max(1);
    let height = pixel_height.max(1);
    let mut layer = Pixmap::new(width, height)
        .ok_or_else(|| RenderError::Invalid("video layer dimensions overflow".to_owned()))?;
    fill_solid(&mut layer, Color::rgb(12, 16, 22));
    if let Some(poster) = poster
        && let Ok(image) = cache.load(poster)
    {
        fill_image(&mut layer, image.as_ref(), ImageFit::Cover, 0.55);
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
        let mut paint = Paint::default();
        paint.set_color(sk_color(Color::WHITE));
        paint.anti_alias = true;
        layer.fill_path(
            &path,
            &paint,
            FillRule::Winding,
            Transform::identity(),
            None,
        );
    }
    let label = format!(
        "Video reference\n{}",
        std::path::Path::new(source)
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or(source)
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
    Ok(layer)
}

fn render_element_layer(
    element: &content::Element,
    pixel_width: u32,
    pixel_height: u32,
    scale_y: f32,
    fonts: &Fonts,
    cache: &mut ImageCache,
) -> Result<Option<Pixmap>, RenderError> {
    match &element.kind {
        ElementKind::Text(text) => Ok(Some(render_text_layer(
            text,
            pixel_width,
            pixel_height,
            scale_y,
            fonts,
        )?)),
        ElementKind::Image(image) => Ok(Some(render_image_layer(
            &image.source,
            pixel_width,
            pixel_height,
            image.fit,
            1.0,
            cache,
        )?)),
        ElementKind::Video(video) => Ok(Some(render_video_layer(
            &video.source,
            video.poster.as_deref(),
            pixel_width,
            pixel_height,
            fonts,
            cache,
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
    let pixmap = render_slide_pixmap(theme, slide, config, fonts)?;
    Ok(RenderFrame::from_premultiplied(&pixmap))
}

fn render_slide_pixmap(
    theme: &Theme,
    slide: &PresentationSlide,
    config: &RenderConfig,
    fonts: &Fonts,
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
    draw_background(&mut slide_pixmap, &slide.background, theme, &mut cache)?;
    let scale_x = layout.viewport_width as f32 / content::presentation::SLIDE_WIDTH;
    let scale_y = layout.viewport_height as f32 / content::presentation::SLIDE_HEIGHT;
    for element in &slide.elements {
        if !element.visible || element.opacity <= 0.0 {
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
    if !progress.is_finite() {
        return Err(RenderError::Invalid(
            "transition progress must be finite".to_owned(),
        ));
    }
    let progress = progress.clamp(0.0, 1.0);
    if progress >= 1.0 || transition.kind == TransitionKind::None {
        return render_slide(theme, to, config, fonts);
    }
    let Some(from) = from else {
        return render_slide(theme, to, config, fonts);
    };
    if progress <= 0.0 {
        return render_slide(theme, from, config, fonts);
    }
    let left = render_slide(theme, from, config, fonts)?;
    let right = render_slide(theme, to, config, fonts)?;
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
    let preview = render_slide_pixmap(theme, slide, &preview_config, fonts)?;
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

    #[test]
    fn render_slide_produces_correctly_sized_opaque_frame() {
        let fonts = Fonts::embedded_only();
        let theme = &builtin_themes()[0];
        let slide = slide_with_text();
        let frame = render_slide(theme, &slide, &RenderConfig::hd(), &fonts).expect("render");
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
        let theme = &builtin_themes()[0];
        let slide = PresentationSlide::new("Blank");
        let frame = render_slide(theme, &slide, &RenderConfig::hd(), &fonts).expect("render");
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
}
