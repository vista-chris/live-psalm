//! Transition compositing for Programme frames.
//!
//! Six transitions are supported, matching the legacy operator UI keyframes
//! (`src/index.css`):
//!
//! | Kind | Behaviour |
//! |------|-----------|
//! | `Cut` | Immediate incoming frame, no blend. |
//! | `Fade` | Outgoing dips to black over `0..0.5`, incoming rises from black over `0.5..1`. |
//! | `Dissolve` | Direct crossfade between outgoing and incoming. |
//! | `Wipe` | Incoming is revealed left-to-right (`x < progress * width`). |
//! | `Slide` | Outgoing slides left while incoming enters from the right (seamless tiling). |
//! | `Zoom` | Outgoing scales `1.0 → 1.08` while fading out; incoming scales `0.94 → 1.0` while fading in. |
//!
//! All functions operate on premultiplied RGBA `tiny_skia::Pixmap`s of equal
//! dimensions and return a new pixmap. Frames are blended over opaque black so
//! Programme output is always opaque, even at the fade midpoint.

use tiny_skia::{Color, FilterQuality, Pixmap, PixmapPaint, Transform};

use crate::scene::model::TransitionKind;

/// Blend `outgoing` and `incoming` at linear `progress` (`0.0..=1.0`).
///
/// The returned pixmap has the same dimensions as the inputs. If the inputs
/// somehow differ in size, a black frame of the outgoing size is returned.
pub fn blend_transition(
    outgoing: &Pixmap,
    incoming: &Pixmap,
    kind: TransitionKind,
    progress: f32,
) -> Pixmap {
    let progress = progress.clamp(0.0, 1.0);
    if progress >= 1.0 || kind == TransitionKind::Cut {
        return incoming.clone();
    }
    if progress <= 0.0 {
        return outgoing.clone();
    }
    if outgoing.width() != incoming.width() || outgoing.height() != incoming.height() {
        return Pixmap::new(outgoing.width(), outgoing.height()).unwrap_or_else(empty_pixmap);
    }
    match kind {
        TransitionKind::Cut => incoming.clone(),
        TransitionKind::Fade => blend_fade(outgoing, incoming, progress),
        TransitionKind::Dissolve => blend_dissolve(outgoing, incoming, progress),
        TransitionKind::Wipe => blend_wipe(outgoing, incoming, progress),
        TransitionKind::Slide => blend_slide(outgoing, incoming, progress),
        TransitionKind::Zoom => blend_zoom(outgoing, incoming, progress),
    }
}

fn empty_pixmap() -> Pixmap {
    // `Pixmap::new(0, 0)` is invalid; a 1x1 transparent pixmap is the only
    // reachable fallback for degenerate inputs.
    Pixmap::new(1, 1).expect("1x1 pixmap allocation cannot fail")
}

fn blend_fade(outgoing: &Pixmap, incoming: &Pixmap, progress: f32) -> Pixmap {
    let out_opacity = (1.0 - 2.0 * progress).clamp(0.0, 1.0);
    let in_opacity = (2.0 * progress - 1.0).clamp(0.0, 1.0);
    blend_weighted_rgb(outgoing, incoming, out_opacity, in_opacity)
}

fn blend_dissolve(outgoing: &Pixmap, incoming: &Pixmap, progress: f32) -> Pixmap {
    blend_weighted_rgb(outgoing, incoming, 1.0 - progress, progress)
}

/// Weighted sum of two premultiplied frames composited over opaque black.
fn blend_weighted_rgb(
    outgoing: &Pixmap,
    incoming: &Pixmap,
    out_weight: f32,
    in_weight: f32,
) -> Pixmap {
    let (w, h) = (outgoing.width(), outgoing.height());
    let Some(mut result) = Pixmap::new(w, h) else {
        return empty_pixmap();
    };
    let out_data = outgoing.data();
    let in_data = incoming.data();
    let dst = result.data_mut();
    let ow = (out_weight.clamp(0.0, 1.0) * 256.0).round() as u32;
    let iw = (in_weight.clamp(0.0, 1.0) * 256.0).round() as u32;
    for i in (0..dst.len()).step_by(4) {
        // Inputs are premultiplied RGBA; weighting premultiplied bytes over a
        // black stage is equivalent to compositing at reduced opacity.
        let r = (out_data[i] as u32 * ow + in_data[i] as u32 * iw) >> 8;
        let g = (out_data[i + 1] as u32 * ow + in_data[i + 1] as u32 * iw) >> 8;
        let b = (out_data[i + 2] as u32 * ow + in_data[i + 2] as u32 * iw) >> 8;
        dst[i] = r.min(255) as u8;
        dst[i + 1] = g.min(255) as u8;
        dst[i + 2] = b.min(255) as u8;
        dst[i + 3] = 255;
    }
    result
}

fn blend_wipe(outgoing: &Pixmap, incoming: &Pixmap, progress: f32) -> Pixmap {
    let (w, h) = (outgoing.width(), outgoing.height());
    let Some(mut result) = Pixmap::new(w, h) else {
        return empty_pixmap();
    };
    let split_x = ((progress * w as f32).round() as u32).min(w) as usize;
    let row_bytes = w as usize * 4;
    let split_bytes = split_x * 4;
    let out_data = outgoing.data();
    let in_data = incoming.data();
    let dst = result.data_mut();
    for y in 0..h as usize {
        let start = y * row_bytes;
        let dst_row = &mut dst[start..start + row_bytes];
        let out_row = &out_data[start..start + row_bytes];
        let in_row = &in_data[start..start + row_bytes];
        dst_row[..split_bytes].copy_from_slice(&in_row[..split_bytes]);
        dst_row[split_bytes..].copy_from_slice(&out_row[split_bytes..]);
        // Ensure the output is opaque even when both inputs had alpha < 1.
        for px in dst_row.chunks_exact_mut(4) {
            px[3] = 255;
        }
    }
    result
}

fn blend_slide(outgoing: &Pixmap, incoming: &Pixmap, progress: f32) -> Pixmap {
    let (w, h) = (outgoing.width(), outgoing.height());
    let Some(mut result) = Pixmap::new(w, h) else {
        return empty_pixmap();
    };
    let width = w as usize;
    // Amount of the frame width the incoming scene has slid in from the right.
    let incoming_w = ((progress * width as f32).round() as usize).min(width);
    let outgoing_w = width - incoming_w;
    let row_bytes = width * 4;
    let out_data = outgoing.data();
    let in_data = incoming.data();
    let dst = result.data_mut();
    for y in 0..h as usize {
        let start = y * row_bytes;
        let dst_row = &mut dst[start..start + row_bytes];
        let out_row = &out_data[start..start + row_bytes];
        let in_row = &in_data[start..start + row_bytes];
        // Outgoing translated left by progress*W: its right portion occupies
        // the left side of the output.
        if outgoing_w > 0 {
            dst_row[..outgoing_w * 4].copy_from_slice(&out_row[incoming_w * 4..]);
        }
        // Incoming translated from +W to 0: its left portion enters on the right.
        if incoming_w > 0 {
            dst_row[outgoing_w * 4..].copy_from_slice(&in_row[..incoming_w * 4]);
        }
        for px in dst_row.chunks_exact_mut(4) {
            px[3] = 255;
        }
    }
    result
}

fn blend_zoom(outgoing: &Pixmap, incoming: &Pixmap, progress: f32) -> Pixmap {
    let (w, h) = (outgoing.width(), outgoing.height());
    let Some(mut result) = Pixmap::new(w, h) else {
        return empty_pixmap();
    };
    // Programme output is opaque; zoom scales over a black stage.
    result.fill(Color::from_rgba8(0, 0, 0, 255));
    let cx = w as f32 / 2.0;
    let cy = h as f32 / 2.0;
    let out_scale = 1.0 + 0.08 * progress;
    let in_scale = 0.94 + 0.06 * progress;
    let out_paint = PixmapPaint {
        opacity: (1.0 - progress).clamp(0.0, 1.0),
        quality: FilterQuality::Bilinear,
        ..PixmapPaint::default()
    };
    result.draw_pixmap(
        0,
        0,
        outgoing.as_ref(),
        &out_paint,
        scale_around(cx, cy, out_scale),
        None,
    );
    let in_paint = PixmapPaint {
        opacity: progress.clamp(0.0, 1.0),
        quality: FilterQuality::Bilinear,
        ..PixmapPaint::default()
    };
    result.draw_pixmap(
        0,
        0,
        incoming.as_ref(),
        &in_paint,
        scale_around(cx, cy, in_scale),
        None,
    );
    result
}

fn scale_around(cx: f32, cy: f32, scale: f32) -> Transform {
    Transform::from_translate(cx, cy)
        .pre_scale(scale, scale)
        .pre_translate(-cx, -cy)
}

#[cfg(test)]
mod tests {
    use super::*;
    use tiny_skia::Color;

    fn solid(w: u32, h: u32, r: u8, g: u8, b: u8) -> Pixmap {
        let mut p = Pixmap::new(w, h).unwrap();
        p.fill(Color::from_rgba8(r, g, b, 255));
        p
    }

    #[test]
    fn cut_and_endpoints_return_exact_frames() {
        let a = solid(8, 4, 255, 0, 0);
        let b = solid(8, 4, 0, 0, 255);
        for kind in TransitionKind::ALL {
            let at_zero = blend_transition(&a, &b, kind, 0.0);
            if kind == TransitionKind::Cut {
                assert_eq!(at_zero.data(), b.data());
            } else {
                assert_eq!(at_zero.data(), a.data());
            }
            let at_one = blend_transition(&a, &b, kind, 1.0);
            assert_eq!(at_one.data(), b.data());
        }
        assert_eq!(
            blend_transition(&a, &b, TransitionKind::Cut, 0.4).data(),
            b.data()
        );
    }

    #[test]
    fn fade_dips_through_black_at_midpoint() {
        let a = solid(4, 2, 255, 0, 0);
        let b = solid(4, 2, 0, 0, 255);
        let quarter = blend_transition(&a, &b, TransitionKind::Fade, 0.25);
        let mid = blend_transition(&a, &b, TransitionKind::Fade, 0.5);
        let three_quarter = blend_transition(&a, &b, TransitionKind::Fade, 0.75);
        assert!(
            mid.pixels()
                .iter()
                .all(|p| p.red() == 0 && p.green() == 0 && p.blue() == 0)
        );
        assert_eq!(mid.pixels()[0].alpha(), 255);
        assert!(quarter.pixels()[0].red() > 100 && quarter.pixels()[0].blue() == 0);
        assert!(three_quarter.pixels()[0].blue() > 100 && three_quarter.pixels()[0].red() == 0);
        // Never fully transparent.
        for p in 0..=20 {
            let f = blend_transition(&a, &b, TransitionKind::Fade, p as f32 / 20.0);
            assert!(f.pixels().iter().all(|px| px.alpha() == 255));
        }
    }

    #[test]
    fn dissolve_crossfades_without_black_midpoint() {
        let a = solid(4, 2, 255, 0, 0);
        let b = solid(4, 2, 0, 0, 255);
        let mid = blend_transition(&a, &b, TransitionKind::Dissolve, 0.5);
        let px = mid.pixels()[0];
        assert!(px.red() > 100 && px.blue() > 100);
        assert_eq!(px.alpha(), 255);
    }

    #[test]
    fn wipe_reveals_incoming_left_to_right() {
        let a = solid(10, 2, 255, 0, 0);
        let b = solid(10, 2, 0, 0, 255);
        let half = blend_transition(&a, &b, TransitionKind::Wipe, 0.5);
        let px = half.pixels();
        assert_eq!(px[0].blue(), 255, "left edge reveals incoming");
        assert_eq!(px[9].red(), 255, "right edge still outgoing");
    }

    #[test]
    fn slide_moves_outgoing_left_and_incoming_from_right_without_gaps() {
        let a = solid(10, 2, 255, 0, 0);
        let b = solid(10, 2, 0, 0, 255);
        let half = blend_transition(&a, &b, TransitionKind::Slide, 0.5);
        let px = half.pixels();
        assert_eq!(px[0].red(), 255, "left half is outgoing");
        assert_eq!(px[4].red(), 255);
        assert_eq!(px[5].blue(), 255, "right half is incoming");
        assert_eq!(px[9].blue(), 255);
        let quarter = blend_transition(&a, &b, TransitionKind::Slide, 0.25);
        assert_eq!(quarter.pixels()[6].red(), 255);
        assert_eq!(quarter.pixels()[7].blue(), 255);
    }

    #[test]
    fn zoom_is_never_black_or_transparent() {
        let a = solid(16, 8, 255, 0, 0);
        let b = solid(16, 8, 0, 0, 255);
        for step in 1..20 {
            let frame = blend_transition(&a, &b, TransitionKind::Zoom, step as f32 / 20.0);
            let total: u64 = frame
                .pixels()
                .iter()
                .map(|p| p.red() as u64 + p.green() as u64 + p.blue() as u64)
                .sum();
            assert!(total > 0, "zoom frame at step {step} must not be black");
            assert!(frame.pixels().iter().all(|p| p.alpha() == 255));
        }
    }
}
