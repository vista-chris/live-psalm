//! Design tokens for the native Live Psalms interface.
//!
//! Mirrors `docs/design-system.md` and the original `src/index.css`: neutral
//! graphite surfaces, 1px hairline borders, one light-ink emphasis, and colour
//! reserved for state only (live red, preview steel blue, success, warning).
//! Both the original dark palette and the warm neutral light palette are
//! provided. Colour accessors read the active palette so switching themes in
//! Settings updates every screen without restarting the application.

use std::sync::atomic::{AtomicBool, Ordering};

use gpui::FontWeight;

static LIGHT: AtomicBool = AtomicBool::new(false);

/// Switch the active colour palette.
pub fn set_light(light: bool) {
    LIGHT.store(light, Ordering::Relaxed);
}

/// Whether the light palette is active.
pub fn is_light() -> bool {
    LIGHT.load(Ordering::Relaxed)
}

#[derive(Clone, Copy)]
pub struct Palette {
    pub bg: u32,
    pub card: u32,
    pub card_raised: u32,
    pub accent: u32,
    pub accent_hover: u32,
    pub border: u32,
    pub border_strong: u32,
    pub surface_monitor: u32,
    pub fg: u32,
    pub muted_fg: u32,
    pub faint_fg: u32,
    pub primary: u32,
    pub primary_fg: u32,
    pub primary_hover: u32,
    pub live: u32,
    pub live_hover: u32,
    pub preview: u32,
    pub success: u32,
    pub warning: u32,
    pub live_bg: u32,
    pub live_line: u32,
    pub preview_bg: u32,
    pub preview_line: u32,
    pub success_bg: u32,
    pub success_line: u32,
    pub warning_bg: u32,
    pub warning_line: u32,
    pub neutral_bg: u32,
}

const DARK: Palette = Palette {
    bg: 0x0e0e10,
    card: 0x151517,
    card_raised: 0x1b1b1e,
    accent: 0x28282b,
    accent_hover: 0x323237,
    border: 0x28282b,
    border_strong: 0x3a3a40,
    surface_monitor: 0x09090b,
    fg: 0xe4e4e8,
    muted_fg: 0x8d8d96,
    faint_fg: 0x64646d,
    primary: 0xeeeef1,
    primary_fg: 0x141416,
    primary_hover: 0xd9d9de,
    live: 0xd53434,
    live_hover: 0xb92e2e,
    preview: 0x628abc,
    success: 0x4a9674,
    warning: 0xce9331,
    live_bg: 0xd5343426,
    live_line: 0xd5343459,
    preview_bg: 0x628abc26,
    preview_line: 0x628abc66,
    success_bg: 0x4a967426,
    success_line: 0x4a967466,
    warning_bg: 0xce933126,
    warning_line: 0xce933166,
    neutral_bg: 0x28282b80,
};

// Warm neutral light palette derived from the original `html.light` CSS tokens.
const LIGHT_PALETTE: Palette = Palette {
    bg: 0xf8f7f5,
    card: 0xffffff,
    card_raised: 0xffffff,
    accent: 0xeae9e6,
    accent_hover: 0xe0dfdb,
    border: 0xdedee2,
    border_strong: 0xc6c6cc,
    surface_monitor: 0x09090b,
    fg: 0x1c1c21,
    muted_fg: 0x66666f,
    faint_fg: 0x92929a,
    primary: 0x212126,
    primary_fg: 0xffffff,
    primary_hover: 0x38383e,
    live: 0xbd2d2d,
    live_hover: 0xa52525,
    preview: 0x3a6a99,
    success: 0x31805c,
    warning: 0xa66a1e,
    live_bg: 0xbd2d2d26,
    live_line: 0xbd2d2d59,
    preview_bg: 0x3a6a9926,
    preview_line: 0x3a6a9966,
    success_bg: 0x31805c26,
    success_line: 0x31805c66,
    warning_bg: 0xa66a1e26,
    warning_line: 0xa66a1e66,
    neutral_bg: 0xdedee280,
};

/// Apply an alpha channel (`0x00..=0xFF`) to an opaque `0xRRGGBB` token.
pub fn alpha(color: u32, alpha: u8) -> u32 {
    ((color & 0x00ff_ffff) << 8) | u32::from(alpha)
}

pub fn palette() -> Palette {
    if is_light() {
        LIGHT_PALETTE
    } else {
        DARK
    }
}

pub fn bg() -> u32 { palette().bg }
pub fn card() -> u32 { palette().card }
pub fn card_raised() -> u32 { palette().card_raised }
pub fn accent() -> u32 { palette().accent }
pub fn accent_hover() -> u32 { palette().accent_hover }
pub fn border() -> u32 { palette().border }
pub fn border_strong() -> u32 { palette().border_strong }
pub fn surface_monitor() -> u32 { palette().surface_monitor }
pub fn fg() -> u32 { palette().fg }
pub fn muted_fg() -> u32 { palette().muted_fg }
pub fn faint_fg() -> u32 { palette().faint_fg }
pub fn primary() -> u32 { palette().primary }
pub fn primary_fg() -> u32 { palette().primary_fg }
pub fn primary_hover() -> u32 { palette().primary_hover }
pub fn live() -> u32 { palette().live }
pub fn live_hover() -> u32 { palette().live_hover }
pub fn preview() -> u32 { palette().preview }
pub fn success() -> u32 { palette().success }
pub fn warning() -> u32 { palette().warning }
pub fn live_bg() -> u32 { palette().live_bg }
pub fn live_line() -> u32 { palette().live_line }
pub fn preview_bg() -> u32 { palette().preview_bg }
pub fn preview_line() -> u32 { palette().preview_line }
pub fn success_bg() -> u32 { palette().success_bg }
pub fn success_line() -> u32 { palette().success_line }
pub fn warning_bg() -> u32 { palette().warning_bg }
pub fn warning_line() -> u32 { palette().warning_line }
pub fn neutral_bg() -> u32 { palette().neutral_bg }

// Rhythm
#[allow(dead_code)]
pub const GAP_1: f32 = 4.0;
pub const GAP_2: f32 = 8.0;
pub const GAP_3: f32 = 12.0;
pub const GAP_4: f32 = 16.0;
#[allow(dead_code)]
pub const GAP_5: f32 = 24.0;

pub const HEADER_H: f32 = 44.0;
pub const PANEL_HEADER_H: f32 = 40.0;
pub const LIBRARY_W: f32 = 280.0;
#[allow(dead_code)]
pub const INSPECTOR_W: f32 = 320.0;
pub const STATUS_W: f32 = 300.0;

// Restored Live Psalms shell geometry.
pub const SHELL_HEADER_H: f32 = 48.0;
pub const SHELL_LIBRARY_W: f32 = 300.0;
pub const SHELL_SERVICE_W: f32 = 292.0;
pub const SHELL_FOOTER_H: f32 = 56.0;
pub const SHELL_PANEL_HEADER_H: f32 = 44.0;
pub const SHELL_MONITOR_ROW_H: f32 = 218.0;
pub const SHELL_MONITOR_H: f32 = 141.0;

// Typography
pub const TEXT_2XS: f32 = 10.0;
pub const TEXT_XS: f32 = 11.0;
pub const TEXT_SM: f32 = 12.0;
pub const TEXT_BASE: f32 = 13.0;
#[allow(dead_code)]
pub const TEXT_LG: f32 = 15.0;

pub const WEIGHT_MEDIUM: FontWeight = FontWeight::MEDIUM;
pub const WEIGHT_SEMIBOLD: FontWeight = FontWeight::SEMIBOLD;
