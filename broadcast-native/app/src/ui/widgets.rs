//! Shared visual widgets: real rendered-frame conversion for GPUI monitors and
//! the editor canvas, plus formatting helpers.

use std::sync::Arc;

use broadcast_core::compositor::ComposedFrame;
use gpui::RenderImage;

/// Convert a composed RGBA8 frame into a GPUI [`RenderImage`].
///
/// GPUI uploads images with swapped red/blue channels; the renderer's canonical
/// output is straight-alpha RGBA8, so this copies the frame once into a BGRA
/// buffer at the requested display resolution. Monitor views render at their
/// on-screen size (~352x198) so this conversion never dominates UI frame time;
/// authoritative Programme output continues to use full output resolution.
pub fn frame_image(frame: &ComposedFrame) -> Result<Arc<RenderImage>, String> {
    let (width, height, bytes) = frame
        .rgba()
        .ok_or_else(|| "compositor produced no pixel buffer".to_string())?;
    if bytes.len() != width as usize * height as usize * 4 {
        return Err("compositor frame buffer has an unexpected length".into());
    }
    let mut bgra = Vec::with_capacity(bytes.len());
    for pixel in bytes.chunks_exact(4) {
        bgra.push(pixel[2]);
        bgra.push(pixel[1]);
        bgra.push(pixel[0]);
        bgra.push(pixel[3]);
    }
    let buffer = image::RgbaImage::from_raw(width, height, bgra)
        .ok_or_else(|| "could not build display image from frame".to_string())?;
    Ok(Arc::new(RenderImage::new(vec![image::Frame::new(buffer)])))
}

/// Compact percentage formatting for audio gains.
pub fn percent(gain: f32) -> String {
    format!("{:.0}%", gain * 100.0)
}

/// Convert raw RGBA frame pixels into a GPUI [`RenderImage`].
pub fn raw_frame_image(width: u32, height: u32, bytes: &[u8]) -> Result<Arc<RenderImage>, String> {
    if bytes.len() != width as usize * height as usize * 4 {
        return Err("frame buffer has an unexpected length".into());
    }
    let mut bgra = Vec::with_capacity(bytes.len());
    for pixel in bytes.chunks_exact(4) {
        bgra.push(pixel[2]);
        bgra.push(pixel[1]);
        bgra.push(pixel[0]);
        bgra.push(pixel[3]);
    }
    let buffer = image::RgbaImage::from_raw(width, height, bgra)
        .ok_or_else(|| "could not build display image from frame".to_string())?;
    Ok(Arc::new(RenderImage::new(vec![image::Frame::new(buffer)])))
}

/// Convert a native presentation renderer frame into a GPUI [`RenderImage`].
pub fn render_frame_image(frame: &render::RenderFrame) -> Result<Arc<RenderImage>, String> {
    if frame.rgba.len() != frame.width as usize * frame.height as usize * 4 {
        return Err("render frame buffer has an unexpected length".into());
    }
    let mut bgra = Vec::with_capacity(frame.rgba.len());
    for pixel in frame.rgba.chunks_exact(4) {
        bgra.push(pixel[2]);
        bgra.push(pixel[1]);
        bgra.push(pixel[0]);
        bgra.push(pixel[3]);
    }
    let buffer = image::RgbaImage::from_raw(frame.width, frame.height, bgra)
        .ok_or_else(|| "could not build display image from rendered frame".to_string())?;
    Ok(Arc::new(RenderImage::new(vec![image::Frame::new(buffer)])))
}
