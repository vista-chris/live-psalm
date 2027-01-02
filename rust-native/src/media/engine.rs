//! Native media engine orchestration.
//!
//! The engine is independent of GPUI. It owns:
//! * device catalogue/selection (audio capture, audio monitoring, cameras),
//! * a background audio mixer thread with bounded lock-free sample rings,
//! * video capture/media-file sessions and the shared [`MediaFrameStore`],
//! * scene-driven source activation/release, retry/recovery and diagnostics,
//! * playback controls for video files and the programme audio bus.
//!
//! The Phase 2 compositor remains the single authoritative Programme video
//! producer: it reads frames from the shared store for Camera/VideoDevice/Media
//! layers. Phase 4 encoders/streamers can consume the stable Programme audio
//! plan/meter surface and Programme video queue.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Condvar, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};

use crate::audio::{
    AUDIO_RETRY_DELAYS_MS, AudioChannelKind, AudioSourceSetting, clamp_gain,
    retry_delay_for_attempt,
};
use crate::broadcast_engine::hub::ProgrammeAudioSink;
use crate::media::clock::{AudioFormat, MediaClock, SyncSnapshot};
use crate::media::mixer::{
    AudioChannelLevel, AudioMeterSnapshot, AudioMeterState, ENGINE_BLOCK_FRAMES, ENGINE_CHANNELS,
    ENGINE_SAMPLE_RATE, MixerBus, MixerChannel, MixerPlan, MixerSource, MixerSourceKind, PcmRing,
    ProgrammeAudioMixer, channel_levels_from,
};
use crate::media::video::{
    AudioDeviceInfo, CameraDeviceInfo, DesktopDisplayInfo, DesktopWindowInfo, MediaCapabilities,
    MediaDeviceCatalog, MediaFrameStore, MediaSourcePhase, NdiReceiveConfig, NdiSourceInfo,
    VideoSourceDiagnostics, VideoSourceKind,
};

#[derive(Clone, Copy, Debug)]
pub struct MediaTimebase {
    origin: Instant,
}

impl MediaTimebase {
    pub fn new() -> Self {
        Self {
            origin: Instant::now(),
        }
    }

    pub fn now_us(&self) -> u64 {
        self.origin.elapsed().as_micros().min(u64::MAX as u128) as u64
    }
}

impl Default for MediaTimebase {
    fn default() -> Self {
        Self::new()
    }
}

/// Shared status written by capture/decoder threads and read by the engine.
pub struct MediaThreadStatus {
    running: AtomicBool,
    error: Mutex<Option<String>>,
    negotiated_audio: Mutex<Option<AudioFormat>>,
    negotiated_video: Mutex<Option<(u32, u32)>>,
}

impl MediaThreadStatus {
    pub fn new_running() -> Self {
        Self {
            running: AtomicBool::new(true),
            error: Mutex::new(None),
            negotiated_audio: Mutex::new(None),
            negotiated_video: Mutex::new(None),
        }
    }

    pub fn set_negotiated_format(&self, format: AudioFormat) {
        *self
            .negotiated_audio
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner()) = Some(format);
    }

    pub fn negotiated_format(&self) -> Option<AudioFormat> {
        *self
            .negotiated_audio
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    pub fn set_negotiated_video(&self, dimensions: (u32, u32)) {
        *self
            .negotiated_video
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner()) = Some(dimensions);
    }

    pub fn negotiated_video(&self) -> Option<(u32, u32)> {
        *self
            .negotiated_video
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    pub fn is_running(&self) -> bool {
        self.running.load(Ordering::Acquire)
    }

    pub fn error(&self) -> Option<String> {
        self.error
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clone()
    }

    pub fn fail(&self, message: impl Into<String>) {
        let mut guard = self
            .error
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if guard.is_none() {
            *guard = Some(message.into());
        }
        self.running.store(false, Ordering::Release);
    }

    pub fn finish(&self) {
        self.running.store(false, Ordering::Release);
    }
}

/// Platform capture/playback worker handle. Dropping the handle must release
/// the underlying device; `stop` asks the worker to terminate and join.
pub trait MediaHandle: Send {
    fn stop(&mut self);
}

pub struct AudioCaptureRequest {
    pub device_id: String,
    pub format: AudioFormat,
    pub ring: Arc<PcmRing>,
    pub status: Arc<MediaThreadStatus>,
    pub timebase: MediaTimebase,
}

pub struct AudioMonitorRequest {
    pub device_id: String,
    pub format: AudioFormat,
    pub ring: Arc<PcmRing>,
    pub status: Arc<MediaThreadStatus>,
    pub timebase: MediaTimebase,
}

pub struct CameraCaptureRequest {
    pub key: String,
    pub device_id: String,
    pub requested_width: u32,
    pub requested_height: u32,
    pub requested_fps: u32,
    pub store: Arc<MediaFrameStore>,
    pub status: Arc<MediaThreadStatus>,
    pub timebase: MediaTimebase,
}

pub struct MediaFileRequest {
    pub key: String,
    pub path: String,
    pub loop_playback: bool,
    pub control: Arc<MediaPlaybackControl>,
    pub store: Arc<MediaFrameStore>,
    pub audio_ring: Option<Arc<PcmRing>>,
    pub status: Arc<MediaThreadStatus>,
    pub timebase: MediaTimebase,
}

pub struct ScreenCaptureRequest {
    pub key: String,
    pub source_id: String,
    pub is_window: bool,
    pub requested_width: u32,
    pub requested_height: u32,
    pub requested_fps: u32,
    pub store: Arc<MediaFrameStore>,
    pub status: Arc<MediaThreadStatus>,
    pub timebase: MediaTimebase,
}

pub struct BrowserCaptureRequest {
    pub key: String,
    pub url: String,
    pub requested_width: u32,
    pub requested_height: u32,
    pub requested_fps: u32,
    pub store: Arc<MediaFrameStore>,
    pub status: Arc<MediaThreadStatus>,
    pub timebase: MediaTimebase,
}

pub struct NdiCaptureRequest {
    pub key: String,
    pub source_name: String,
    pub config: NdiReceiveConfig,
    pub store: Arc<MediaFrameStore>,
    pub audio_ring: Option<Arc<PcmRing>>,
    pub status: Arc<MediaThreadStatus>,
    pub timebase: MediaTimebase,
}

/// OS/native backend seam. Implementations own device enumeration and worker
/// thread creation; the engine owns lifecycle, routing, mixing and diagnostics.
pub trait MediaPlatform: Send {
    fn name(&self) -> &str;

    /// Runtime capability states for external media sources. Platforms that
    /// do not override this report everything unavailable.
    fn capabilities(&self) -> MediaCapabilities {
        MediaCapabilities::default()
    }

    fn enumerate_audio_inputs(&self) -> Result<Vec<AudioDeviceInfo>, String>;
    fn enumerate_audio_outputs(&self) -> Result<Vec<AudioDeviceInfo>, String>;
    fn enumerate_cameras(&self) -> Result<Vec<CameraDeviceInfo>, String>;
    fn start_audio_capture(
        &self,
        request: AudioCaptureRequest,
    ) -> Result<Box<dyn MediaHandle>, String>;
    fn start_audio_monitor(
        &self,
        request: AudioMonitorRequest,
    ) -> Result<Box<dyn MediaHandle>, String>;
    fn start_camera_capture(
        &self,
        request: CameraCaptureRequest,
    ) -> Result<Box<dyn MediaHandle>, String>;
    fn start_media_file(&self, request: MediaFileRequest) -> Result<Box<dyn MediaHandle>, String>;

    fn enumerate_desktop_displays(&self) -> Result<Vec<DesktopDisplayInfo>, String> {
        Ok(Vec::new())
    }

    fn enumerate_desktop_windows(&self) -> Result<Vec<DesktopWindowInfo>, String> {
        Ok(Vec::new())
    }

    fn enumerate_ndi_sources(&self, _timeout_ms: u64) -> Result<Vec<NdiSourceInfo>, String> {
        Err("NDI runtime not configured on this platform.".into())
    }

    fn ndi_runtime_info(&self) -> Option<String> {
        None
    }

    fn start_screen_capture(
        &self,
        _request: ScreenCaptureRequest,
    ) -> Result<Box<dyn MediaHandle>, String> {
        Err("Display/window capture is not implemented on this platform.".into())
    }

    fn start_browser_capture(
        &self,
        _request: BrowserCaptureRequest,
    ) -> Result<Box<dyn MediaHandle>, String> {
        Err("Browser capture is not implemented on this platform.".into())
    }

    fn start_ndi_capture(
        &self,
        _request: NdiCaptureRequest,
    ) -> Result<Box<dyn MediaHandle>, String> {
        Err("NDI capture is not implemented on this platform.".into())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum PlaybackState {
    #[default]
    Stopped,
    Playing,
    Paused,
    Ended,
}

impl PlaybackState {
    pub fn label(self) -> &'static str {
        match self {
            Self::Stopped => "Stopped",
            Self::Playing => "Playing",
            Self::Paused => "Paused",
            Self::Ended => "Ended",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct MediaPlaybackSnapshot {
    pub state: PlaybackState,
    pub position_ms: u64,
    pub duration_ms: u64,
    pub loop_playback: bool,
    pub segment: u64,
    #[serde(default = "default_playback_volume")]
    pub volume: f32,
    #[serde(default = "default_playback_rate")]
    pub playback_rate: f32,
}

pub fn default_playback_volume() -> f32 {
    1.0
}

pub fn default_playback_rate() -> f32 {
    1.0
}

struct PlaybackInner {
    state: PlaybackState,
    position_ms: u64,
    duration_ms: u64,
    loop_playback: bool,
    segment: u64,
    control_revision: u64,
    volume: f32,
    playback_rate: f32,
}

/// Shared playback state/command block for one media-file source. Control
/// methods are called by the engine/UI thread; decoder worker threads observe
/// `segment`/`control_revision` between frames/chunks and restart ffmpeg on
/// pause/stop/seek transitions.
pub struct MediaPlaybackControl {
    inner: Mutex<PlaybackInner>,
    changed: Condvar,
}

impl std::fmt::Debug for MediaPlaybackControl {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("MediaPlaybackControl")
            .field("snapshot", &self.snapshot())
            .finish()
    }
}

impl MediaPlaybackControl {
    pub fn new(loop_playback: bool) -> Self {
        Self {
            inner: Mutex::new(PlaybackInner {
                state: PlaybackState::Playing,
                position_ms: 0,
                duration_ms: 0,
                loop_playback,
                segment: 0,
                control_revision: 0,
                volume: 1.0,
                playback_rate: 1.0,
            }),
            changed: Condvar::new(),
        }
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, PlaybackInner> {
        self.inner
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    pub fn snapshot(&self) -> MediaPlaybackSnapshot {
        let inner = self.lock();
        MediaPlaybackSnapshot {
            state: inner.state,
            position_ms: inner.position_ms,
            duration_ms: inner.duration_ms,
            loop_playback: inner.loop_playback,
            segment: inner.segment,
            volume: inner.volume,
            playback_rate: inner.playback_rate,
        }
    }

    pub fn set_duration_ms(&self, duration_ms: u64) {
        let mut inner = self.lock();
        inner.duration_ms = duration_ms;
        self.changed.notify_all();
    }

    pub fn update_position_ms(&self, position_ms: u64) {
        let mut inner = self.lock();
        let clamped = if inner.duration_ms > 0 {
            position_ms.min(inner.duration_ms)
        } else {
            position_ms
        };
        inner.position_ms = clamped;
    }

    pub fn play(&self) {
        let mut inner = self.lock();
        if inner.state != PlaybackState::Playing {
            if inner.state == PlaybackState::Ended
                || (inner.duration_ms > 0 && inner.position_ms >= inner.duration_ms)
            {
                inner.position_ms = 0;
            }
            inner.state = PlaybackState::Playing;
            inner.segment = inner.segment.wrapping_add(1);
            self.changed.notify_all();
        }
    }

    pub fn pause(&self) {
        let mut inner = self.lock();
        if inner.state == PlaybackState::Playing {
            inner.state = PlaybackState::Paused;
            inner.control_revision = inner.control_revision.wrapping_add(1);
            self.changed.notify_all();
        }
    }

    pub fn stop(&self) {
        let mut inner = self.lock();
        inner.state = PlaybackState::Stopped;
        inner.position_ms = 0;
        inner.segment = inner.segment.wrapping_add(1);
        self.changed.notify_all();
    }

    pub fn seek(&self, position_ms: u64) {
        let mut inner = self.lock();
        inner.position_ms = if inner.duration_ms > 0 {
            position_ms.min(inner.duration_ms)
        } else {
            position_ms
        };
        inner.segment = inner.segment.wrapping_add(1);
        if inner.state == PlaybackState::Ended {
            inner.state = PlaybackState::Paused;
        }
        self.changed.notify_all();
    }

    pub fn set_loop_playback(&self, loop_playback: bool) {
        let mut inner = self.lock();
        if inner.loop_playback != loop_playback {
            inner.loop_playback = loop_playback;
            self.changed.notify_all();
        }
    }

    pub fn set_volume(&self, volume: f32) {
        let volume = if volume.is_finite() {
            volume.clamp(0.0, 1.0)
        } else {
            1.0
        };
        let mut inner = self.lock();
        if (inner.volume - volume).abs() > 0.001 {
            inner.volume = volume;
            self.changed.notify_all();
        }
    }

    pub fn set_playback_rate(&self, rate: f32) {
        let rate = if rate.is_finite() {
            rate.clamp(0.25, 4.0)
        } else {
            1.0
        };
        let mut inner = self.lock();
        if (inner.playback_rate - rate).abs() > 0.001 {
            inner.playback_rate = rate;
            inner.control_revision = inner.control_revision.wrapping_add(1);
            self.changed.notify_all();
        }
    }

    /// Called by decoder workers when a non-looping file reaches EOF.
    pub fn mark_ended(&self) {
        let mut inner = self.lock();
        if inner.loop_playback && inner.state == PlaybackState::Playing {
            inner.position_ms = 0;
            inner.segment = inner.segment.wrapping_add(1);
        } else {
            if inner.duration_ms > 0 {
                inner.position_ms = inner.duration_ms;
            }
            inner.state = PlaybackState::Ended;
        }
        self.changed.notify_all();
    }

    /// Called by decoder workers on loop restart.
    pub fn restart_segment(&self) {
        let mut inner = self.lock();
        inner.position_ms = 0;
        inner.segment = inner.segment.wrapping_add(1);
        self.changed.notify_all();
    }

    pub fn segment(&self) -> u64 {
        self.lock().segment
    }

    pub fn control_revision(&self) -> u64 {
        self.lock().control_revision
    }

    pub fn is_playing(&self) -> bool {
        self.lock().state == PlaybackState::Playing
    }

    pub fn position_ms(&self) -> u64 {
        self.lock().position_ms
    }

    /// Decoder worker wait helper: blocks until playing or stopped for a short
    /// max interval so stop requests are observed promptly.
    pub fn wait_until_playing_or_stopped(&self, max_wait: Duration) -> (PlaybackState, u64, u64) {
        let mut inner = self.lock();
        let deadline = Instant::now() + max_wait;
        loop {
            if matches!(inner.state, PlaybackState::Playing | PlaybackState::Stopped) {
                return (inner.state, inner.position_ms, inner.segment);
            }
            let now = Instant::now();
            if now >= deadline {
                return (inner.state, inner.position_ms, inner.segment);
            }
            let (guard, _) = self
                .changed
                .wait_timeout(inner, deadline - now)
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            inner = guard;
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AudioMonitorSettings {
    pub enabled: bool,
    pub device_id: String,
    pub volume: f32,
}

impl Default for AudioMonitorSettings {
    fn default() -> Self {
        Self {
            enabled: false,
            device_id: String::new(),
            volume: 0.7,
        }
    }
}

impl AudioMonitorSettings {
    pub fn normalized(&self) -> Self {
        Self {
            enabled: self.enabled,
            device_id: self.device_id.trim().to_string(),
            volume: if self.volume.is_finite() {
                self.volume.clamp(0.0, 1.0)
            } else {
                0.7
            },
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AudioEngineSettings {
    pub mode: AudioSourceSetting,
    pub input_device_id: String,
    pub mic_gain: f32,
    pub mic_muted: bool,
    pub scene_gain: f32,
    pub scene_muted: bool,
    pub delay_ms: u32,
    pub monitor: AudioMonitorSettings,
}

impl Default for AudioEngineSettings {
    fn default() -> Self {
        Self {
            mode: AudioSourceSetting::Silent,
            input_device_id: String::new(),
            mic_gain: 1.0,
            mic_muted: false,
            scene_gain: 1.0,
            scene_muted: false,
            delay_ms: 0,
            monitor: AudioMonitorSettings::default(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum AudioChannelSource {
    Microphone { device_id: String },
    SceneInput { device_id: String },
    Media { source_key: String },
    Ndi { source_key: String },
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AudioChannelRequirement {
    pub key: String,
    pub label: String,
    pub kind: AudioChannelKind,
    pub source: AudioChannelSource,
    pub gain: f32,
    pub muted: bool,
    pub on_air: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VideoSourceRequirement {
    pub key: String,
    pub label: String,
    pub kind: VideoSourceKind,
    pub device_id: String,
    pub element_id: String,
    pub src: String,
    pub requested_width: u32,
    pub requested_height: u32,
    pub requested_fps: u32,
    pub loop_playback: bool,
    pub audio_enabled: bool,
    pub volume: f32,
    #[serde(default = "default_playback_rate")]
    pub playback_rate: f32,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct MediaRequirements {
    pub video_sources: Vec<VideoSourceRequirement>,
    pub audio_channels: Vec<AudioChannelRequirement>,
    pub audio: AudioEngineSettings,
    #[serde(default)]
    pub ndi: NdiReceiveConfig,
    pub timestamp_ms: u64,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct AudioDiagnostics {
    pub backend: String,
    pub sample_rate: u32,
    pub channels: u16,
    pub buffer_frames: u32,
    pub mode: AudioSourceSetting,
    pub delay_ms: u32,
    pub configured_offset_ms: f32,
    pub input_device_id: String,
    pub input_device_name: String,
    pub input_device_sample_rate: u32,
    pub input_device_channels: u16,
    pub input_active: bool,
    pub input_error: Option<String>,
    pub input_restarts: u64,
    pub monitor_enabled: bool,
    pub monitor_device_id: String,
    pub monitor_device_name: String,
    pub monitor_device_sample_rate: u32,
    pub monitor_device_channels: u16,
    pub monitor_active: bool,
    pub monitor_error: Option<String>,
    pub monitor_restarts: u64,
    pub input_left: f32,
    pub input_right: f32,
    pub scene_left: f32,
    pub scene_right: f32,
    pub programme_left: f32,
    pub programme_right: f32,
    pub programme_rms: f32,
    pub peak_db: f32,
    pub channel_levels: Vec<AudioChannelLevel>,
    pub underruns: u64,
    pub overruns: u64,
    pub errors: u64,
    pub last_error: Option<String>,
    pub audio_clock_us: u64,
    pub drift_ms: f32,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct VideoDiagnostics {
    pub backend: String,
    pub sources: Vec<VideoSourceDiagnostics>,
    pub active_sources: usize,
    pub error_sources: usize,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct MediaDiagnostics {
    pub platform: String,
    pub engine_started: bool,
    pub devices: MediaDeviceCatalog,
    pub audio: AudioDiagnostics,
    pub video: VideoDiagnostics,
    pub sync: SyncSnapshot,
}

struct VideoSessionState {
    requirement: VideoSourceRequirement,
    resolved_device_id: String,
    ndi_config: NdiReceiveConfig,
    handle: Option<Box<dyn MediaHandle>>,
    status: Option<Arc<MediaThreadStatus>>,
    control: Option<Arc<MediaPlaybackControl>>,
    audio_ring: Option<Arc<PcmRing>>,
    attempts: u32,
    retry_at_ms: u64,
    last_error: Option<String>,
    phase: MediaSourcePhase,
    restart_count: u64,
    ever_started: bool,
    unsupported: bool,
}

impl VideoSessionState {
    fn same_config(
        &self,
        requirement: &VideoSourceRequirement,
        resolved_device: &str,
        ndi_config: &NdiReceiveConfig,
    ) -> bool {
        self.requirement.kind == requirement.kind
            && self.requirement.device_id == requirement.device_id
            && self.requirement.src == requirement.src
            && self.requirement.requested_width == requirement.requested_width
            && self.requirement.requested_height == requirement.requested_height
            && self.requirement.requested_fps == requirement.requested_fps
            && self.resolved_device_id == resolved_device
            && (requirement.kind != VideoSourceKind::Ndi || &self.ndi_config == ndi_config)
    }
}

struct AudioCaptureState {
    device_id: String,
    format: AudioFormat,
    handle: Option<Box<dyn MediaHandle>>,
    status: Option<Arc<MediaThreadStatus>>,
    ring: Arc<PcmRing>,
    attempts: u32,
    retry_at_ms: u64,
    last_error: Option<String>,
    restarts: u64,
    ever_started: bool,
}

struct AudioMonitorState {
    device_id: String,
    format: AudioFormat,
    handle: Option<Box<dyn MediaHandle>>,
    status: Option<Arc<MediaThreadStatus>>,
    ring: Arc<PcmRing>,
    attempts: u32,
    retry_at_ms: u64,
    last_error: Option<String>,
    restarts: u64,
    ever_started: bool,
}

struct AudioRuntime {
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
    plan_tx: Sender<Arc<MixerPlan>>,
    meters: Arc<AudioMeterState>,
}

impl AudioRuntime {
    fn start() -> Self {
        let stop = Arc::new(AtomicBool::new(false));
        let meters = Arc::new(AudioMeterState::new());
        let (plan_tx, plan_rx): (Sender<Arc<MixerPlan>>, Receiver<Arc<MixerPlan>>) =
            mpsc::channel();
        let thread_stop = stop.clone();
        let thread_meters = meters.clone();
        let thread = thread::Builder::new()
            .name("broadcast-audio-mixer".into())
            .spawn(move || audio_runtime_loop(plan_rx, thread_stop, thread_meters))
            .ok();
        Self {
            stop,
            thread,
            plan_tx,
            meters,
        }
    }

    fn stop(&mut self) {
        self.stop.store(true, Ordering::Release);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

impl Drop for AudioRuntime {
    fn drop(&mut self) {
        self.stop();
    }
}

fn audio_runtime_loop(
    plan_rx: Receiver<Arc<MixerPlan>>,
    stop: Arc<AtomicBool>,
    meters: Arc<AudioMeterState>,
) {
    let format = AudioFormat {
        sample_rate: ENGINE_SAMPLE_RATE,
        channels: ENGINE_CHANNELS,
    };
    let mut mixer = ProgrammeAudioMixer::new(format, ENGINE_BLOCK_FRAMES, meters);
    let mut plan = Arc::new(MixerPlan {
        format,
        block_frames: ENGINE_BLOCK_FRAMES,
        ..MixerPlan::default()
    });
    let block_duration =
        Duration::from_secs_f64(ENGINE_BLOCK_FRAMES as f64 / ENGINE_SAMPLE_RATE as f64);
    let mut next_block = Instant::now();
    while !stop.load(Ordering::Acquire) {
        while let Ok(next) = plan_rx.try_recv() {
            plan = next;
            mixer.configure(&plan);
        }
        mixer.process_block(&plan);
        next_block += block_duration;
        let now = Instant::now();
        if next_block > now {
            thread::sleep(next_block - now);
        } else if now.duration_since(next_block) > Duration::from_millis(100) {
            next_block = now;
        }
    }
}

/// Owns media devices, workers, the Programme audio mixer and shared video
/// frame store. Construct dormant with a platform; call [`MediaEngine::start`]
/// to enumerate devices and start the audio runtime.
pub struct MediaEngine {
    platform: Box<dyn MediaPlatform>,
    started: bool,
    timebase: MediaTimebase,
    store: Arc<MediaFrameStore>,
    catalog: MediaDeviceCatalog,
    monitor_settings: AudioMonitorSettings,
    programme_audio_sink: Option<Arc<ProgrammeAudioSink>>,
    video_sessions: HashMap<String, VideoSessionState>,
    audio_captures: HashMap<String, AudioCaptureState>,
    audio_monitor: Option<AudioMonitorState>,
    audio_runtime: Option<AudioRuntime>,
    current_mix_plan: Option<Arc<MixerPlan>>,
    plan_revision: u64,
    last_requirements: Option<MediaRequirements>,
    clock: MediaClock,
    audio_restarts: u64,
    video_restarts: u64,
    media_errors: u64,
    last_media_error: Option<String>,
    peak_av_offset_ms: f32,
    peak_drift_ms: f32,
}

impl std::fmt::Debug for MediaEngine {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("MediaEngine")
            .field("platform", &self.platform.name())
            .field("started", &self.started)
            .field("video_sessions", &self.video_sessions.len())
            .field("audio_captures", &self.audio_captures.len())
            .field("monitor", &self.audio_monitor.is_some())
            .finish()
    }
}

impl MediaEngine {
    pub fn new(platform: Box<dyn MediaPlatform>) -> Self {
        Self {
            platform,
            started: false,
            timebase: MediaTimebase::new(),
            store: Arc::new(MediaFrameStore::new()),
            catalog: MediaDeviceCatalog::default(),
            monitor_settings: AudioMonitorSettings::default(),
            programme_audio_sink: None,
            video_sessions: HashMap::new(),
            audio_captures: HashMap::new(),
            audio_monitor: None,
            audio_runtime: None,
            current_mix_plan: None,
            plan_revision: 0,
            last_requirements: None,
            clock: MediaClock::new(),
            audio_restarts: 0,
            video_restarts: 0,
            media_errors: 0,
            last_media_error: None,
            peak_av_offset_ms: 0.0,
            peak_drift_ms: 0.0,
        }
    }

    pub fn platform_name(&self) -> String {
        self.platform.name().to_string()
    }

    pub fn is_started(&self) -> bool {
        self.started
    }

    pub fn frames(&self) -> Arc<MediaFrameStore> {
        self.store.clone()
    }

    pub fn frames_payload(&self) -> Option<Arc<MediaFrameStore>> {
        Some(self.store.clone())
    }

    /// Latest measured audio-video presentation offset in milliseconds, using
    /// the monotonic session timestamps and the configured audio delay.
    pub fn latest_av_offset_ms(&self) -> f32 {
        let video_ts = self.store.latest_video_timestamp_us();
        let plan = self.current_mix_plan.clone().unwrap_or_default();
        let delay_us = plan.delay_ms as i64 * 1000;
        let meters = self.audio_meter_snapshot();
        if video_ts == 0 || meters.audio_clock_us == 0 {
            return 0.0;
        }
        let audio_ts = meters.audio_clock_us.saturating_add_signed(delay_us);
        (audio_ts as i128 - video_ts as i128) as f32 / 1000.0
    }

    pub fn timebase(&self) -> MediaTimebase {
        self.timebase
    }

    pub fn catalog(&self) -> &MediaDeviceCatalog {
        &self.catalog
    }

    pub fn monitor_settings(&self) -> &AudioMonitorSettings {
        &self.monitor_settings
    }

    pub fn set_monitor_settings(&mut self, settings: AudioMonitorSettings) {
        self.monitor_settings = settings.normalized();
    }

    /// Attach the Phase 4 Programme audio consumer sink. Routing is refreshed
    /// on the next media sync/tick.
    pub fn set_programme_audio_sink(&mut self, sink: Option<Arc<ProgrammeAudioSink>>) {
        self.programme_audio_sink = sink;
        if let Some(requirements) = self.last_requirements.clone() {
            self.rebuild_mixer_plan(&requirements);
        }
    }

    pub fn update_monitor_settings<F>(&mut self, update: F)
    where
        F: FnOnce(&mut AudioMonitorSettings),
    {
        let mut settings = self.monitor_settings.clone();
        update(&mut settings);
        self.monitor_settings = settings.normalized();
    }

    /// Enumerate audio/camera devices from the platform. Errors are kept in
    /// the catalogue rather than hidden; no fake devices are inserted.
    pub fn refresh_catalog(&mut self, now_ms: u64) {
        let mut catalog = MediaDeviceCatalog {
            platform: self.platform.name().to_string(),
            refreshed_at_ms: now_ms,
            capabilities: self.platform.capabilities(),
            ..MediaDeviceCatalog::default()
        };
        match self.platform.enumerate_audio_inputs() {
            Ok(devices) => catalog.audio_inputs = devices,
            Err(error) => catalog.errors.push(format!("Audio inputs: {error}")),
        }
        match self.platform.enumerate_audio_outputs() {
            Ok(devices) => catalog.audio_outputs = devices,
            Err(error) => catalog.errors.push(format!("Audio outputs: {error}")),
        }
        match self.platform.enumerate_cameras() {
            Ok(devices) => catalog.cameras = devices,
            Err(error) => catalog.errors.push(format!("Cameras: {error}")),
        }
        match self.platform.enumerate_desktop_displays() {
            Ok(displays) => catalog.desktop_displays = displays,
            Err(error) => catalog.errors.push(format!("Displays: {error}")),
        }
        match self.platform.enumerate_desktop_windows() {
            Ok(windows) => catalog.desktop_windows = windows,
            Err(error) => catalog.errors.push(format!("Windows: {error}")),
        }
        catalog.ndi_runtime = self.platform.ndi_runtime_info();
        match self.platform.enumerate_ndi_sources(200) {
            Ok(sources) => {
                catalog.ndi_sources = sources;
                catalog.ndi_error = None;
            }
            Err(error) => {
                catalog.ndi_error = Some(error);
            }
        }
        self.catalog = catalog;
    }

    pub fn start(&mut self, now_ms: u64) {
        if self.started {
            return;
        }
        self.started = true;
        self.timebase = MediaTimebase::new();
        self.refresh_catalog(now_ms);
        self.clock.reset();
        self.audio_runtime = Some(AudioRuntime::start());
        let default_plan = Arc::new(MixerPlan {
            format: AudioFormat {
                sample_rate: ENGINE_SAMPLE_RATE,
                channels: ENGINE_CHANNELS,
            },
            block_frames: ENGINE_BLOCK_FRAMES,
            revision: 0,
            ..MixerPlan::default()
        });
        if let Some(runtime) = &self.audio_runtime {
            let _ = runtime.plan_tx.send(default_plan.clone());
        }
        self.current_mix_plan = Some(default_plan);
    }

    pub fn stop(&mut self) {
        if !self.started {
            return;
        }
        // Ask the mixer to silence before tearing down worker threads.
        if let Some(runtime) = &self.audio_runtime {
            let silent = Arc::new(MixerPlan::default());
            let _ = runtime.plan_tx.send(silent);
        }
        let sessions = std::mem::take(&mut self.video_sessions);
        for (key, mut session) in sessions {
            stop_video_session(&mut session);
            self.store.remove_source(&key);
        }
        let captures = std::mem::take(&mut self.audio_captures);
        for (_, mut capture) in captures {
            stop_capture(&mut capture);
        }
        if let Some(mut monitor) = self.audio_monitor.take() {
            stop_monitor(&mut monitor);
        }
        if let Some(mut runtime) = self.audio_runtime.take() {
            runtime.stop();
        }
        self.current_mix_plan = None;
        self.started = false;
        self.last_requirements = None;
    }

    fn resolve_input_device_id(&self, requested: &str, fallback: &str) -> String {
        let candidate = if requested.is_empty() || requested == "default" {
            if !fallback.is_empty() && fallback != "default" {
                fallback
            } else {
                ""
            }
        } else {
            requested
        };
        if candidate.is_empty() || candidate == "default" {
            self.catalog
                .audio_inputs
                .iter()
                .find(|device| device.is_default)
                .or_else(|| self.catalog.audio_inputs.first())
                .map(|device| device.id.clone())
                .unwrap_or_else(|| "default".into())
        } else {
            candidate.to_string()
        }
    }

    fn resolve_output_device_id(&self, requested: &str) -> String {
        if requested.is_empty() || requested == "default" {
            self.catalog
                .audio_outputs
                .iter()
                .find(|device| device.is_default)
                .or_else(|| self.catalog.audio_outputs.first())
                .map(|device| device.id.clone())
                .unwrap_or_else(|| "default".into())
        } else {
            requested.to_string()
        }
    }

    fn resolve_camera_device_id(&self, requested: &str) -> String {
        if requested.is_empty() || requested == "default" {
            self.catalog
                .cameras
                .first()
                .map(|camera| camera.id.clone())
                .unwrap_or_else(|| "default".into())
        } else {
            requested.to_string()
        }
    }

    fn audio_device_name(&self, id: &str, output: bool) -> String {
        let found = if output {
            self.catalog.output_device(id)
        } else {
            self.catalog.input_device(id)
        };
        found.map(|device| device.name.clone()).unwrap_or_else(|| {
            if id.is_empty() {
                "(none)".into()
            } else {
                id.to_string()
            }
        })
    }

    /// Reconcile engine resources with the current scene/config requirements.
    /// Safe to call every UI tick: unchanged sessions are reused, removed
    /// sources are released, failed devices retry with backoff and the mixer
    /// plan is only republished when routing actually changes.
    pub fn sync(&mut self, requirements: &MediaRequirements, now_ms: u64) {
        self.last_requirements = Some(requirements.clone());
        if !self.started {
            return;
        }
        self.clock.set_offset_ms(requirements.audio.delay_ms as f32);
        self.monitor_settings = requirements.audio.monitor.normalized();

        // ----- Video/media sessions --------------------------------------
        let mut desired_video: BTreeMap<String, VideoSourceRequirement> = BTreeMap::new();
        for source in &requirements.video_sources {
            desired_video
                .entry(source.key.clone())
                .or_insert_with(|| source.clone());
        }
        for (key, source) in &desired_video {
            self.store.configure_source(VideoSourceDiagnostics {
                key: key.clone(),
                label: source.label.clone(),
                kind: source.kind,
                phase: match source.kind {
                    VideoSourceKind::MediaFile => MediaSourcePhase::Loading,
                    _ => MediaSourcePhase::Running,
                },
                device_id: source.device_id.clone(),
                src: source.src.clone(),
                requested_width: source.requested_width,
                requested_height: source.requested_height,
                requested_fps: source.requested_fps,
                loop_playback: source.loop_playback,
                ..VideoSourceDiagnostics::default()
            });
        }
        let mut sessions = std::mem::take(&mut self.video_sessions);
        let stale_keys: Vec<String> = sessions
            .keys()
            .filter(|key| !desired_video.contains_key(*key))
            .cloned()
            .collect();
        for key in stale_keys {
            if let Some(mut session) = sessions.remove(&key) {
                stop_video_session(&mut session);
                self.store.remove_source(&key);
            }
        }
        for (key, source) in &desired_video {
            let resolved_device = match source.kind {
                VideoSourceKind::Camera | VideoSourceKind::VideoDevice => {
                    self.resolve_camera_device_id(&source.device_id)
                }
                _ => source.device_id.clone(),
            };
            let recreate = sessions
                .get(key)
                .is_some_and(|session| !session.same_config(source, &resolved_device, &requirements.ndi));
            if recreate {
                if let Some(mut session) = sessions.remove(key) {
                    stop_video_session(&mut session);
                }
            }
            if !sessions.contains_key(key) {
                let mut state =
                    new_video_session(source, resolved_device, &self.store, &requirements.ndi);
                if !state.unsupported {
                    let mut error = None;
                    start_video_attempt(
                        self.platform.as_ref(),
                        &self.store,
                        self.timebase,
                        key,
                        &mut state,
                        now_ms,
                        &mut error,
                    );
                    if let Some(error) = error {
                        self.media_errors = self.media_errors.saturating_add(1);
                        self.last_media_error = Some(error);
                    }
                } else {
                    self.store.set_status(
                        key,
                        MediaSourcePhase::Unsupported,
                        state.last_error.clone(),
                        None,
                        None,
                        Some(source.loop_playback),
                    );
                }
                sessions.insert(key.clone(), state);
            } else if let Some(state) = sessions.get_mut(key) {
                let loop_changed = state.requirement.loop_playback != source.loop_playback;
                let volume_changed = (state.requirement.volume - source.volume).abs() > 0.001;
                let rate_changed =
                    (state.requirement.playback_rate - source.playback_rate).abs() > 0.001;
                state.requirement = source.clone();
                if let Some(control) = &state.control {
                    if loop_changed {
                        control.set_loop_playback(source.loop_playback);
                    }
                    if volume_changed {
                        control.set_volume(source.volume);
                    }
                    if rate_changed {
                        control.set_playback_rate(source.playback_rate);
                    }
                }
            }
        }
        for (key, source) in &desired_video {
            if let Some(state) = sessions.get_mut(key) {
                if !state.unsupported {
                    let recovered = service_video_session(
                        self.platform.as_ref(),
                        &self.store,
                        self.timebase,
                        key,
                        state,
                        now_ms,
                    );
                    if let Some(error) = recovered {
                        self.media_errors = self.media_errors.saturating_add(1);
                        self.last_media_error = Some(error);
                    }
                    if state.phase == MediaSourcePhase::Running
                        || state.phase == MediaSourcePhase::Playing
                        || state.phase == MediaSourcePhase::Paused
                    {
                        if let Some(control) = &state.control {
                            let playback = control.snapshot();
                            let phase = match playback.state {
                                PlaybackState::Playing => MediaSourcePhase::Playing,
                                PlaybackState::Paused => MediaSourcePhase::Paused,
                                PlaybackState::Stopped => MediaSourcePhase::Stopped,
                                PlaybackState::Ended => MediaSourcePhase::Ended,
                            };
                            self.store.set_status(
                                key,
                                phase,
                                None,
                                Some(playback.position_ms),
                                Some(playback.duration_ms),
                                Some(playback.loop_playback),
                            );
                        }
                    }
                } else {
                    let message = state.last_error.clone();
                    self.store.set_status(
                        key,
                        MediaSourcePhase::Unsupported,
                        message,
                        None,
                        None,
                        Some(source.loop_playback),
                    );
                }
            }
        }
        self.video_sessions = sessions;

        // ----- Audio capture devices -------------------------------------
        let mut desired_captures: BTreeSet<String> = BTreeSet::new();
        let mode = requirements.audio.mode;
        if matches!(mode, AudioSourceSetting::Device | AudioSourceSetting::Mix) {
            let input = self.resolve_input_device_id(&requirements.audio.input_device_id, "");
            desired_captures.insert(input);
        }
        if matches!(mode, AudioSourceSetting::Program | AudioSourceSetting::Mix) {
            for channel in &requirements.audio_channels {
                match &channel.source {
                    AudioChannelSource::SceneInput { device_id } => {
                        desired_captures.insert(self.resolve_input_device_id(
                            device_id,
                            &requirements.audio.input_device_id,
                        ));
                    }
                    AudioChannelSource::Microphone { device_id } => {
                        desired_captures.insert(self.resolve_input_device_id(
                            device_id,
                            &requirements.audio.input_device_id,
                        ));
                    }
                    AudioChannelSource::Media { .. } | AudioChannelSource::Ndi { .. } => {}
                }
            }
        }
        let mut captures = std::mem::take(&mut self.audio_captures);
        let stale_captures: Vec<String> = captures
            .keys()
            .filter(|id| !desired_captures.contains(*id))
            .cloned()
            .collect();
        for id in stale_captures {
            if let Some(mut capture) = captures.remove(&id) {
                stop_capture(&mut capture);
            }
        }
        for device_id in &desired_captures {
            if !captures.contains_key(device_id) {
                let mut capture = new_capture_state(device_id.clone());
                let mut error = None;
                start_capture_attempt(
                    self.platform.as_ref(),
                    self.timebase,
                    device_id,
                    &mut capture,
                    now_ms,
                    &mut error,
                );
                if let Some(error) = error {
                    self.media_errors = self.media_errors.saturating_add(1);
                    self.last_media_error = Some(error);
                }
                captures.insert(device_id.clone(), capture);
            }
        }
        for device_id in &desired_captures {
            if let Some(capture) = captures.get_mut(device_id) {
                if let Some(error) =
                    service_capture(self.platform.as_ref(), self.timebase, capture, now_ms)
                {
                    self.media_errors = self.media_errors.saturating_add(1);
                    self.last_media_error = Some(error);
                }
            }
        }
        self.audio_captures = captures;

        // ----- Audio monitor output --------------------------------------
        let monitor_wanted =
            requirements.audio.monitor.enabled && mode != AudioSourceSetting::Silent;
        if monitor_wanted {
            let output_id = self.resolve_output_device_id(&requirements.audio.monitor.device_id);
            let recreate = self
                .audio_monitor
                .as_ref()
                .is_some_and(|monitor| monitor.device_id != output_id);
            if recreate {
                if let Some(mut monitor) = self.audio_monitor.take() {
                    stop_monitor(&mut monitor);
                }
            }
            if self.audio_monitor.is_none() {
                let mut monitor = new_monitor_state(output_id);
                let mut error = None;
                start_monitor_attempt(
                    self.platform.as_ref(),
                    self.timebase,
                    &mut monitor,
                    now_ms,
                    &mut error,
                );
                if let Some(error) = error {
                    self.media_errors = self.media_errors.saturating_add(1);
                    self.last_media_error = Some(error);
                }
                self.audio_monitor = Some(monitor);
            }
            if let Some(monitor) = self.audio_monitor.as_mut() {
                if let Some(error) =
                    service_monitor(self.platform.as_ref(), self.timebase, monitor, now_ms)
                {
                    self.media_errors = self.media_errors.saturating_add(1);
                    self.last_media_error = Some(error);
                }
            }
        } else if let Some(mut monitor) = self.audio_monitor.take() {
            stop_monitor(&mut monitor);
        }

        // ----- Mixer plan ------------------------------------------------
        self.rebuild_mixer_plan(requirements);

        // Clear media audio rings that currently have no mixer consumer so
        // enabling a media layer's audio later does not replay stale samples.
        let consumed_media: BTreeSet<String> = self
            .current_mix_plan
            .as_ref()
            .map(|plan| {
                plan.sources
                    .iter()
                    .filter_map(|source| match &source.kind {
                        MixerSourceKind::Media { source_key } => Some(source_key.clone()),
                        _ => None,
                    })
                    .collect()
            })
            .unwrap_or_default();
        for (key, session) in &self.video_sessions {
            if let Some(ring) = &session.audio_ring {
                if !consumed_media.contains(key) {
                    ring.clear();
                }
            }
        }
    }

    fn rebuild_mixer_plan(&mut self, requirements: &MediaRequirements) {
        let Some(runtime) = &self.audio_runtime else {
            return;
        };
        let mut sources: Vec<MixerSource> = Vec::new();
        let mut source_index: HashMap<String, usize> = HashMap::new();
        let mut channels: Vec<MixerChannel> = Vec::new();
        let mode = requirements.audio.mode;

        let mut add_source = |id: String, kind: MixerSourceKind, ring: Arc<PcmRing>| -> usize {
            if let Some(index) = source_index.get(&id) {
                return *index;
            }
            let index = sources.len();
            sources.push(MixerSource {
                id: id.clone(),
                kind,
                ring,
            });
            source_index.insert(id, index);
            index
        };

        // Microphone bus: selected input device (only active in Device/Mix).
        if matches!(mode, AudioSourceSetting::Device | AudioSourceSetting::Mix) {
            let input_id = self.resolve_input_device_id(&requirements.audio.input_device_id, "");
            if let Some(capture) = self.audio_captures.get(&input_id) {
                if capture_active(capture) {
                    let index = add_source(
                        format!("capture:{input_id}"),
                        MixerSourceKind::CaptureDevice {
                            device_id: input_id.clone(),
                        },
                        capture.ring.clone(),
                    );
                    channels.push(MixerChannel {
                        key: "input:microphone".into(),
                        label: "Microphone / line".into(),
                        kind: AudioChannelKind::AudioInput,
                        bus: MixerBus::Microphone,
                        source_index: index,
                        gain: 1.0,
                        muted: false,
                        on_air: true,
                    });
                }
            }
        }

        // Scene channels: audio-input elements and media-file audio. Only the
        // Programme scene channels are supplied by the core; Preview media is
        // decoded for video but not mixed into the programme bus.
        if matches!(mode, AudioSourceSetting::Program | AudioSourceSetting::Mix) {
            let mut seen_keys = BTreeSet::new();
            for channel in &requirements.audio_channels {
                if !seen_keys.insert(channel.key.clone()) {
                    continue;
                }
                match &channel.source {
                    AudioChannelSource::SceneInput { device_id }
                    | AudioChannelSource::Microphone { device_id } => {
                        let resolved = self.resolve_input_device_id(
                            device_id,
                            &requirements.audio.input_device_id,
                        );
                        let Some(capture) = self.audio_captures.get(&resolved) else {
                            continue;
                        };
                        if !capture_active(capture) {
                            continue;
                        }
                        let index = add_source(
                            format!("capture:{resolved}"),
                            MixerSourceKind::CaptureDevice {
                                device_id: resolved,
                            },
                            capture.ring.clone(),
                        );
                        channels.push(MixerChannel {
                            key: channel.key.clone(),
                            label: channel.label.clone(),
                            kind: channel.kind,
                            bus: MixerBus::Scene,
                            source_index: index,
                            gain: clamp_gain(channel.gain),
                            muted: channel.muted,
                            on_air: channel.on_air,
                        });
                    }
                    AudioChannelSource::Media { source_key } => {
                        let Some(session) = self.video_sessions.get(source_key) else {
                            continue;
                        };
                        if session.phase == MediaSourcePhase::Error
                            || session.phase == MediaSourcePhase::Unsupported
                        {
                            continue;
                        }
                        let Some(ring) = &session.audio_ring else {
                            continue;
                        };
                        let index = add_source(
                            source_key.clone(),
                            MixerSourceKind::Media {
                                source_key: source_key.clone(),
                            },
                            ring.clone(),
                        );
                        channels.push(MixerChannel {
                            key: channel.key.clone(),
                            label: channel.label.clone(),
                            kind: AudioChannelKind::Media,
                            bus: MixerBus::Scene,
                            source_index: index,
                            gain: clamp_gain(channel.gain),
                            muted: channel.muted,
                            on_air: channel.on_air,
                        });
                    }
                    AudioChannelSource::Ndi { source_key } => {
                        let Some(session) = self.video_sessions.get(source_key) else {
                            continue;
                        };
                        if session.phase == MediaSourcePhase::Error
                            || session.phase == MediaSourcePhase::Unsupported
                        {
                            continue;
                        }
                        let Some(ring) = &session.audio_ring else {
                            continue;
                        };
                        let index = add_source(
                            source_key.clone(),
                            MixerSourceKind::Media {
                                source_key: source_key.clone(),
                            },
                            ring.clone(),
                        );
                        channels.push(MixerChannel {
                            key: channel.key.clone(),
                            label: channel.label.clone(),
                            kind: AudioChannelKind::Ndi,
                            bus: MixerBus::Scene,
                            source_index: index,
                            gain: clamp_gain(channel.gain),
                            muted: channel.muted,
                            on_air: channel.on_air,
                        });
                    }
                }
            }
        }

        let monitor_ring = self.audio_monitor.as_ref().and_then(|monitor| {
            (monitor.handle.is_some()
                && monitor
                    .status
                    .as_ref()
                    .is_some_and(|status| status.is_running() && status.error().is_none()))
            .then(|| monitor.ring.clone())
        });
        let mut plan = MixerPlan {
            revision: self.plan_revision.wrapping_add(1),
            mode,
            format: AudioFormat {
                sample_rate: ENGINE_SAMPLE_RATE,
                channels: ENGINE_CHANNELS,
            },
            block_frames: ENGINE_BLOCK_FRAMES,
            mic_gain: clamp_gain(requirements.audio.mic_gain),
            mic_muted: requirements.audio.mic_muted,
            scene_gain: clamp_gain(requirements.audio.scene_gain),
            scene_muted: requirements.audio.scene_muted,
            delay_ms: requirements
                .audio
                .delay_ms
                .min(crate::audio::MAX_AUDIO_DELAY_MS),
            monitor_enabled: requirements.audio.monitor.enabled
                && mode != AudioSourceSetting::Silent
                && monitor_ring.is_some(),
            monitor_volume: requirements.audio.monitor.volume.clamp(0.0, 1.0),
            monitor_ring,
            programme_output: self.programme_audio_sink.clone(),
            sources,
            channels,
        };
        let unchanged = self
            .current_mix_plan
            .as_ref()
            .is_some_and(|existing| plans_equivalent(existing, &plan));
        if unchanged {
            return;
        }
        plan.revision = self.plan_revision.wrapping_add(1);
        self.plan_revision = plan.revision;
        let plan = Arc::new(plan);
        let _ = runtime.plan_tx.send(plan.clone());
        self.current_mix_plan = Some(plan);
    }

    /// Diagnostics + measured meters. Reads worker/store state without
    /// blocking audio/video worker threads (short mutexes only).
    pub fn diagnostics(&mut self) -> MediaDiagnostics {
        let plan = self
            .current_mix_plan
            .clone()
            .unwrap_or_else(|| Arc::new(MixerPlan::default()));
        let meters_snapshot = self
            .audio_runtime
            .as_ref()
            .map(|runtime| runtime.meters.snapshot(plan.channels.len()))
            .unwrap_or_default();
        let levels = channel_levels_from(&plan, &meters_snapshot);
        let input_id = self.resolve_input_device_id(
            &self
                .last_requirements
                .as_ref()
                .map(|r| r.audio.input_device_id.as_str())
                .unwrap_or(""),
            "",
        );
        let input_capture = self.audio_captures.get(&input_id);
        let input_active = input_capture.is_some_and(capture_active);
        let input_format = input_capture
            .and_then(|capture| {
                capture
                    .status
                    .as_ref()
                    .and_then(|status| status.negotiated_format())
            })
            .unwrap_or(plan.format);
        let monitor_format = self
            .audio_monitor
            .as_ref()
            .and_then(|monitor| {
                monitor
                    .status
                    .as_ref()
                    .and_then(|status| status.negotiated_format())
            })
            .unwrap_or(plan.format);
        let input_error = input_capture.and_then(|capture| {
            capture
                .last_error
                .clone()
                .or_else(|| capture.status.as_ref().and_then(|status| status.error()))
        });
        let input_restarts = self
            .audio_captures
            .values()
            .map(|capture| capture.restarts)
            .sum::<u64>();
        let monitor_enabled = self.monitor_settings.enabled;
        let monitor_device_id = self
            .audio_monitor
            .as_ref()
            .map(|monitor| monitor.device_id.clone())
            .unwrap_or_else(|| self.resolve_output_device_id(&self.monitor_settings.device_id));
        let monitor_active = self.audio_monitor.as_ref().is_some_and(|monitor| {
            monitor.handle.is_some()
                && monitor
                    .status
                    .as_ref()
                    .is_some_and(|status| status.is_running() && status.error().is_none())
        });
        let monitor_error = self.audio_monitor.as_ref().and_then(|monitor| {
            monitor
                .last_error
                .clone()
                .or_else(|| monitor.status.as_ref().and_then(|status| status.error()))
        });
        let monitor_restarts = self.audio_monitor.as_ref().map(|m| m.restarts).unwrap_or(0);

        let mut underruns = 0u64;
        let mut overruns = 0u64;
        for source in &plan.sources {
            underruns += source.ring.underruns();
            overruns += source.ring.overruns();
        }
        if let Some(ring) = &plan.monitor_ring {
            underruns += ring.underruns();
            overruns += ring.overruns();
        }

        let audio = AudioDiagnostics {
            backend: format!(
                "{} (native engine; mixer 48 kHz stereo)",
                self.platform.name()
            ),
            sample_rate: plan.format.sample_rate,
            channels: plan.format.channels,
            buffer_frames: ENGINE_BLOCK_FRAMES as u32,
            mode: plan.mode,
            delay_ms: plan.delay_ms,
            configured_offset_ms: plan.delay_ms as f32,
            input_device_id: input_id.clone(),
            input_device_name: self.audio_device_name(&input_id, false),
            input_device_sample_rate: input_format.sample_rate,
            input_device_channels: input_format.channels,
            input_active,
            input_error: input_error.clone(),
            input_restarts,
            monitor_enabled,
            monitor_device_id: monitor_device_id.clone(),
            monitor_device_name: self.audio_device_name(&monitor_device_id, true),
            monitor_device_sample_rate: monitor_format.sample_rate,
            monitor_device_channels: monitor_format.channels,
            monitor_active,
            monitor_error: monitor_error.clone(),
            monitor_restarts,
            input_left: meters_snapshot.input_left,
            input_right: meters_snapshot.input_right,
            scene_left: meters_snapshot.scene_left,
            scene_right: meters_snapshot.scene_right,
            programme_left: meters_snapshot.programme_left,
            programme_right: meters_snapshot.programme_right,
            programme_rms: meters_snapshot.programme_rms,
            peak_db: meters_snapshot.peak_db,
            channel_levels: levels,
            underruns,
            overruns,
            errors: self.media_errors,
            last_error: self
                .last_media_error
                .clone()
                .or(input_error)
                .or(monitor_error),
            audio_clock_us: meters_snapshot.audio_clock_us,
            drift_ms: meters_snapshot.audio_clock_drift_ms,
        };

        let sources = self.store.diagnostics();
        let active_sources = sources
            .iter()
            .filter(|source| {
                matches!(
                    source.phase,
                    MediaSourcePhase::Running
                        | MediaSourcePhase::Playing
                        | MediaSourcePhase::Paused
                )
            })
            .count();
        let error_sources = sources
            .iter()
            .filter(|source| {
                matches!(
                    source.phase,
                    MediaSourcePhase::Error | MediaSourcePhase::Unsupported
                )
            })
            .count();
        let video = VideoDiagnostics {
            backend: self.platform.name().to_string(),
            sources,
            active_sources,
            error_sources,
        };

        // Synchronisation diagnostics from the shared timeline. Video frame
        // timestamps and audio sample clock both derive from the monotonic
        // engine timebase; the configured delay shifts audio presentation.
        let video_ts = self.store.latest_video_timestamp_us();
        let audio_clock_us = meters_snapshot.audio_clock_us;
        let offset_us = plan.delay_ms as i64 * 1000;
        let (video_frames_received, _) = self.store.totals();
        let audio_chunks = (audio_clock_us as u64).saturating_mul(ENGINE_SAMPLE_RATE as u64)
            / 1_000_000
            / ENGINE_BLOCK_FRAMES as u64;
        let total_audio_restarts = self.total_audio_restarts();
        let total_video_restarts = self.total_video_restarts()
            + self
                .video_sessions
                .values()
                .map(|session| session.restart_count)
                .sum::<u64>();
        let mut sync = SyncSnapshot {
            last_video_timestamp_us: (video_ts > 0).then_some(video_ts),
            last_audio_timestamp_us: (audio_clock_us > 0)
                .then_some(audio_clock_us.saturating_add_signed(offset_us)),
            configured_offset_ms: plan.delay_ms as f32,
            audio_drift_ms: meters_snapshot.audio_clock_drift_ms,
            audio_peak_drift_ms: self.peak_drift_ms.max(meters_snapshot.audio_clock_drift_ms),
            audio_rate: 1.0,
            audio_discontinuities: total_audio_restarts,
            video_discontinuities: total_video_restarts,
            recovered_segments: total_audio_restarts.saturating_add(total_video_restarts),
            audio_chunks,
            video_frames: video_frames_received,
            ..SyncSnapshot::default()
        };
        if let (Some(v), Some(a)) = (sync.last_video_timestamp_us, sync.last_audio_timestamp_us) {
            let offset_ms = (a as i128 - v as i128) as f32 / 1000.0;
            sync.av_offset_ms = offset_ms;
            self.peak_av_offset_ms = self.peak_av_offset_ms.max(offset_ms.abs());
        }
        self.peak_drift_ms = self.peak_drift_ms.max(meters_snapshot.audio_clock_drift_ms);
        sync.peak_av_offset_ms = self.peak_av_offset_ms;
        sync.audio_peak_drift_ms = self.peak_drift_ms;
        // Keep the pure clock's offset/config for callers that inspect it.
        self.clock.set_offset_ms(plan.delay_ms as f32);

        MediaDiagnostics {
            platform: self.platform.name().to_string(),
            engine_started: self.started,
            devices: self.catalog.clone(),
            audio,
            video,
            sync,
        }
    }

    pub fn audio_meter_snapshot(&self) -> AudioMeterSnapshot {
        let plan = self.current_mix_plan.clone().unwrap_or_default();
        self.audio_runtime
            .as_ref()
            .map(|runtime| runtime.meters.snapshot(plan.channels.len()))
            .unwrap_or_default()
    }

    pub fn current_mixer_plan(&self) -> Option<Arc<MixerPlan>> {
        self.current_mix_plan.clone()
    }

    pub fn source_status(&self, key: &str) -> Option<(MediaSourcePhase, Option<String>)> {
        self.store.status(key)
    }

    pub fn source_diagnostics(&self, key: &str) -> Option<VideoSourceDiagnostics> {
        self.store.source_diagnostics(key)
    }

    pub fn active_video_source_keys(&self) -> Vec<String> {
        let mut keys: Vec<String> = self.video_sessions.keys().cloned().collect();
        keys.sort();
        keys
    }

    pub fn active_audio_device_ids(&self) -> Vec<String> {
        let mut keys: Vec<String> = self.audio_captures.keys().cloned().collect();
        keys.sort();
        keys
    }

    pub fn active_media_session_count(&self) -> usize {
        self.video_sessions
            .values()
            .filter(|session| session.control.is_some())
            .count()
    }

    pub fn total_audio_restarts(&self) -> u64 {
        self.audio_restarts
            + self
                .audio_captures
                .values()
                .map(|capture| capture.restarts)
                .sum::<u64>()
            + self.audio_monitor.as_ref().map(|m| m.restarts).unwrap_or(0)
    }

    pub fn total_video_restarts(&self) -> u64 {
        self.video_restarts
    }

    pub fn clock(&self) -> &MediaClock {
        &self.clock
    }

    // ----- Media playback controls --------------------------------------

    pub fn media_playback(&self, key: &str) -> Option<MediaPlaybackSnapshot> {
        self.video_sessions
            .get(key)
            .and_then(|session| session.control.as_ref())
            .map(|control| control.snapshot())
    }

    pub fn media_play(&mut self, key: &str) -> Result<(), String> {
        let session = self.video_sessions.get(key).ok_or_else(|| {
            "Media source is not active in Preview, Programme or the editor.".to_string()
        })?;
        let control = session
            .control
            .as_ref()
            .ok_or_else(|| "This source is not a media file.".to_string())?;
        control.play();
        self.update_media_store_status(key, control);
        Ok(())
    }

    pub fn media_pause(&mut self, key: &str) -> Result<(), String> {
        let session = self.video_sessions.get(key).ok_or_else(|| {
            "Media source is not active in Preview, Programme or the editor.".to_string()
        })?;
        let control = session
            .control
            .as_ref()
            .ok_or_else(|| "This source is not a media file.".to_string())?;
        control.pause();
        self.update_media_store_status(key, control);
        Ok(())
    }

    pub fn media_stop(&mut self, key: &str) -> Result<(), String> {
        let session = self.video_sessions.get(key).ok_or_else(|| {
            "Media source is not active in Preview, Programme or the editor.".to_string()
        })?;
        let control = session
            .control
            .as_ref()
            .ok_or_else(|| "This source is not a media file.".to_string())?;
        control.stop();
        self.update_media_store_status(key, control);
        Ok(())
    }

    pub fn media_seek(&mut self, key: &str, position_ms: u64) -> Result<(), String> {
        let session = self.video_sessions.get(key).ok_or_else(|| {
            "Media source is not active in Preview, Programme or the editor.".to_string()
        })?;
        let control = session
            .control
            .as_ref()
            .ok_or_else(|| "This source is not a media file.".to_string())?;
        control.seek(position_ms);
        self.update_media_store_status(key, control);
        Ok(())
    }

    pub fn media_set_loop(&mut self, key: &str, loop_playback: bool) -> Result<(), String> {
        let session = self.video_sessions.get(key).ok_or_else(|| {
            "Media source is not active in Preview, Programme or the editor.".to_string()
        })?;
        let control = session
            .control
            .as_ref()
            .ok_or_else(|| "This source is not a media file.".to_string())?;
        control.set_loop_playback(loop_playback);
        self.update_media_store_status(key, control);
        Ok(())
    }

    pub fn media_set_volume(&mut self, key: &str, volume: f32) -> Result<(), String> {
        let session = self.video_sessions.get(key).ok_or_else(|| {
            "Media source is not active in Preview, Programme or the editor.".to_string()
        })?;
        let control = session
            .control
            .as_ref()
            .ok_or_else(|| "This source is not a media file.".to_string())?;
        control.set_volume(volume);
        Ok(())
    }

    pub fn media_set_rate(&mut self, key: &str, rate: f32) -> Result<(), String> {
        let session = self.video_sessions.get(key).ok_or_else(|| {
            "Media source is not active in Preview, Programme or the editor.".to_string()
        })?;
        let control = session
            .control
            .as_ref()
            .ok_or_else(|| "This source is not a media file.".to_string())?;
        control.set_playback_rate(rate);
        Ok(())
    }

    fn update_media_store_status(&self, key: &str, control: &MediaPlaybackControl) {
        let playback = control.snapshot();
        let phase = match playback.state {
            PlaybackState::Playing => MediaSourcePhase::Playing,
            PlaybackState::Paused => MediaSourcePhase::Paused,
            PlaybackState::Stopped => MediaSourcePhase::Stopped,
            PlaybackState::Ended => MediaSourcePhase::Ended,
        };
        self.store.set_status(
            key,
            phase,
            None,
            Some(playback.position_ms),
            Some(playback.duration_ms),
            Some(playback.loop_playback),
        );
    }
}

impl Drop for MediaEngine {
    fn drop(&mut self) {
        self.stop();
    }
}

fn new_video_session(
    requirement: &VideoSourceRequirement,
    resolved_device_id: String,
    store: &Arc<MediaFrameStore>,
    ndi_config: &NdiReceiveConfig,
) -> VideoSessionState {
    let unsupported = false;
    let control = (requirement.kind == VideoSourceKind::MediaFile).then(|| {
        let control = Arc::new(MediaPlaybackControl::new(requirement.loop_playback));
        control.set_volume(requirement.volume);
        control.set_playback_rate(requirement.playback_rate);
        control
    });
    let audio_ring = match requirement.kind {
        VideoSourceKind::MediaFile | VideoSourceKind::Ndi
            if requirement.kind == VideoSourceKind::MediaFile
                || ndi_config.audio_enabled =>
        {
            Some(Arc::new(PcmRing::with_duration(
                ENGINE_SAMPLE_RATE,
                ENGINE_CHANNELS,
                500,
            )))
        }
        _ => None,
    };
    let _ = store;
    VideoSessionState {
        requirement: requirement.clone(),
        resolved_device_id,
        ndi_config: ndi_config.clone(),
        handle: None,
        status: None,
        control,
        audio_ring,
        attempts: 0,
        retry_at_ms: 0,
        last_error: None,
        phase: MediaSourcePhase::Idle,
        restart_count: 0,
        ever_started: false,
        unsupported,
    }
}

fn start_video_attempt(
    platform: &dyn MediaPlatform,
    store: &Arc<MediaFrameStore>,
    timebase: MediaTimebase,
    key: &str,
    state: &mut VideoSessionState,
    now_ms: u64,
    error_out: &mut Option<String>,
) {
    if state.unsupported {
        return;
    }
    let requirement = &state.requirement;
    let result: Result<Box<dyn MediaHandle>, String> = match requirement.kind {
        VideoSourceKind::Camera | VideoSourceKind::VideoDevice => {
            let status = Arc::new(MediaThreadStatus::new_running());
            state.status = Some(status.clone());
            platform.start_camera_capture(CameraCaptureRequest {
                key: key.to_string(),
                device_id: state.resolved_device_id.clone(),
                requested_width: requirement.requested_width,
                requested_height: requirement.requested_height,
                requested_fps: requirement.requested_fps,
                store: store.clone(),
                status,
                timebase,
            })
        }
        VideoSourceKind::MediaFile => {
            let path = requirement.src.trim();
            if path.is_empty() {
                Err("No media file selected.".into())
            } else if path.starts_with("http://")
                || path.starts_with("https://")
                || path.starts_with("asset://")
            {
                Err("Remote or asset media URLs are not opened by the native file decoder.".into())
            } else {
                let path = path.strip_prefix("file://").unwrap_or(path).to_string();
                let control = state.control.clone().unwrap_or_else(|| {
                    Arc::new(MediaPlaybackControl::new(requirement.loop_playback))
                });
                let status = Arc::new(MediaThreadStatus::new_running());
                state.status = Some(status.clone());
                platform.start_media_file(MediaFileRequest {
                    key: key.to_string(),
                    path,
                    loop_playback: requirement.loop_playback,
                    control,
                    store: store.clone(),
                    audio_ring: state.audio_ring.clone(),
                    status,
                    timebase,
                })
            }
        }
        VideoSourceKind::Display | VideoSourceKind::Window => {
            let status = Arc::new(MediaThreadStatus::new_running());
            state.status = Some(status.clone());
            platform.start_screen_capture(ScreenCaptureRequest {
                key: key.to_string(),
                source_id: requirement.device_id.clone(),
                is_window: requirement.kind == VideoSourceKind::Window,
                requested_width: requirement.requested_width,
                requested_height: requirement.requested_height,
                requested_fps: requirement.requested_fps,
                store: store.clone(),
                status,
                timebase,
            })
        }
        VideoSourceKind::Browser => {
            let status = Arc::new(MediaThreadStatus::new_running());
            state.status = Some(status.clone());
            platform.start_browser_capture(BrowserCaptureRequest {
                key: key.to_string(),
                url: requirement.src.clone(),
                requested_width: requirement.requested_width.max(160),
                requested_height: requirement.requested_height.max(90),
                requested_fps: requirement.requested_fps.clamp(1, 60).max(1),
                store: store.clone(),
                status,
                timebase,
            })
        }
        VideoSourceKind::Ndi => {
            let status = Arc::new(MediaThreadStatus::new_running());
            state.status = Some(status.clone());
            platform.start_ndi_capture(NdiCaptureRequest {
                key: key.to_string(),
                source_name: requirement.device_id.clone(),
                config: state.ndi_config.clone(),
                store: store.clone(),
                audio_ring: state.audio_ring.clone(),
                status,
                timebase,
            })
        }
    };
    match result {
        Ok(handle) => {
            let recovered = state.ever_started || state.last_error.is_some();
            if recovered {
                state.restart_count = state.restart_count.saturating_add(1);
                store.increment_restarts(key);
            }
            state.ever_started = true;
            state.handle = Some(handle);
            state.attempts = 0;
            state.retry_at_ms = 0;
            state.last_error = None;
            state.phase = match requirement.kind {
                VideoSourceKind::MediaFile => MediaSourcePhase::Playing,
                _ => MediaSourcePhase::Running,
            };
            store.set_status(
                key,
                state.phase,
                None,
                None,
                None,
                Some(requirement.loop_playback),
            );
        }
        Err(message) => {
            state.handle = None;
            state.status = None;
            state.attempts = state.attempts.saturating_add(1);
            state.retry_at_ms = now_ms.saturating_add(retry_delay_for_attempt(
                state.attempts.saturating_sub(1),
                &AUDIO_RETRY_DELAYS_MS,
            ));
            state.last_error = Some(message.clone());
            state.phase = MediaSourcePhase::Error;
            store.set_status(
                key,
                MediaSourcePhase::Error,
                Some(message.clone()),
                None,
                None,
                Some(requirement.loop_playback),
            );
            *error_out = Some(message);
        }
    }
}

fn service_video_session(
    platform: &dyn MediaPlatform,
    store: &Arc<MediaFrameStore>,
    timebase: MediaTimebase,
    key: &str,
    state: &mut VideoSessionState,
    now_ms: u64,
) -> Option<String> {
    if state.unsupported {
        return None;
    }
    let error = state.status.as_ref().and_then(|status| {
        status.error().or_else(|| {
            if state.handle.is_some() && !status.is_running() {
                Some("capture/decoder worker stopped unexpectedly".to_string())
            } else {
                None
            }
        })
    });
    if let Some(error) = error {
        stop_video_session_handle_only(state);
        state.attempts = state.attempts.saturating_add(1);
        state.retry_at_ms = now_ms.saturating_add(retry_delay_for_attempt(
            state.attempts.saturating_sub(1),
            &AUDIO_RETRY_DELAYS_MS,
        ));
        state.last_error = Some(error.clone());
        state.phase = MediaSourcePhase::Error;
        store.set_status(
            key,
            MediaSourcePhase::Error,
            Some(error.clone()),
            None,
            None,
            Some(state.requirement.loop_playback),
        );
        return Some(error);
    }
    let needs_retry = state.handle.is_none() && state.phase == MediaSourcePhase::Error;
    if needs_retry && now_ms >= state.retry_at_ms {
        let mut error_out = None;
        start_video_attempt(
            platform,
            store,
            timebase,
            key,
            state,
            now_ms,
            &mut error_out,
        );
        return error_out;
    }
    None
}

fn stop_video_session_handle_only(state: &mut VideoSessionState) {
    if let Some(mut handle) = state.handle.take() {
        handle.stop();
    }
    state.status = None;
}

fn stop_video_session(state: &mut VideoSessionState) {
    stop_video_session_handle_only(state);
}

fn capture_active(capture: &AudioCaptureState) -> bool {
    capture.handle.is_some()
        && capture
            .status
            .as_ref()
            .is_some_and(|status| status.is_running() && status.error().is_none())
}

fn new_capture_state(device_id: String) -> AudioCaptureState {
    AudioCaptureState {
        device_id,
        format: AudioFormat::default(),
        handle: None,
        status: None,
        ring: Arc::new(PcmRing::with_duration(
            ENGINE_SAMPLE_RATE,
            ENGINE_CHANNELS,
            1000,
        )),
        attempts: 0,
        retry_at_ms: 0,
        last_error: None,
        restarts: 0,
        ever_started: false,
    }
}

fn start_capture_attempt(
    platform: &dyn MediaPlatform,
    timebase: MediaTimebase,
    device_id: &str,
    capture: &mut AudioCaptureState,
    now_ms: u64,
    error_out: &mut Option<String>,
) {
    let status = Arc::new(MediaThreadStatus::new_running());
    capture.status = Some(status.clone());
    let result = platform.start_audio_capture(AudioCaptureRequest {
        device_id: device_id.to_string(),
        format: capture.format,
        ring: capture.ring.clone(),
        status,
        timebase,
    });
    match result {
        Ok(handle) => {
            if capture.ever_started || capture.last_error.is_some() {
                capture.restarts = capture.restarts.saturating_add(1);
            }
            capture.ever_started = true;
            capture.handle = Some(handle);
            capture.attempts = 0;
            capture.retry_at_ms = 0;
            capture.last_error = None;
        }
        Err(message) => {
            capture.handle = None;
            capture.status = None;
            capture.attempts = capture.attempts.saturating_add(1);
            capture.retry_at_ms = now_ms.saturating_add(retry_delay_for_attempt(
                capture.attempts.saturating_sub(1),
                &AUDIO_RETRY_DELAYS_MS,
            ));
            capture.last_error = Some(message.clone());
            *error_out = Some(message);
        }
    }
}

fn service_capture(
    platform: &dyn MediaPlatform,
    timebase: MediaTimebase,
    capture: &mut AudioCaptureState,
    now_ms: u64,
) -> Option<String> {
    let error = capture.status.as_ref().and_then(|status| {
        status.error().or_else(|| {
            if capture.handle.is_some() && !status.is_running() {
                Some("audio capture worker stopped unexpectedly".to_string())
            } else {
                None
            }
        })
    });
    if let Some(error) = error {
        stop_capture_handle_only(capture);
        capture.attempts = capture.attempts.saturating_add(1);
        capture.retry_at_ms = now_ms.saturating_add(retry_delay_for_attempt(
            capture.attempts.saturating_sub(1),
            &AUDIO_RETRY_DELAYS_MS,
        ));
        capture.last_error = Some(error.clone());
        return Some(error);
    }
    if capture.handle.is_none() && capture.last_error.is_some() && now_ms >= capture.retry_at_ms {
        let mut error_out = None;
        start_capture_attempt(
            platform,
            timebase,
            &capture.device_id.clone(),
            capture,
            now_ms,
            &mut error_out,
        );
        return error_out;
    }
    None
}

fn stop_capture_handle_only(capture: &mut AudioCaptureState) {
    if let Some(mut handle) = capture.handle.take() {
        handle.stop();
    }
    capture.status = None;
}

fn stop_capture(capture: &mut AudioCaptureState) {
    stop_capture_handle_only(capture);
}

fn new_monitor_state(device_id: String) -> AudioMonitorState {
    AudioMonitorState {
        device_id,
        format: AudioFormat::default(),
        handle: None,
        status: None,
        ring: Arc::new(PcmRing::with_duration(
            ENGINE_SAMPLE_RATE,
            ENGINE_CHANNELS,
            1000,
        )),
        attempts: 0,
        retry_at_ms: 0,
        last_error: None,
        restarts: 0,
        ever_started: false,
    }
}

fn start_monitor_attempt(
    platform: &dyn MediaPlatform,
    timebase: MediaTimebase,
    monitor: &mut AudioMonitorState,
    now_ms: u64,
    error_out: &mut Option<String>,
) {
    let status = Arc::new(MediaThreadStatus::new_running());
    monitor.status = Some(status.clone());
    let result = platform.start_audio_monitor(AudioMonitorRequest {
        device_id: monitor.device_id.clone(),
        format: monitor.format,
        ring: monitor.ring.clone(),
        status,
        timebase,
    });
    match result {
        Ok(handle) => {
            if monitor.ever_started || monitor.last_error.is_some() {
                monitor.restarts = monitor.restarts.saturating_add(1);
            }
            monitor.ever_started = true;
            monitor.handle = Some(handle);
            monitor.attempts = 0;
            monitor.retry_at_ms = 0;
            monitor.last_error = None;
        }
        Err(message) => {
            monitor.handle = None;
            monitor.status = None;
            monitor.attempts = monitor.attempts.saturating_add(1);
            monitor.retry_at_ms = now_ms.saturating_add(retry_delay_for_attempt(
                monitor.attempts.saturating_sub(1),
                &AUDIO_RETRY_DELAYS_MS,
            ));
            monitor.last_error = Some(message.clone());
            *error_out = Some(message);
        }
    }
}

fn service_monitor(
    platform: &dyn MediaPlatform,
    timebase: MediaTimebase,
    monitor: &mut AudioMonitorState,
    now_ms: u64,
) -> Option<String> {
    let error = monitor.status.as_ref().and_then(|status| {
        status.error().or_else(|| {
            if monitor.handle.is_some() && !status.is_running() {
                Some("audio monitor worker stopped unexpectedly".to_string())
            } else {
                None
            }
        })
    });
    if let Some(error) = error {
        stop_monitor_handle_only(monitor);
        monitor.attempts = monitor.attempts.saturating_add(1);
        monitor.retry_at_ms = now_ms.saturating_add(retry_delay_for_attempt(
            monitor.attempts.saturating_sub(1),
            &AUDIO_RETRY_DELAYS_MS,
        ));
        monitor.last_error = Some(error.clone());
        return Some(error);
    }
    if monitor.handle.is_none() && monitor.last_error.is_some() && now_ms >= monitor.retry_at_ms {
        let mut error_out = None;
        start_monitor_attempt(platform, timebase, monitor, now_ms, &mut error_out);
        return error_out;
    }
    None
}

fn stop_monitor_handle_only(monitor: &mut AudioMonitorState) {
    if let Some(mut handle) = monitor.handle.take() {
        handle.stop();
    }
    monitor.status = None;
}

fn stop_monitor(monitor: &mut AudioMonitorState) {
    stop_monitor_handle_only(monitor);
}

fn plans_equivalent(a: &MixerPlan, b: &MixerPlan) -> bool {
    a.mode == b.mode
        && a.format == b.format
        && a.block_frames == b.block_frames
        && a.mic_gain == b.mic_gain
        && a.mic_muted == b.mic_muted
        && a.scene_gain == b.scene_gain
        && a.scene_muted == b.scene_muted
        && a.delay_ms == b.delay_ms
        && a.monitor_enabled == b.monitor_enabled
        && a.monitor_volume == b.monitor_volume
        && match (&a.monitor_ring, &b.monitor_ring) {
            (Some(x), Some(y)) => Arc::ptr_eq(x, y),
            (None, None) => true,
            _ => false,
        }
        && match (&a.programme_output, &b.programme_output) {
            (Some(x), Some(y)) => Arc::ptr_eq(x, y),
            (None, None) => true,
            _ => false,
        }
        && a.sources.len() == b.sources.len()
        && a.sources.iter().zip(&b.sources).all(|(left, right)| {
            left.id == right.id && left.kind == right.kind && Arc::ptr_eq(&left.ring, &right.ring)
        })
        && a.channels.len() == b.channels.len()
        && a.channels.iter().zip(&b.channels).all(|(left, right)| {
            left.key == right.key
                && left.label == right.label
                && left.kind == right.kind
                && left.bus == right.bus
                && left.source_index == right.source_index
                && left.gain == right.gain
                && left.muted == right.muted
                && left.on_air == right.on_air
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn playback_control_transitions_and_seek_state() {
        let control = MediaPlaybackControl::new(true);
        control.set_duration_ms(10_000);
        assert_eq!(control.snapshot().state, PlaybackState::Playing);
        let segment = control.segment();
        control.pause();
        assert_eq!(control.snapshot().state, PlaybackState::Paused);
        control.seek(4_000);
        assert_eq!(control.snapshot().position_ms, 4_000);
        assert!(control.segment() > segment);
        control.play();
        assert_eq!(control.snapshot().state, PlaybackState::Playing);
        control.stop();
        assert_eq!(control.snapshot().state, PlaybackState::Stopped);
        assert_eq!(control.snapshot().position_ms, 0);
        control.mark_ended();
        assert_eq!(control.snapshot().state, PlaybackState::Ended);
        control.play();
        assert_eq!(control.snapshot().position_ms, 0);
        assert_eq!(control.snapshot().state, PlaybackState::Playing);
    }

    #[test]
    fn media_requirements_default_is_silent() {
        let requirements = MediaRequirements::default();
        assert_eq!(requirements.audio.mode, AudioSourceSetting::Silent);
        assert!(requirements.video_sources.is_empty());
        assert!(!requirements.audio.monitor.enabled);
    }
}
