//! Display enumeration contract.

use serde::{Deserialize, Serialize};

/// One physical or virtual display.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DisplayInfo {
    /// Stable platform identifier.
    pub id: String,
    /// Human-readable display name.
    pub name: String,
    /// Width in physical pixels.
    pub width: u32,
    /// Height in physical pixels.
    pub height: u32,
    /// Left edge of the display in the platform's virtual desktop coordinates.
    pub x: i32,
    /// Top edge of the display in the platform's virtual desktop coordinates.
    pub y: i32,
    /// UI scale factor when the platform reports one.
    pub scale_factor: Option<f32>,
    /// Whether this is the primary display.
    pub primary: bool,
}
