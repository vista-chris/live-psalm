//! Media device enumeration contract.

use serde::{Deserialize, Serialize};

/// Kind of native media device.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DeviceKind {
    /// Microphone or line input.
    AudioInput,
    /// Speakers or headphones.
    AudioOutput,
    /// Camera, capture card or virtual video source.
    VideoInput,
}

/// One native media device.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeviceInfo {
    /// Stable platform identifier.
    pub id: String,
    /// Human-readable device name.
    pub name: String,
    /// Device category.
    pub kind: DeviceKind,
}
