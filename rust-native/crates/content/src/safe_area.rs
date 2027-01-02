//! Broadcast-safe slide margins (myPresenter-compatible percentages).

use serde::{Deserialize, Serialize};

pub const SAFE_AREA_MIN_PERCENT: f32 = 0.0;
pub const SAFE_AREA_MAX_PERCENT: f32 = 45.0;
pub const SAFE_AREA_DEFAULT_PERCENT: f32 = 5.0;

/// Broadcast-safe margins as percentages of the 1920×1080 frame.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SafeAreaMargins {
    #[serde(default = "default_margin")]
    pub top: f32,
    #[serde(default = "default_margin")]
    pub right: f32,
    #[serde(default = "default_margin")]
    pub bottom: f32,
    #[serde(default = "default_margin")]
    pub left: f32,
}

const fn default_margin() -> f32 {
    SAFE_AREA_DEFAULT_PERCENT
}

impl Default for SafeAreaMargins {
    fn default() -> Self {
        Self {
            top: default_margin(),
            right: default_margin(),
            bottom: default_margin(),
            left: default_margin(),
        }
    }
}

fn clamp_margin(value: f32) -> f32 {
    if value.is_finite() {
        value.clamp(SAFE_AREA_MIN_PERCENT, SAFE_AREA_MAX_PERCENT)
    } else {
        SAFE_AREA_DEFAULT_PERCENT
    }
}

impl SafeAreaMargins {
    pub fn normalized(self) -> Self {
        Self {
            top: clamp_margin(self.top),
            right: clamp_margin(self.right),
            bottom: clamp_margin(self.bottom),
            left: clamp_margin(self.left),
        }
    }

    pub fn is_default(self) -> bool {
        let value = self.normalized();
        (value.top - SAFE_AREA_DEFAULT_PERCENT).abs() < 1e-4
            && (value.right - SAFE_AREA_DEFAULT_PERCENT).abs() < 1e-4
            && (value.bottom - SAFE_AREA_DEFAULT_PERCENT).abs() < 1e-4
            && (value.left - SAFE_AREA_DEFAULT_PERCENT).abs() < 1e-4
    }

    /// Padding in canonical 1920×1080 design pixels.
    pub fn design_padding(self) -> (f32, f32, f32, f32) {
        let value = self.normalized();
        (
            ((value.top / 100.0) * 1080.0 * 100.0).round() / 100.0,
            ((value.right / 100.0) * 1920.0 * 100.0).round() / 100.0,
            ((value.bottom / 100.0) * 1080.0 * 100.0).round() / 100.0,
            ((value.left / 100.0) * 1920.0 * 100.0).round() / 100.0,
        )
    }

    pub fn validate(self) -> Result<(), String> {
        for (label, value) in [
            ("top", self.top),
            ("right", self.right),
            ("bottom", self.bottom),
            ("left", self.left),
        ] {
            if !value.is_finite() || !(SAFE_AREA_MIN_PERCENT..=SAFE_AREA_MAX_PERCENT).contains(&value)
            {
                return Err(format!("safe-area {label} margin must be between 0 and 45%"));
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn margins_clamp_and_convert_to_design_padding() {
        let margins = SafeAreaMargins {
            top: 99.0,
            right: -5.0,
            bottom: 4.0,
            left: 10.0,
        }
        .normalized();
        assert_eq!((margins.top, margins.right, margins.bottom, margins.left), (45.0, 0.0, 4.0, 10.0));
        let (top, right, bottom, left) = SafeAreaMargins::default().design_padding();
        assert!((top - 54.0).abs() < 0.01);
        assert!((bottom - 54.0).abs() < 0.01);
        assert!((right - 96.0).abs() < 0.01);
        assert!((left - 96.0).abs() < 0.01);
        assert!(SafeAreaMargins::default().is_default());
    }
}
