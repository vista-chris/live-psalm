//! Clearly-labelled mock adapters for Phase 1.
//!
//! Nothing in this module touches a real camera, microphone, screen, NDI
//! receiver, compositor GPU, encoder, network socket or file. Every label and
//! diagnostic flag says so explicitly. UI copy must keep the word "mock" (or
//! "simulated") visible wherever these values are shown.

use crate::config::{Destination, ValidatedStreamSettings};
use crate::transport::{EncodedPacket, OutputTransport, TransportError};

pub const MOCK_ADAPTERS_NOTE: &str = "CPU software compositor and native media engines are active. Phase 4 encoding, RTMP/RTMPS streaming and local recording use supervised FFmpeg; Phase 5/6 network displays, credential vault/audit, X11 capture, optional Chrome Browser sources and NDI receive are native (NDI unavailable when its runtime is missing). Legacy Phase 1 transport/session helpers remain test-only compatibility APIs and are not shown in the production operator UI.";

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MockDevice {
    pub id: String,
    pub name: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MockMediaAsset {
    pub id: String,
    pub name: String,
    pub kind: String,
}

/// In-memory device/media catalogue used by the scene editor, mixer and source
/// pickers until real discovery adapters exist.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MockDeviceCatalog {
    pub cameras: Vec<MockDevice>,
    pub microphones: Vec<MockDevice>,
    pub displays: Vec<MockDevice>,
    pub windows: Vec<MockDevice>,
    pub ndi_sources: Vec<MockDevice>,
    pub media_assets: Vec<MockMediaAsset>,
}

impl MockDeviceCatalog {
    pub fn is_mock(&self) -> bool {
        true
    }

    pub fn label(&self) -> &'static str {
        "Mock device catalogue (no hardware discovery)"
    }

    fn device(id: &str, name: &str) -> MockDevice {
        MockDevice {
            id: id.to_string(),
            name: format!("{name} (mock)"),
        }
    }

    /// Find a display name for a logical source id such as a camera or
    /// microphone, if it is in the mock catalogue.
    pub fn device_name(&self, id: &str) -> Option<&str> {
        self.cameras
            .iter()
            .chain(self.microphones.iter())
            .chain(self.displays.iter())
            .chain(self.windows.iter())
            .chain(self.ndi_sources.iter())
            .find(|device| device.id == id)
            .map(|device| device.name.as_str())
    }
}

impl Default for MockDeviceCatalog {
    fn default() -> Self {
        Self {
            cameras: vec![
                Self::device("mock-cam-1", "Camera 1"),
                Self::device("mock-cam-2", "Camera 2 (PTZ)"),
            ],
            microphones: vec![
                Self::device("mock-mic-1", "Microphone 1 (USB)"),
                Self::device("mock-mic-2", "Line input 2"),
            ],
            displays: vec![
                Self::device("mock-display-1", "Display 1 · 1920×1080"),
                Self::device("mock-display-2", "Display 2 · 1280×720"),
            ],
            windows: vec![
                Self::device("mock-window-1", "Window · Live Psalm"),
                Self::device("mock-window-2", "Window · Slides"),
            ],
            ndi_sources: vec![
                Self::device("mock-ndi-1", "NDI · Stage Camera"),
                Self::device("mock-ndi-2", "NDI · Lyrics Laptop"),
            ],
            media_assets: vec![
                MockMediaAsset {
                    id: "mock-media-1".into(),
                    name: "Countdown loop (mock)".into(),
                    kind: "video".into(),
                },
                MockMediaAsset {
                    id: "mock-media-2".into(),
                    name: "Welcome loop (mock)".into(),
                    kind: "video".into(),
                },
                MockMediaAsset {
                    id: "mock-media-3".into(),
                    name: "Announcement background (mock)".into(),
                    kind: "image".into(),
                },
            ],
        }
    }
}

/// In-memory transport that validates lifecycle and counts packets but never
/// opens a socket. Its name includes "mock" and `is_mock()` returns true.
#[derive(Clone, Debug)]
pub struct MockTransport {
    connected: bool,
    packets_sent: u64,
    connect_count: u64,
    close_count: u64,
    last_destination_id: Option<String>,
    last_settings: Option<ValidatedStreamSettings>,
    next_connect_error: Option<String>,
}

impl Default for MockTransport {
    fn default() -> Self {
        Self::new()
    }
}

impl MockTransport {
    pub fn new() -> Self {
        Self {
            connected: false,
            packets_sent: 0,
            connect_count: 0,
            close_count: 0,
            last_destination_id: None,
            last_settings: None,
            next_connect_error: None,
        }
    }

    pub fn connect_count(&self) -> u64 {
        self.connect_count
    }

    pub fn close_count(&self) -> u64 {
        self.close_count
    }

    pub fn last_destination_id(&self) -> Option<&str> {
        self.last_destination_id.as_deref()
    }

    pub fn last_settings(&self) -> Option<&ValidatedStreamSettings> {
        self.last_settings.as_ref()
    }

    /// Test hook: make the next `connect` fail with `message` (once).
    pub fn fail_next_connect(&mut self, message: impl Into<String>) {
        self.next_connect_error = Some(message.into());
    }

    /// Simulate the network dropping while connected so callers can exercise
    /// the reconnecting state without a real transport.
    pub fn simulate_drop(&mut self) -> bool {
        if self.connected {
            self.connected = false;
            true
        } else {
            false
        }
    }
}

impl OutputTransport for MockTransport {
    fn name(&self) -> &str {
        "Mock transport (no network)"
    }

    fn is_mock(&self) -> bool {
        true
    }

    fn is_connected(&self) -> bool {
        self.connected
    }

    fn connect(
        &mut self,
        destination: &Destination,
        settings: &ValidatedStreamSettings,
    ) -> Result<(), TransportError> {
        if self.connected {
            return Err(TransportError::AlreadyConnected);
        }
        if let Some(message) = self.next_connect_error.take() {
            return Err(TransportError::Rejected(message));
        }
        self.connected = true;
        self.packets_sent = 0;
        self.connect_count += 1;
        self.last_destination_id = Some(destination.id.clone());
        self.last_settings = Some(settings.clone());
        Ok(())
    }

    fn send(&mut self, packet: EncodedPacket) -> Result<(), TransportError> {
        if !self.connected {
            return Err(TransportError::NotConnected);
        }
        // Keep the packet argument meaningful for validation without allocating
        // network buffers.
        let _ = (packet.track, packet.pts_ms, packet.keyframe, packet.bytes);
        self.packets_sent += 1;
        Ok(())
    }

    fn close(&mut self) -> Result<(), TransportError> {
        if self.connected {
            self.connected = false;
            self.close_count += 1;
        }
        Ok(())
    }

    fn packets_sent(&self) -> u64 {
        self.packets_sent
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::{DestinationPlatform, StreamProtocol};

    #[test]
    fn mock_transport_lifecycle_is_labelled_and_counts_packets() {
        let mut transport = MockTransport::new();
        assert!(transport.is_mock());
        assert!(transport.name().to_ascii_lowercase().contains("mock"));
        assert!(!transport.is_connected());

        let destination = Destination::sample_youtube();
        let settings = crate::config::normalize_stream_settings("1920x1080", 30, 6000).unwrap();
        assert_eq!(
            transport.send(EncodedPacket::video(0, true, 1000)),
            Err(TransportError::NotConnected)
        );
        transport.connect(&destination, &settings).unwrap();
        assert!(transport.is_connected());
        assert_eq!(
            transport.connect(&destination, &settings),
            Err(TransportError::AlreadyConnected)
        );
        transport.send(EncodedPacket::video(0, true, 1000)).unwrap();
        transport.send(EncodedPacket::audio(33, 400)).unwrap();
        assert_eq!(transport.packets_sent(), 2);
        transport.close().unwrap();
        assert!(!transport.is_connected());
        assert_eq!(transport.packets_sent(), 2);
    }

    #[test]
    fn mock_transport_can_fail_next_connect_once() {
        let mut transport = MockTransport::new();
        let destination = Destination::new(
            "Test",
            DestinationPlatform::Custom,
            StreamProtocol::Rtmp,
            "rtmp://localhost/live",
            "key",
        );
        let settings = crate::config::normalize_stream_settings("1280x720", 30, 3000).unwrap();
        transport.fail_next_connect("simulated outage");
        assert!(matches!(
            transport.connect(&destination, &settings),
            Err(TransportError::Rejected(_))
        ));
        assert!(transport.connect(&destination, &settings).is_ok());
    }

    #[test]
    fn catalogue_is_clearly_mock() {
        let catalog = MockDeviceCatalog::default();
        assert!(catalog.is_mock());
        assert!(catalog.cameras.iter().all(|d| d.name.contains("mock")));
        assert!(catalog.microphones.iter().all(|d| d.name.contains("mock")));
        assert!(catalog.media_assets.iter().all(|a| a.name.contains("mock")));
    }
}
