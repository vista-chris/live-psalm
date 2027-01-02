//! Deterministic mock platform for automated media-engine tests.
//!
//! This is explicitly a test double, never a production device backend: test
//! code pushes PCM/video frames into active sessions and can simulate device
//! failures/recovery at exact points. Device names and the platform name carry
//! "mock" so mock tests cannot be mistaken for hardware validation.

use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use crate::media::clock::AudioFormat;
use crate::media::engine::{
    AudioCaptureRequest, AudioMonitorRequest, CameraCaptureRequest, MediaFileRequest, MediaHandle,
    MediaPlatform, MediaPlaybackControl, NdiCaptureRequest,
};
use crate::media::mixer::{ENGINE_CHANNELS, ENGINE_SAMPLE_RATE, PcmRing};
use crate::media::video::{
    AudioDeviceInfo, CameraDeviceInfo, MediaCapabilities, MediaDeviceCatalog, MediaFrameStore,
    NdiReceiveConfig, V4L2_PIX_FMT_YUYV, VideoDirection, VideoFormat, VideoFrame,
};

#[derive(Clone)]
struct MockCameraSession {
    device_id: String,
    store: Arc<MediaFrameStore>,
    status: Arc<crate::media::engine::MediaThreadStatus>,
    requested_width: u32,
    requested_height: u32,
    requested_fps: u32,
    frames_published: Arc<AtomicU64>,
}

#[derive(Clone)]
struct MockCaptureSession {
    ring: Arc<PcmRing>,
    status: Arc<crate::media::engine::MediaThreadStatus>,
}

#[derive(Clone)]
struct MockMonitorSession {
    ring: Arc<PcmRing>,
    status: Arc<crate::media::engine::MediaThreadStatus>,
}

#[derive(Clone)]
struct MockMediaSession {
    store: Arc<MediaFrameStore>,
    control: Arc<MediaPlaybackControl>,
    audio_ring: Option<Arc<PcmRing>>,
    status: Arc<crate::media::engine::MediaThreadStatus>,
}

struct MockInner {
    catalog: MediaDeviceCatalog,
    cameras: Mutex<HashMap<String, MockCameraSession>>,
    captures: Mutex<HashMap<String, MockCaptureSession>>,
    monitors: Mutex<HashMap<String, MockMonitorSession>>,
    media: Mutex<HashMap<String, MockMediaSession>>,
    fail_next: Mutex<HashSet<String>>,
    start_counts: Mutex<HashMap<String, u64>>,
    last_ndi_config: Mutex<Option<NdiReceiveConfig>>,
}

/// Cloneable test platform handle; tests retain a clone to inject frames/audio
/// and failures into the engine's active sessions.
#[derive(Clone)]
pub struct MockPlatform {
    inner: Arc<MockInner>,
}

impl std::fmt::Debug for MockPlatform {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("MockPlatform").finish()
    }
}

impl Default for MockPlatform {
    fn default() -> Self {
        Self::new()
    }
}

impl MockPlatform {
    pub fn new() -> Self {
        let formats = vec![
            VideoFormat {
                width: 1280,
                height: 720,
                fps_num: 30,
                fps_den: 1,
                pixel_format: V4L2_PIX_FMT_YUYV,
            },
            VideoFormat {
                width: 1280,
                height: 720,
                fps_num: 60,
                fps_den: 1,
                pixel_format: V4L2_PIX_FMT_YUYV,
            },
            VideoFormat {
                width: 640,
                height: 480,
                fps_num: 30,
                fps_den: 1,
                pixel_format: V4L2_PIX_FMT_YUYV,
            },
        ];
        let catalog = MediaDeviceCatalog {
            platform: "Mock media platform (deterministic tests)".into(),
            audio_inputs: vec![
                AudioDeviceInfo {
                    id: "mock-mic-1".into(),
                    name: "Mock Microphone (test device)".into(),
                    direction: VideoDirection::Input,
                    is_default: true,
                    sample_rates: vec![48_000, 44_100],
                    channels: 2,
                },
                AudioDeviceInfo {
                    id: "mock-line-1".into(),
                    name: "Mock Line Input (test device)".into(),
                    direction: VideoDirection::Input,
                    is_default: false,
                    sample_rates: vec![48_000],
                    channels: 1,
                },
            ],
            audio_outputs: vec![AudioDeviceInfo {
                id: "mock-mon-1".into(),
                name: "Mock Monitor Output (test device)".into(),
                direction: VideoDirection::Output,
                is_default: true,
                sample_rates: vec![48_000],
                channels: 2,
            }],
            cameras: vec![
                CameraDeviceInfo {
                    id: "mock-cam-1".into(),
                    name: "Mock Camera 1 (test device)".into(),
                    card: "Mock Camera 1".into(),
                    bus: "mock:0".into(),
                    formats: formats.clone(),
                },
                CameraDeviceInfo {
                    id: "mock-cam-2".into(),
                    name: "Mock Camera 2 (test device)".into(),
                    card: "Mock Camera 2".into(),
                    bus: "mock:1".into(),
                    formats,
                },
            ],
            desktop_displays: Vec::new(),
            desktop_windows: Vec::new(),
            ndi_sources: Vec::new(),
            ndi_error: Some("Mock platform: NDI runtime not loaded".into()),
            ndi_runtime: None,
            capabilities: MediaCapabilities::default(),
            errors: Vec::new(),
            refreshed_at_ms: 0,
        };
        Self {
            inner: Arc::new(MockInner {
                catalog,
                cameras: Mutex::new(HashMap::new()),
                captures: Mutex::new(HashMap::new()),
                monitors: Mutex::new(HashMap::new()),
                media: Mutex::new(HashMap::new()),
                fail_next: Mutex::new(HashSet::new()),
                start_counts: Mutex::new(HashMap::new()),
                last_ndi_config: Mutex::new(None),
            }),
        }
    }

    /// A platform with no fake devices (used to test empty-enumeration paths).
    pub fn empty() -> Self {
        let platform = Self::new();
        let mut catalog = platform.inner.catalog.clone();
        catalog.audio_inputs.clear();
        catalog.audio_outputs.clear();
        catalog.cameras.clear();
        let inner = MockInner {
            catalog,
            cameras: Mutex::new(HashMap::new()),
            captures: Mutex::new(HashMap::new()),
            monitors: Mutex::new(HashMap::new()),
            media: Mutex::new(HashMap::new()),
            fail_next: Mutex::new(HashSet::new()),
            start_counts: Mutex::new(HashMap::new()),
            last_ndi_config: Mutex::new(None),
        };
        Self {
            inner: Arc::new(inner),
        }
    }

    pub fn fail_next_start(&self, key: &str) {
        self.inner
            .fail_next
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .insert(key.to_string());
    }

    pub fn start_count(&self, key: &str) -> u64 {
        self.inner
            .start_counts
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .get(key)
            .copied()
            .unwrap_or(0)
    }

    /// Last NDI receive configuration handed to the mock capture backend.
    pub fn last_ndi_config(&self) -> Option<NdiReceiveConfig> {
        self.inner
            .last_ndi_config
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clone()
    }

    pub fn active_camera_count(&self) -> usize {
        self.inner
            .cameras
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .len()
    }

    pub fn active_capture_count(&self) -> usize {
        self.inner
            .captures
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .len()
    }

    pub fn active_monitor_count(&self) -> usize {
        self.inner
            .monitors
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .len()
    }

    pub fn active_media_count(&self) -> usize {
        self.inner
            .media
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .len()
    }

    pub fn camera_request(&self, key: &str) -> Option<(String, u32, u32, u32)> {
        self.inner
            .cameras
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .values()
            .find(|session| {
                session.device_id == key
                    || session
                        .store
                        .diagnostics()
                        .iter()
                        .any(|diag| diag.key == key)
            })
            .map(|session| {
                (
                    session.device_id.clone(),
                    session.requested_width,
                    session.requested_height,
                    session.requested_fps,
                )
            })
    }

    pub fn camera_session_key_for_device(&self, device_id: &str) -> Option<String> {
        let cameras = self
            .inner
            .cameras
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        cameras
            .values()
            .find(|session| session.device_id == device_id)
            .and_then(|session| {
                session
                    .store
                    .diagnostics()
                    .into_iter()
                    .find(|diag| diag.device_id == device_id)
                    .map(|diag| diag.key)
            })
    }

    pub fn push_capture_audio(&self, device_id: &str, samples: &[f32]) -> bool {
        let captures = self
            .inner
            .captures
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if let Some(session) = captures.get(device_id) {
            session.ring.push_slice(samples);
            true
        } else {
            false
        }
    }

    pub fn fail_audio_capture(&self, device_id: &str, message: &str) -> bool {
        let captures = self
            .inner
            .captures
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if let Some(session) = captures.get(device_id) {
            session.status.fail(message);
            true
        } else {
            false
        }
    }

    pub fn drain_monitor_audio(&self, device_id: &str) -> Vec<f32> {
        let monitors = self
            .inner
            .monitors
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let Some(session) = monitors.get(device_id) else {
            return Vec::new();
        };
        let available = session.ring.used();
        let mut out = vec![0.0; available];
        let got = session.ring.pop_slice(&mut out);
        out.truncate(got);
        out
    }

    pub fn fail_monitor(&self, device_id: &str, message: &str) -> bool {
        let monitors = self
            .inner
            .monitors
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if let Some(session) = monitors.get(device_id) {
            session.status.fail(message);
            true
        } else {
            false
        }
    }

    pub fn push_camera_frame(&self, key_or_device: &str, frame: VideoFrame) -> bool {
        let cameras = self
            .inner
            .cameras
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        // Match either the source key (from the store diagnostics) or the
        // device id; tests mostly use source keys.
        for (key, session) in cameras.iter() {
            let matches_key =
                key == key_or_device
                    || session.device_id == key_or_device
                    || session.store.diagnostics().iter().any(|diag| {
                        diag.key == key_or_device && diag.device_id == session.device_id
                    });
            if matches_key {
                session.frames_published.fetch_add(1, Ordering::Relaxed);
                session.store.publish(key, frame, 0.25);
                return true;
            }
        }
        false
    }

    pub fn fail_camera(&self, key_or_device: &str, message: &str) -> bool {
        let cameras = self
            .inner
            .cameras
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        for (key, session) in cameras.iter() {
            if key == key_or_device
                || session.device_id == key_or_device
                || session
                    .store
                    .diagnostics()
                    .iter()
                    .any(|diag| diag.key == key_or_device && diag.device_id == session.device_id)
            {
                session.status.fail(message);
                return true;
            }
        }
        false
    }

    pub fn push_media_frame(&self, key: &str, frame: VideoFrame) -> bool {
        let media = self
            .inner
            .media
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if let Some(session) = media.get(key) {
            session.store.publish(key, frame, 0.5);
            true
        } else {
            false
        }
    }

    pub fn push_media_audio(&self, key: &str, samples: &[f32]) -> bool {
        let media = self
            .inner
            .media
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if let Some(session) = media.get(key) {
            if let Some(ring) = &session.audio_ring {
                ring.push_slice(samples);
                return true;
            }
        }
        false
    }

    pub fn fail_media(&self, key: &str, message: &str) -> bool {
        let media = self
            .inner
            .media
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if let Some(session) = media.get(key) {
            session.status.fail(message);
            true
        } else {
            false
        }
    }

    pub fn media_control(&self, key: &str) -> Option<Arc<MediaPlaybackControl>> {
        self.inner
            .media
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .get(key)
            .map(|session| session.control.clone())
    }

    pub fn set_media_duration(&self, key: &str, duration_ms: u64) -> bool {
        if let Some(control) = self.media_control(key) {
            control.set_duration_ms(duration_ms);
            true
        } else {
            false
        }
    }

    pub fn mark_media_ended(&self, key: &str) -> bool {
        if let Some(control) = self.media_control(key) {
            control.mark_ended();
            true
        } else {
            false
        }
    }
}

struct ClosureHandle {
    stop: Option<Box<dyn FnOnce() + Send>>,
}

impl MediaHandle for ClosureHandle {
    fn stop(&mut self) {
        if let Some(stop) = self.stop.take() {
            stop();
        }
    }
}

impl Drop for ClosureHandle {
    fn drop(&mut self) {
        self.stop();
    }
}

impl MediaPlatform for MockPlatform {
    fn name(&self) -> &str {
        "Mock media platform (deterministic tests)"
    }

    fn enumerate_audio_inputs(&self) -> Result<Vec<AudioDeviceInfo>, String> {
        Ok(self.inner.catalog.audio_inputs.clone())
    }

    fn enumerate_audio_outputs(&self) -> Result<Vec<AudioDeviceInfo>, String> {
        Ok(self.inner.catalog.audio_outputs.clone())
    }

    fn enumerate_cameras(&self) -> Result<Vec<CameraDeviceInfo>, String> {
        Ok(self.inner.catalog.cameras.clone())
    }

    fn start_audio_capture(
        &self,
        request: AudioCaptureRequest,
    ) -> Result<Box<dyn MediaHandle>, String> {
        let key = format!("capture:{}", request.device_id);
        if self
            .inner
            .fail_next
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .remove(&key)
        {
            return Err("mock audio capture failure".into());
        }
        *self
            .inner
            .start_counts
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .entry(key)
            .or_default() += 1;
        self.inner
            .captures
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .insert(
                request.device_id.clone(),
                MockCaptureSession {
                    ring: request.ring,
                    status: request.status.clone(),
                },
            );
        let inner = self.inner.clone();
        let device_id = request.device_id;
        let status = request.status;
        Ok(Box::new(ClosureHandle {
            stop: Some(Box::new(move || {
                inner
                    .captures
                    .lock()
                    .unwrap_or_else(|poisoned| poisoned.into_inner())
                    .remove(&device_id);
                status.finish();
            })),
        }))
    }

    fn start_audio_monitor(
        &self,
        request: AudioMonitorRequest,
    ) -> Result<Box<dyn MediaHandle>, String> {
        let key = format!("monitor:{}", request.device_id);
        if self
            .inner
            .fail_next
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .remove(&key)
        {
            return Err("mock audio monitor failure".into());
        }
        *self
            .inner
            .start_counts
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .entry(key)
            .or_default() += 1;
        self.inner
            .monitors
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .insert(
                request.device_id.clone(),
                MockMonitorSession {
                    ring: request.ring,
                    status: request.status.clone(),
                },
            );
        let inner = self.inner.clone();
        let device_id = request.device_id;
        let status = request.status;
        Ok(Box::new(ClosureHandle {
            stop: Some(Box::new(move || {
                inner
                    .monitors
                    .lock()
                    .unwrap_or_else(|poisoned| poisoned.into_inner())
                    .remove(&device_id);
                status.finish();
            })),
        }))
    }

    fn start_camera_capture(
        &self,
        request: CameraCaptureRequest,
    ) -> Result<Box<dyn MediaHandle>, String> {
        let key = format!("camera:{}", request.device_id);
        if self
            .inner
            .fail_next
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .remove(&key)
        {
            return Err("mock camera failure".into());
        }
        *self
            .inner
            .start_counts
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .entry(key)
            .or_default() += 1;
        self.inner
            .cameras
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .insert(
                request.key.clone(),
                MockCameraSession {
                    device_id: request.device_id,
                    store: request.store,
                    status: request.status.clone(),
                    requested_width: request.requested_width,
                    requested_height: request.requested_height,
                    requested_fps: request.requested_fps,
                    frames_published: Arc::new(AtomicU64::new(0)),
                },
            );
        let inner = self.inner.clone();
        let key = request.key;
        let status = request.status;
        Ok(Box::new(ClosureHandle {
            stop: Some(Box::new(move || {
                inner
                    .cameras
                    .lock()
                    .unwrap_or_else(|poisoned| poisoned.into_inner())
                    .remove(&key);
                status.finish();
            })),
        }))
    }

    fn start_media_file(&self, request: MediaFileRequest) -> Result<Box<dyn MediaHandle>, String> {
        let key = format!("media:{}", request.path);
        if self
            .inner
            .fail_next
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .remove(&key)
        {
            return Err("mock media failure".into());
        }
        if request.path.contains("missing") || request.path.starts_with("asset://") {
            return Err("Media file not found (mock decoder).".into());
        }
        *self
            .inner
            .start_counts
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .entry(request.key.clone())
            .or_default() += 1;
        request.control.set_loop_playback(request.loop_playback);
        self.inner
            .media
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .insert(
                request.key.clone(),
                MockMediaSession {
                    store: request.store,
                    control: request.control.clone(),
                    audio_ring: request.audio_ring,
                    status: request.status.clone(),
                },
            );
        let inner = self.inner.clone();
        let key = request.key;
        let status = request.status;
        Ok(Box::new(ClosureHandle {
            stop: Some(Box::new(move || {
                inner
                    .media
                    .lock()
                    .unwrap_or_else(|poisoned| poisoned.into_inner())
                    .remove(&key);
                status.finish();
            })),
        }))
    }

    fn start_ndi_capture(
        &self,
        request: NdiCaptureRequest,
    ) -> Result<Box<dyn MediaHandle>, String> {
        if request.source_name.trim().is_empty() {
            return Err("No NDI source selected.".into());
        }
        *self
            .inner
            .last_ndi_config
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner()) = Some(request.config);
        *self
            .inner
            .start_counts
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .entry(request.key)
            .or_default() += 1;
        let status = request.status;
        Ok(Box::new(ClosureHandle {
            stop: Some(Box::new(move || status.finish())),
        }))
    }
}

/// Build a default audio capture request helper for unit tests that directly
/// exercise platform traits without the engine.
pub fn mock_audio_format() -> AudioFormat {
    AudioFormat {
        sample_rate: ENGINE_SAMPLE_RATE,
        channels: ENGINE_CHANNELS,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mock_platform_is_clearly_labelled_test_only() {
        let platform = MockPlatform::new();
        assert!(platform.name().to_ascii_lowercase().contains("mock"));
        let catalog = MediaDeviceCatalog {
            platform: platform.name().into(),
            audio_inputs: platform.enumerate_audio_inputs().unwrap(),
            audio_outputs: platform.enumerate_audio_outputs().unwrap(),
            cameras: platform.enumerate_cameras().unwrap(),
            ..MediaDeviceCatalog::default()
        };
        assert!(
            catalog
                .audio_inputs
                .iter()
                .all(|d| d.name.contains("test device"))
        );
        assert!(
            catalog
                .cameras
                .iter()
                .all(|d| d.name.contains("test device"))
        );
        let _ = mock_audio_format();
        let _ = ENGINE_CHANNELS;
        let _ = ENGINE_SAMPLE_RATE;
    }
}
