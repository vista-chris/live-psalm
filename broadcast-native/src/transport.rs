//! Output transport contract.
//!
//! A Phase 2 implementation will push encoded packets to RTMP/RTMPS/SRT.
//! Phase 1 ships only [`crate::mock::MockTransport`], labelled as mock both in
//! its name and via [`OutputTransport::is_mock`].

use crate::config::{Destination, ValidatedStreamSettings};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TrackKind {
    Video,
    Audio,
}

/// One encoded packet handed to a transport.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EncodedPacket {
    pub track: TrackKind,
    pub pts_ms: u64,
    pub keyframe: bool,
    pub bytes: usize,
}

impl EncodedPacket {
    pub fn video(pts_ms: u64, keyframe: bool, bytes: usize) -> Self {
        Self {
            track: TrackKind::Video,
            pts_ms,
            keyframe,
            bytes,
        }
    }

    pub fn audio(pts_ms: u64, bytes: usize) -> Self {
        Self {
            track: TrackKind::Audio,
            pts_ms,
            keyframe: true,
            bytes,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TransportError {
    AlreadyConnected,
    NotConnected,
    Rejected(String),
}

impl std::fmt::Display for TransportError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::AlreadyConnected => write!(f, "Transport is already connected."),
            Self::NotConnected => write!(f, "Transport is not connected."),
            Self::Rejected(message) => write!(f, "Transport rejected the connection: {message}"),
        }
    }
}

impl std::error::Error for TransportError {}

pub trait OutputTransport {
    /// Human-readable transport name. Mock implementations must include "mock".
    fn name(&self) -> &str;

    /// Whether this transport only simulates network delivery.
    fn is_mock(&self) -> bool;

    fn is_connected(&self) -> bool;

    fn connect(
        &mut self,
        destination: &Destination,
        settings: &ValidatedStreamSettings,
    ) -> Result<(), TransportError>;

    fn send(&mut self, packet: EncodedPacket) -> Result<(), TransportError>;

    fn close(&mut self) -> Result<(), TransportError>;

    /// Packets accepted since the last successful connect.
    fn packets_sent(&self) -> u64;
}
