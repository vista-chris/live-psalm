//! Video source data model, format negotiation, frame conversion and bounded
//! frame delivery.
//!
//! The media engine publishes decoded/captured frames into a [`MediaFrameStore`]
//! keyed by the same logical source keys the scene activation graph and
//! compositor use (`camera:<device>`, `video:<device>`, `media:<elementId>`).
//! The Phase 2 compositor remains the authoritative video output; it reads the
//! latest shared frame from this store instead of opening capture devices
//! itself.

use std::collections::{HashMap, VecDeque};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Instant;

use serde::{Deserialize, Serialize};

/// Convert a four-character code into a little-endian FourCC value.
pub const fn fourcc(value: &[u8; 4]) -> u32 {
    (value[0] as u32)
        | ((value[1] as u32) << 8)
        | ((value[2] as u32) << 16)
        | ((value[3] as u32) << 24)
}

pub const V4L2_PIX_FMT_YUYV: u32 = fourcc(b"YUYV");
pub const V4L2_PIX_FMT_UYVY: u32 = fourcc(b"UYVY");
pub const V4L2_PIX_FMT_RGB24: u32 = fourcc(b"RGB3");
pub const V4L2_PIX_FMT_BGR24: u32 = fourcc(b"BGR3");
pub const V4L2_PIX_FMT_MJPEG: u32 = fourcc(b"MJPG");

pub fn pixel_format_name(fourcc_code: u32) -> String {
    let bytes = fourcc_code.to_le_bytes();
    bytes
        .iter()
        .map(|byte| {
            if byte.is_ascii_graphic() {
                *byte as char
            } else {
                '?'
            }
        })
        .collect()
}

/// One decoded/captured video frame in straight-alpha RGBA8.
#[derive(Clone, Debug)]
pub struct VideoFrame {
    pub width: u32,
    pub height: u32,
    pub rgba: Arc<[u8]>,
    /// Presentation timestamp on the media engine's monotonic session timeline
    /// (microseconds). Camera frames use arrival monotonic time; file frames use
    /// mapped media time anchored to the session clock.
    pub timestamp_us: u64,
    /// Original media-file presentation timestamp before mapping (if any).
    pub media_pts_us: Option<u64>,
    /// Per-source monotonic capture sequence.
    pub sequence: u64,
}

impl VideoFrame {
    pub fn solid(width: u32, height: u32, rgba: [u8; 4], timestamp_us: u64) -> Self {
        let pixels = width.max(1) as usize * height.max(1) as usize;
        let mut bytes = Vec::with_capacity(pixels * 4);
        for _ in 0..pixels {
            bytes.extend_from_slice(&rgba);
        }
        Self {
            width: width.max(1),
            height: height.max(1),
            rgba: Arc::from(bytes.into_boxed_slice()),
            timestamp_us,
            media_pts_us: None,
            sequence: 0,
        }
    }

    pub fn is_valid(&self) -> bool {
        self.width > 0
            && self.height > 0
            && self.rgba.len() == self.width as usize * self.height as usize * 4
    }
}

/// A capture/file capability advertised by a device.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VideoFormat {
    pub width: u32,
    pub height: u32,
    pub fps_num: u32,
    pub fps_den: u32,
    pub pixel_format: u32,
}

impl VideoFormat {
    pub fn fps(&self) -> f32 {
        if self.fps_den == 0 {
            0.0
        } else {
            self.fps_num as f32 / self.fps_den as f32
        }
    }

    pub fn fps_rounded(&self) -> u32 {
        self.fps().round().max(1.0) as u32
    }

    pub fn pixel_format_name(&self) -> String {
        pixel_format_name(self.pixel_format)
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CameraDeviceInfo {
    pub id: String,
    pub name: String,
    pub card: String,
    pub bus: String,
    pub formats: Vec<VideoFormat>,
}

impl CameraDeviceInfo {
    /// Unique requested resolutions, largest first for stable UI ordering.
    pub fn resolutions(&self) -> Vec<(u32, u32)> {
        let mut values: Vec<(u32, u32)> = self
            .formats
            .iter()
            .map(|format| (format.width, format.height))
            .collect();
        values.sort_by(|a, b| (b.0 as u64 * b.1 as u64).cmp(&(a.0 as u64 * a.1 as u64)));
        values.dedup();
        values
    }

    pub fn frame_rates(&self, width: u32, height: u32) -> Vec<u32> {
        let mut values: Vec<u32> = self
            .formats
            .iter()
            .filter(|format| format.width == width && format.height == height)
            .map(VideoFormat::fps_rounded)
            .collect();
        values.sort_unstable();
        values.dedup();
        values
    }

    pub fn default_format(&self) -> Option<VideoFormat> {
        negotiate_video_format(&self.formats, 0, 0, 0)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum VideoDirection {
    #[default]
    Input,
    Output,
}

/// Audio device descriptor shared by capture and monitor selection.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AudioDeviceInfo {
    pub id: String,
    pub name: String,
    pub direction: VideoDirection,
    pub is_default: bool,
    pub sample_rates: Vec<u32>,
    pub channels: u16,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct DesktopDisplayInfo {
    pub id: String,
    pub name: String,
    pub width: u32,
    pub height: u32,
    pub x: i32,
    pub y: i32,
    pub primary: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct DesktopWindowInfo {
    pub id: String,
    pub title: String,
    pub width: u32,
    pub height: u32,
    pub x: i32,
    pub y: i32,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct NdiSourceInfo {
    pub name: String,
    pub url: String,
}

/// Runtime capability states for external media sources. A capability is
/// `true` only when the current platform and installed runtime can actually
/// service the path; optional tools (NDI, Chrome) report unavailable instead of
/// fabricating a source.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct MediaCapabilities {
    #[serde(default)]
    pub screen_capture: bool,
    #[serde(default)]
    pub window_capture: bool,
    #[serde(default)]
    pub browser_source: bool,
    #[serde(default)]
    pub ndi_receive: bool,
    /// NDI send/output is deferred; always false in the current native stack.
    #[serde(default)]
    pub ndi_send: bool,
    #[serde(default)]
    pub wayland_capture: bool,
    /// TLS is terminated by an external reverse proxy unless a future phase
    /// adds in-app TLS.
    #[serde(default)]
    pub native_tls: bool,
}

/// NDI receive bandwidth selection (mirrors Electron's NDI option names).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum NdiBandwidth {
    #[default]
    Highest,
    Lowest,
    AudioOnly,
}

impl NdiBandwidth {
    pub const ALL: [Self; 3] = [Self::Highest, Self::Lowest, Self::AudioOnly];

    pub fn label(self) -> &'static str {
        match self {
            Self::Highest => "Highest bandwidth",
            Self::Lowest => "Lowest bandwidth",
            Self::AudioOnly => "Audio only",
        }
    }

    pub fn id(self) -> &'static str {
        match self {
            Self::Highest => "highest",
            Self::Lowest => "lowest",
            Self::AudioOnly => "audio_only",
        }
    }

    /// NDIlib_recv_bandwidth_e value passed to NDIlib_recv_create_v3.
    pub fn code(self) -> i32 {
        match self {
            Self::Highest => 100,
            Self::Lowest => 0,
            Self::AudioOnly => 10,
        }
    }
}

/// Preferred NDI receive pixel format.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum NdiColorFormat {
    #[default]
    Rgba,
    Bgra,
    Uyvy,
}

impl NdiColorFormat {
    pub const ALL: [Self; 3] = [Self::Rgba, Self::Bgra, Self::Uyvy];

    pub fn label(self) -> &'static str {
        match self {
            Self::Rgba => "RGBX / RGBA (fastest)",
            Self::Bgra => "BGRX / BGRA",
            Self::Uyvy => "UYVY (preferred compressed)",
        }
    }

    pub fn id(self) -> &'static str {
        match self {
            Self::Rgba => "rgba",
            Self::Bgra => "bgra",
            Self::Uyvy => "uyvy",
        }
    }

    /// NDIlib_recv_color_format_e value passed to NDIlib_recv_create_v3.
    pub fn code(self) -> i32 {
        match self {
            Self::Rgba => 2,
            Self::Bgra => 0,
            Self::Uyvy => 3,
        }
    }
}

/// NDI receive options persisted by the operator UI and applied to new native
/// NDI capture sessions. Changing these options recreates affected sessions.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct NdiReceiveConfig {
    pub bandwidth: NdiBandwidth,
    pub color_format: NdiColorFormat,
    pub audio_enabled: bool,
}

impl Default for NdiReceiveConfig {
    fn default() -> Self {
        Self {
            bandwidth: NdiBandwidth::Highest,
            color_format: NdiColorFormat::Rgba,
            audio_enabled: true,
        }
    }
}

impl NdiReceiveConfig {
    pub fn normalized(mut self) -> Self {
        if self.bandwidth == NdiBandwidth::AudioOnly {
            // Audio-only bandwidth still needs the audio path enabled so the
            // receiver produces the requested Programme audio.
            self.audio_enabled = true;
        }
        self
    }
}

/// Result of enumerating native devices. Empty lists are valid and mean no
/// hardware was detected; errors are surfaced explicitly rather than filled
/// with fake devices.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct MediaDeviceCatalog {
    pub platform: String,
    pub audio_inputs: Vec<AudioDeviceInfo>,
    pub audio_outputs: Vec<AudioDeviceInfo>,
    pub cameras: Vec<CameraDeviceInfo>,
    #[serde(default)]
    pub desktop_displays: Vec<DesktopDisplayInfo>,
    #[serde(default)]
    pub desktop_windows: Vec<DesktopWindowInfo>,
    #[serde(default)]
    pub ndi_sources: Vec<NdiSourceInfo>,
    #[serde(default)]
    pub ndi_error: Option<String>,
    #[serde(default)]
    pub ndi_runtime: Option<String>,
    #[serde(default)]
    pub capabilities: MediaCapabilities,
    pub errors: Vec<String>,
    pub refreshed_at_ms: u64,
}

impl MediaDeviceCatalog {
    pub fn input_device(&self, id: &str) -> Option<&AudioDeviceInfo> {
        if id.is_empty() {
            self.audio_inputs
                .iter()
                .find(|device| device.is_default)
                .or_else(|| self.audio_inputs.first())
        } else {
            self.audio_inputs.iter().find(|device| device.id == id)
        }
    }

    pub fn output_device(&self, id: &str) -> Option<&AudioDeviceInfo> {
        if id.is_empty() {
            self.audio_outputs
                .iter()
                .find(|device| device.is_default)
                .or_else(|| self.audio_outputs.first())
        } else {
            self.audio_outputs.iter().find(|device| device.id == id)
        }
    }

    pub fn desktop_display(&self, id: &str) -> Option<&DesktopDisplayInfo> {
        if id.is_empty() {
            self.desktop_displays
                .iter()
                .find(|display| display.primary)
                .or_else(|| self.desktop_displays.first())
        } else {
            self.desktop_displays
                .iter()
                .find(|display| display.id == id)
        }
    }

    pub fn desktop_window(&self, id: &str) -> Option<&DesktopWindowInfo> {
        self.desktop_windows.iter().find(|window| window.id == id)
    }

    pub fn camera(&self, id: &str) -> Option<&CameraDeviceInfo> {
        if id.is_empty() || id == "default" {
            self.cameras.first()
        } else {
            self.cameras.iter().find(|device| device.id == id)
        }
    }
}

/// Pick the closest supported format for an operator request. Zero requested
/// values mean "device default". Unsupported pixel formats are never selected.
pub fn negotiate_video_format(
    formats: &[VideoFormat],
    requested_width: u32,
    requested_height: u32,
    requested_fps: u32,
) -> Option<VideoFormat> {
    fn supported(code: u32) -> Option<u8> {
        match code {
            V4L2_PIX_FMT_RGB24 => Some(0),
            V4L2_PIX_FMT_YUYV => Some(1),
            V4L2_PIX_FMT_UYVY => Some(2),
            V4L2_PIX_FMT_BGR24 => Some(3),
            V4L2_PIX_FMT_MJPEG => Some(4),
            _ => None,
        }
    }
    formats
        .iter()
        .filter(|format| format.width > 0 && format.height > 0 && format.fps_den > 0)
        .filter(|format| supported(format.pixel_format).is_some())
        .min_by_key(|format| {
            let (w, h, fps) = (format.width, format.height, format.fps_rounded());
            let resolution_penalty = if requested_width == 0 || requested_height == 0 {
                // Prefer a sensible default near 720p, then smaller before huge.
                let target = 1280u64 * 720;
                let area = w as u64 * h as u64;
                area.abs_diff(target) / 1000
            } else {
                let exact = if w == requested_width && h == requested_height {
                    0
                } else {
                    1_000_000
                };
                let aspect = (w as i64 * requested_height as i64
                    - h as i64 * requested_width as i64)
                    .unsigned_abs();
                exact
                    + aspect / 16
                    + (w.abs_diff(requested_width) as u64 + h.abs_diff(requested_height) as u64)
                        * 100
            };
            let fps_penalty = if requested_fps == 0 {
                fps.abs_diff(30) as u64 * 10
            } else {
                fps.abs_diff(requested_fps) as u64 * 1000
            };
            let format_rank = supported(format.pixel_format).unwrap_or(9) as u64;
            (resolution_penalty + fps_penalty) * 16 + format_rank
        })
        .cloned()
}

/// Convert packed YUYV (YCbCr 4:2:2) to RGBA8 using BT.601 full-range math.
pub fn yuyv_to_rgba(data: &[u8], width: u32, height: u32, stride: usize) -> Vec<u8> {
    let mut out = vec![0u8; width as usize * height as usize * 4];
    let stride = stride.max(width as usize * 2);
    for y in 0..height as usize {
        let row = y * stride;
        for x in (0..width as usize).step_by(2) {
            let Some(pair) = data.get(row + x * 2..row + x * 2 + 4) else {
                continue;
            };
            let (y0, u, y1, v) = (
                pair[0] as f32,
                pair[1] as f32,
                pair[2] as f32,
                pair[3] as f32,
            );
            for (dx, luma) in [(0usize, y0), (1usize, y1)] {
                if x + dx >= width as usize {
                    continue;
                }
                let (r, g, b) = yuv_to_rgb(luma, u, v);
                let idx = (y * width as usize + x + dx) * 4;
                out[idx] = r;
                out[idx + 1] = g;
                out[idx + 2] = b;
                out[idx + 3] = 255;
            }
        }
    }
    out
}

/// Convert packed UYVY (Cb Y0 Cr Y1) to RGBA8.
pub fn uyvy_to_rgba(data: &[u8], width: u32, height: u32, stride: usize) -> Vec<u8> {
    let mut out = vec![0u8; width as usize * height as usize * 4];
    let stride = stride.max(width as usize * 2);
    for y in 0..height as usize {
        let row = y * stride;
        for x in (0..width as usize).step_by(2) {
            let Some(pair) = data.get(row + x * 2..row + x * 2 + 4) else {
                continue;
            };
            let (u, y0, v, y1) = (
                pair[0] as f32,
                pair[1] as f32,
                pair[2] as f32,
                pair[3] as f32,
            );
            for (dx, luma) in [(0usize, y0), (1usize, y1)] {
                if x + dx >= width as usize {
                    continue;
                }
                let (r, g, b) = yuv_to_rgb(luma, u, v);
                let idx = (y * width as usize + x + dx) * 4;
                out[idx] = r;
                out[idx + 1] = g;
                out[idx + 2] = b;
                out[idx + 3] = 255;
            }
        }
    }
    out
}

fn yuv_to_rgb(y: f32, u: f32, v: f32) -> (u8, u8, u8) {
    let c = (y - 16.0).max(0.0) * 1.164383;
    let d = u - 128.0;
    let e = v - 128.0;
    let r = (c + 1.596027 * e).round().clamp(0.0, 255.0) as u8;
    let g = (c - 0.391762 * d - 0.812968 * e).round().clamp(0.0, 255.0) as u8;
    let b = (c + 2.017232 * d).round().clamp(0.0, 255.0) as u8;
    (r, g, b)
}

pub fn rgb24_to_rgba(data: &[u8], width: u32, height: u32, stride: usize) -> Vec<u8> {
    convert_packed_24(data, width, height, stride, [0, 1, 2])
}

pub fn bgr24_to_rgba(data: &[u8], width: u32, height: u32, stride: usize) -> Vec<u8> {
    convert_packed_24(data, width, height, stride, [2, 1, 0])
}

fn convert_packed_24(
    data: &[u8],
    width: u32,
    height: u32,
    stride: usize,
    order: [usize; 3],
) -> Vec<u8> {
    let w = width as usize;
    let h = height as usize;
    let mut out = vec![0u8; w * h * 4];
    let stride = stride.max(w * 3);
    for y in 0..h {
        let row = y * stride;
        for x in 0..w {
            let src = row + x * 3;
            let Some(pixel) = data.get(src..src + 3) else {
                continue;
            };
            let dst = (y * w + x) * 4;
            out[dst] = pixel[order[0]];
            out[dst + 1] = pixel[order[1]];
            out[dst + 2] = pixel[order[2]];
            out[dst + 3] = 255;
        }
    }
    out
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum MediaSourcePhase {
    #[default]
    Idle,
    Loading,
    Running,
    Playing,
    Paused,
    Stopped,
    Ended,
    Error,
    Unsupported,
}

impl MediaSourcePhase {
    pub fn label(self) -> &'static str {
        match self {
            Self::Idle => "Idle",
            Self::Loading => "Loading",
            Self::Running => "Capturing",
            Self::Playing => "Playing",
            Self::Paused => "Paused",
            Self::Stopped => "Stopped",
            Self::Ended => "Ended",
            Self::Error => "Error",
            Self::Unsupported => "Unsupported",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum VideoSourceKind {
    Camera,
    VideoDevice,
    MediaFile,
    Browser,
    Display,
    Window,
    Ndi,
}

impl VideoSourceKind {
    pub fn label(self) -> &'static str {
        match self {
            Self::Camera => "Camera",
            Self::VideoDevice => "Video capture device",
            Self::MediaFile => "Media file",
            Self::Browser => "Browser source",
            Self::Display => "Display capture",
            Self::Window => "Window capture",
            Self::Ndi => "NDI source",
        }
    }
}

/// Live status/counters for one published video source.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VideoSourceDiagnostics {
    pub key: String,
    pub label: String,
    pub kind: VideoSourceKind,
    pub phase: MediaSourcePhase,
    pub device_id: String,
    pub src: String,
    pub requested_width: u32,
    pub requested_height: u32,
    pub requested_fps: u32,
    pub width: u32,
    pub height: u32,
    pub fps: f32,
    pub frames_received: u64,
    pub frames_dropped: u64,
    pub frames_failed: u64,
    pub queue_pressure: f32,
    pub processing_ms: f32,
    pub last_frame_age_ms: f32,
    pub last_timestamp_us: u64,
    pub restart_count: u64,
    pub message: Option<String>,
    pub position_ms: u64,
    pub duration_ms: u64,
    pub loop_playback: bool,
}

impl Default for VideoSourceDiagnostics {
    fn default() -> Self {
        Self {
            key: String::new(),
            label: String::new(),
            kind: VideoSourceKind::Camera,
            phase: MediaSourcePhase::Idle,
            device_id: String::new(),
            src: String::new(),
            requested_width: 0,
            requested_height: 0,
            requested_fps: 0,
            width: 0,
            height: 0,
            fps: 0.0,
            frames_received: 0,
            frames_dropped: 0,
            frames_failed: 0,
            queue_pressure: 0.0,
            processing_ms: 0.0,
            last_frame_age_ms: 0.0,
            last_timestamp_us: 0,
            restart_count: 0,
            message: None,
            position_ms: 0,
            duration_ms: 0,
            loop_playback: false,
        }
    }
}

/// Bounded drop-oldest queue for video frames. Used where a real FIFO consumer
/// needs bounded backpressure; the compositor uses the latest-frame slot below
/// so it always sees the freshest camera image.
#[derive(Debug)]
pub struct BoundedVideoQueue<T> {
    capacity: usize,
    items: VecDeque<T>,
    pushed: u64,
    popped: u64,
    dropped: u64,
    high_water: usize,
}

impl<T> BoundedVideoQueue<T> {
    pub fn new(capacity: usize) -> Self {
        let capacity = capacity.max(1);
        Self {
            capacity,
            items: VecDeque::with_capacity(capacity),
            pushed: 0,
            popped: 0,
            dropped: 0,
            high_water: 0,
        }
    }

    pub fn push(&mut self, item: T) -> Option<T> {
        self.pushed += 1;
        let mut dropped = None;
        if self.items.len() >= self.capacity {
            dropped = self.items.pop_front();
            self.dropped += 1;
        }
        self.items.push_back(item);
        self.high_water = self.high_water.max(self.items.len());
        dropped
    }

    pub fn pop(&mut self) -> Option<T> {
        let item = self.items.pop_front();
        if item.is_some() {
            self.popped += 1;
        }
        item
    }

    pub fn len(&self) -> usize {
        self.items.len()
    }

    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }

    pub fn capacity(&self) -> usize {
        self.capacity
    }

    pub fn dropped(&self) -> u64 {
        self.dropped
    }

    pub fn high_water(&self) -> usize {
        self.high_water
    }

    pub fn pressure(&self) -> f32 {
        (self.items.len() as f32 / self.capacity as f32).clamp(0.0, 1.0)
    }
}

#[derive(Debug)]
struct FrameSlot {
    frame: Option<Arc<VideoFrame>>,
    unconsumed: bool,
    phase: MediaSourcePhase,
    message: Option<String>,
    frames_received: u64,
    frames_dropped: u64,
    frames_failed: u64,
    last_publish: Option<Instant>,
    last_ts_us: Option<u64>,
    smoothed_fps: f32,
    processing_ms: f32,
    restart_count: u64,
    position_ms: u64,
    duration_ms: u64,
    loop_playback: bool,
    label: String,
    kind: VideoSourceKind,
    device_id: String,
    src: String,
    requested_width: u32,
    requested_height: u32,
    requested_fps: u32,
}

impl FrameSlot {
    fn new(key: &str) -> Self {
        Self {
            frame: None,
            unconsumed: false,
            phase: MediaSourcePhase::Idle,
            message: None,
            frames_received: 0,
            frames_dropped: 0,
            frames_failed: 0,
            last_publish: None,
            last_ts_us: None,
            smoothed_fps: 0.0,
            processing_ms: 0.0,
            restart_count: 0,
            position_ms: 0,
            duration_ms: 0,
            loop_playback: false,
            label: key.to_string(),
            kind: VideoSourceKind::Camera,
            device_id: String::new(),
            src: String::new(),
            requested_width: 0,
            requested_height: 0,
            requested_fps: 0,
        }
    }
}

#[derive(Debug)]
struct StoreInner {
    slots: HashMap<String, FrameSlot>,
    next_sequence: u64,
    latest_video_timestamp_us: u64,
    total_frames_received: u64,
    total_frames_dropped: u64,
}

/// Thread-safe latest-frame store and source-status registry shared between
/// media workers, the compositor and diagnostics.
#[derive(Debug)]
pub struct MediaFrameStore {
    inner: Mutex<StoreInner>,
    version: AtomicU64,
}

impl Default for MediaFrameStore {
    fn default() -> Self {
        Self::new()
    }
}

impl PartialEq for MediaFrameStore {
    fn eq(&self, other: &Self) -> bool {
        std::ptr::eq(self, other)
    }
}

impl MediaFrameStore {
    pub fn new() -> Self {
        Self {
            inner: Mutex::new(StoreInner {
                slots: HashMap::new(),
                next_sequence: 0,
                latest_video_timestamp_us: 0,
                total_frames_received: 0,
                total_frames_dropped: 0,
            }),
            version: AtomicU64::new(0),
        }
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, StoreInner> {
        self.inner
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// A cheap revision that increments whenever any frame or status changes.
    pub fn version(&self) -> u64 {
        self.version.load(Ordering::Acquire)
    }

    /// Register/update metadata and status for a source even before its first
    /// frame arrives or when capture fails.
    pub fn configure_source(&self, diagnostics: VideoSourceDiagnostics) {
        let mut inner = self.lock();
        let slot = inner
            .slots
            .entry(diagnostics.key.clone())
            .or_insert_with(|| FrameSlot::new(&diagnostics.key));
        slot.label = diagnostics.label;
        slot.kind = diagnostics.kind;
        slot.device_id = diagnostics.device_id;
        slot.src = diagnostics.src;
        slot.requested_width = diagnostics.requested_width;
        slot.requested_height = diagnostics.requested_height;
        slot.requested_fps = diagnostics.requested_fps;
        slot.loop_playback = diagnostics.loop_playback;
        slot.duration_ms = diagnostics.duration_ms;
        slot.position_ms = diagnostics.position_ms;
        slot.restart_count = diagnostics.restart_count;
        drop(inner);
    }

    pub fn publish(&self, key: &str, mut frame: VideoFrame, processing_ms: f32) {
        if !frame.is_valid() {
            self.mark_failed(key, "empty or malformed video frame".into());
            return;
        }
        let mut inner = self.lock();
        inner.next_sequence = inner.next_sequence.wrapping_add(1);
        let sequence = inner.next_sequence;
        frame.sequence = sequence;
        let now = Instant::now();
        let mut dropped_frame = false;
        let mut total_dropped_delta = 0u64;
        let timestamp = frame.timestamp_us;
        {
            let slot = inner
                .slots
                .entry(key.to_string())
                .or_insert_with(|| FrameSlot::new(key));
            if slot.frame.is_some() && slot.unconsumed {
                slot.frames_dropped += 1;
                total_dropped_delta = 1;
                dropped_frame = true;
            }
            if let Some(previous_ts) = slot.last_ts_us {
                if timestamp > previous_ts {
                    let instant = 1_000_000.0 / (timestamp - previous_ts) as f32;
                    slot.smoothed_fps = if slot.smoothed_fps <= 0.0 {
                        instant
                    } else {
                        slot.smoothed_fps * 0.85 + instant * 0.15
                    };
                }
            }
            slot.last_ts_us = Some(timestamp);
            slot.last_publish = Some(now);
            slot.frames_received += 1;
            slot.processing_ms = processing_ms.max(0.0);
            slot.unconsumed = true;
            slot.phase = match slot.kind {
                VideoSourceKind::MediaFile => MediaSourcePhase::Playing,
                _ => MediaSourcePhase::Running,
            };
            slot.message = None;
            slot.frame = Some(Arc::new(frame));
        }
        let _ = dropped_frame;
        inner.latest_video_timestamp_us = inner.latest_video_timestamp_us.max(timestamp);
        inner.total_frames_received += 1;
        inner.total_frames_dropped += total_dropped_delta;
        drop(inner);
        self.version.fetch_add(1, Ordering::Release);
    }

    /// Count a single malformed/failed frame without taking the whole source
    /// offline (a UVC camera can occasionally deliver one corrupt frame before
    /// its stream stabilises). Device/thread failures use [`Self::mark_failed`].
    pub fn record_frame_failure(&self, key: &str, message: String) {
        let mut inner = self.lock();
        let slot = inner
            .slots
            .entry(key.to_string())
            .or_insert_with(|| FrameSlot::new(key));
        slot.frames_failed += 1;
        if slot.frame.is_none() {
            slot.message = Some(message);
        }
        drop(inner);
        self.version.fetch_add(1, Ordering::Release);
    }

    pub fn mark_failed(&self, key: &str, message: String) {
        let mut inner = self.lock();
        let slot = inner
            .slots
            .entry(key.to_string())
            .or_insert_with(|| FrameSlot::new(key));
        slot.frames_failed += 1;
        slot.phase = MediaSourcePhase::Error;
        slot.message = Some(message);
        drop(inner);
        self.version.fetch_add(1, Ordering::Release);
    }

    pub fn set_status(
        &self,
        key: &str,
        phase: MediaSourcePhase,
        message: Option<String>,
        position_ms: Option<u64>,
        duration_ms: Option<u64>,
        loop_playback: Option<bool>,
    ) {
        let mut inner = self.lock();
        let slot = inner
            .slots
            .entry(key.to_string())
            .or_insert_with(|| FrameSlot::new(key));
        slot.phase = phase;
        slot.message = message;
        if let Some(value) = position_ms {
            slot.position_ms = value;
        }
        if let Some(value) = duration_ms {
            slot.duration_ms = value;
        }
        if let Some(value) = loop_playback {
            slot.loop_playback = value;
        }
        drop(inner);
        self.version.fetch_add(1, Ordering::Release);
    }

    pub fn increment_restarts(&self, key: &str) {
        if let Some(slot) = self.lock().slots.get_mut(key) {
            slot.restart_count = slot.restart_count.saturating_add(1);
        }
    }

    /// Return the latest frame for a source and mark it as consumed by a
    /// renderer. Subsequent calls return the same frame until capture replaces
    /// it, so Preview and Programme can both draw the shared frame without
    /// duplicating capture sessions.
    pub fn latest(&self, key: &str) -> Option<Arc<VideoFrame>> {
        let mut inner = self.lock();
        let slot = inner.slots.get_mut(key)?;
        slot.unconsumed = false;
        slot.frame.clone()
    }

    pub fn phase(&self, key: &str) -> Option<MediaSourcePhase> {
        self.lock().slots.get(key).map(|slot| slot.phase)
    }

    pub fn status(&self, key: &str) -> Option<(MediaSourcePhase, Option<String>)> {
        self.lock()
            .slots
            .get(key)
            .map(|slot| (slot.phase, slot.message.clone()))
    }

    pub fn source_diagnostics(&self, key: &str) -> Option<VideoSourceDiagnostics> {
        let inner = self.lock();
        let slot = inner.slots.get(key)?;
        Some(slot.to_diagnostics(key, Instant::now()))
    }

    pub fn diagnostics(&self) -> Vec<VideoSourceDiagnostics> {
        let inner = self.lock();
        let now = Instant::now();
        let mut values: Vec<VideoSourceDiagnostics> = inner
            .slots
            .iter()
            .map(|(key, slot)| slot.to_diagnostics(key, now))
            .collect();
        values.sort_by(|a, b| a.key.cmp(&b.key));
        values
    }

    pub fn latest_video_timestamp_us(&self) -> u64 {
        self.lock().latest_video_timestamp_us
    }

    pub fn totals(&self) -> (u64, u64) {
        let inner = self.lock();
        (inner.total_frames_received, inner.total_frames_dropped)
    }

    pub fn remove_source(&self, key: &str) {
        let mut inner = self.lock();
        if inner.slots.remove(key).is_some() {
            inner.latest_video_timestamp_us = inner
                .slots
                .values()
                .filter_map(|slot| slot.last_ts_us)
                .max()
                .unwrap_or(0);
        }
        drop(inner);
        self.version.fetch_add(1, Ordering::Release);
    }
}

impl FrameSlot {
    fn to_diagnostics(&self, key: &str, now: Instant) -> VideoSourceDiagnostics {
        let (width, height) = self
            .frame
            .as_ref()
            .map(|frame| (frame.width, frame.height))
            .unwrap_or((0, 0));
        let last_frame_age_ms = self
            .last_publish
            .map(|at| now.duration_since(at).as_secs_f32() * 1000.0)
            .unwrap_or(0.0);
        VideoSourceDiagnostics {
            key: key.to_string(),
            label: self.label.clone(),
            kind: self.kind,
            phase: self.phase,
            device_id: self.device_id.clone(),
            src: self.src.clone(),
            requested_width: self.requested_width,
            requested_height: self.requested_height,
            requested_fps: self.requested_fps,
            width,
            height,
            fps: self.smoothed_fps,
            frames_received: self.frames_received,
            frames_dropped: self.frames_dropped,
            frames_failed: self.frames_failed,
            queue_pressure: if self.frames_received > 0 {
                (self.frames_dropped as f32 / self.frames_received as f32).clamp(0.0, 1.0)
            } else {
                0.0
            },
            processing_ms: self.processing_ms,
            last_frame_age_ms,
            last_timestamp_us: self.last_ts_us.unwrap_or(0),
            restart_count: self.restart_count,
            message: self.message.clone(),
            position_ms: self.position_ms,
            duration_ms: self.duration_ms,
            loop_playback: self.loop_playback,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bounded_queue_drops_oldest_and_tracks_pressure() {
        let mut queue = BoundedVideoQueue::new(2);
        assert_eq!(queue.push(1), None);
        assert_eq!(queue.push(2), None);
        assert_eq!(queue.push(3), Some(1));
        assert_eq!(queue.len(), 2);
        assert_eq!(queue.high_water(), 2);
        assert_eq!(queue.dropped(), 1);
        assert_eq!(queue.pop(), Some(2));
        assert_eq!(queue.pop(), Some(3));
        assert!(queue.pop().is_none());
    }

    #[test]
    fn frame_store_marks_slow_consumer_drops_and_shares_latest_frame() {
        let store = MediaFrameStore::new();
        store.publish(
            "camera:cam-1",
            VideoFrame::solid(16, 8, [255, 0, 0, 255], 1),
            0.1,
        );
        store.publish(
            "camera:cam-1",
            VideoFrame::solid(16, 8, [0, 255, 0, 255], 2),
            0.1,
        );
        let diagnostics = store.source_diagnostics("camera:cam-1").unwrap();
        assert_eq!(diagnostics.frames_received, 2);
        assert_eq!(
            diagnostics.frames_dropped, 1,
            "unconsumed frame was replaced"
        );
        let first = store.latest("camera:cam-1").unwrap();
        let second = store.latest("camera:cam-1").unwrap();
        assert_eq!(first.rgba.as_ptr(), second.rgba.as_ptr());
        assert_eq!(&first.rgba[..4], &[0, 255, 0, 255]);
        // A consumed frame replaced by the next capture is not a drop.
        store.publish(
            "camera:cam-1",
            VideoFrame::solid(16, 8, [0, 0, 255, 255], 3),
            0.1,
        );
        assert_eq!(
            store
                .source_diagnostics("camera:cam-1")
                .unwrap()
                .frames_dropped,
            1
        );
    }

    #[test]
    fn format_negotiation_prefers_exact_request_and_converts_pixels() {
        let formats = vec![
            VideoFormat {
                width: 640,
                height: 480,
                fps_num: 30,
                fps_den: 1,
                pixel_format: V4L2_PIX_FMT_YUYV,
            },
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
                pixel_format: V4L2_PIX_FMT_MJPEG,
            },
        ];
        let chosen = negotiate_video_format(&formats, 1280, 720, 30).unwrap();
        assert_eq!(
            (chosen.width, chosen.height, chosen.fps_rounded()),
            (1280, 720, 30)
        );
        assert_eq!(chosen.pixel_format, V4L2_PIX_FMT_YUYV);
        let other = negotiate_video_format(&formats, 640, 480, 60).unwrap();
        assert_eq!((other.width, other.height), (640, 480));
        assert_eq!((other.fps_rounded()), 30);

        // Two YUYV pixels: black and white (one macropixel: Y0 U Y1 V).
        let yuyv = [16u8, 128, 235, 128];
        let rgba = yuyv_to_rgba(&yuyv, 2, 1, 4);
        assert_eq!(&rgba[0..4], &[0, 0, 0, 255]);
        assert_eq!(&rgba[4..8], &[255, 255, 255, 255]);
    }

    #[test]
    fn rgb_and_bgr_rows_respect_pixel_order_and_stride() {
        let rgb = [255u8, 0, 0, 0, 255, 0];
        let rgba = rgb24_to_rgba(&rgb, 2, 1, 6);
        assert_eq!(&rgba[0..4], &[255, 0, 0, 255]);
        assert_eq!(&rgba[4..8], &[0, 255, 0, 255]);
        let bgr = [0u8, 0, 255];
        assert_eq!(&bgr24_to_rgba(&bgr, 1, 1, 3)[..4], &[255, 0, 0, 255]);
    }
}

#[cfg(test)]
mod phase6_ndi_config_tests {
    use super::*;

    #[test]
    fn ndi_receive_config_defaults_normalize_and_round_trip() {
        let default = NdiReceiveConfig::default();
        assert_eq!(default.bandwidth, NdiBandwidth::Highest);
        assert_eq!(default.color_format, NdiColorFormat::Rgba);
        assert!(default.audio_enabled);
        assert_eq!(NdiBandwidth::Highest.code(), 100);
        assert_eq!(NdiBandwidth::Lowest.code(), 0);
        assert_eq!(NdiBandwidth::AudioOnly.code(), 10);
        assert_eq!(NdiColorFormat::Rgba.code(), 2);
        assert_eq!(NdiColorFormat::Bgra.code(), 0);
        assert_eq!(NdiColorFormat::Uyvy.code(), 3);

        // Audio-only bandwidth always keeps the audio ring enabled.
        let audio_only = NdiReceiveConfig {
            bandwidth: NdiBandwidth::AudioOnly,
            color_format: NdiColorFormat::Uyvy,
            audio_enabled: false,
        }
        .normalized();
        assert!(audio_only.audio_enabled);
        let json = serde_json::to_string(&audio_only).expect("serialize ndi config");
        let decoded: NdiReceiveConfig = serde_json::from_str(&json).expect("deserialize ndi config");
        assert_eq!(decoded, audio_only);
        assert!(json.contains("audio_only"));
        assert!(json.contains("uyvy"));
    }

    #[test]
    fn media_capabilities_default_to_unavailable_until_probed() {
        let capabilities = MediaCapabilities::default();
        assert!(!capabilities.screen_capture);
        assert!(!capabilities.window_capture);
        assert!(!capabilities.browser_source);
        assert!(!capabilities.ndi_receive);
        assert!(!capabilities.ndi_send);
        assert!(!capabilities.wayland_capture);
        assert!(!capabilities.native_tls);
    }
}
