//! Public/internal data model for the Phase 4 broadcast engine.

use serde::{Deserialize, Serialize};

use crate::config::{
    Destination, DestinationOverrides, EncoderKind, EncoderPreset, OutputSettings, RecordingFormat,
    RecordingQuality, StreamProtocol, parse_resolution,
};

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct EncoderProfile {
    pub width: u32,
    pub height: u32,
    pub fps: u32,
    pub video_bitrate_kbps: u32,
    pub audio_bitrate_kbps: u32,
    pub audio_sample_rate: u32,
    pub audio_channels: u16,
    pub keyframe_interval_sec: u32,
    pub encoder: EncoderKind,
    pub preset: EncoderPreset,
    /// Whether adaptive bitrate restarts this profile under sustained congestion.
    pub adaptive_bitrate: bool,
}

impl EncoderProfile {
    pub fn from_settings(settings: &OutputSettings) -> Result<Self, String> {
        let (width, height) = parse_resolution(&settings.resolution)
            .ok_or_else(|| "Invalid output resolution.".to_string())?;
        Ok(Self {
            width,
            height,
            fps: settings.fps,
            video_bitrate_kbps: settings.bitrate_kbps,
            audio_bitrate_kbps: settings.audio_bitrate_kbps,
            audio_sample_rate: settings.audio_sample_rate,
            audio_channels: settings.audio_channels,
            keyframe_interval_sec: settings.keyframe_interval_sec,
            encoder: settings.encoder,
            preset: settings.preset,
            adaptive_bitrate: settings.adaptive_bitrate,
        })
    }

    pub fn for_destination(
        settings: &OutputSettings,
        overrides: &DestinationOverrides,
    ) -> Result<Self, String> {
        let mut profile = Self::from_settings(settings)?;
        if let Some(resolution) = &overrides.resolution {
            let (width, height) = parse_resolution(resolution)
                .ok_or_else(|| "Invalid destination resolution override.".to_string())?;
            profile.width = width;
            profile.height = height;
        }
        if let Some(fps) = overrides.fps {
            profile.fps = fps;
        }
        if let Some(bitrate) = overrides.video_bitrate_kbps {
            profile.video_bitrate_kbps = bitrate;
        }
        if let Some(bitrate) = overrides.audio_bitrate_kbps {
            profile.audio_bitrate_kbps = bitrate;
        }
        if let Some(adaptive) = overrides.adaptive_bitrate {
            profile.adaptive_bitrate = adaptive;
        }
        Ok(profile)
    }

    pub fn for_recording(
        settings: &OutputSettings,
        streaming_active: bool,
    ) -> Result<Self, String> {
        let mut profile = Self::from_settings(settings)?;
        if settings.recording_quality == RecordingQuality::High {
            profile.video_bitrate_kbps = profile
                .video_bitrate_kbps
                .saturating_mul(2)
                .clamp(400, 80_000);
            profile.preset = EncoderPreset::High;
        }
        // Recording never shares an encoder that may be restarted by adaptive
        // bitrate. When streaming has adaptive bitrate enabled, give recording
        // its own profile (adaptive_bitrate=false is part of the profile key).
        profile.adaptive_bitrate = false;
        let _ = streaming_active;
        Ok(profile)
    }

    pub fn gop_frames(&self) -> u32 {
        self.keyframe_interval_sec
            .max(1)
            .saturating_mul(self.fps.max(1))
    }

    pub fn aspect_label(&self) -> String {
        format!("{}x{}@{}", self.width, self.height, self.fps)
    }

    pub fn key_label(&self) -> String {
        format!(
            "{}x{}@{} {}k {} {}{} audio {}k/{}Hz/{}ch adaptive={}",
            self.width,
            self.height,
            self.fps,
            self.video_bitrate_kbps,
            self.encoder.id(),
            self.preset.label(),
            if self.keyframe_interval_sec > 0 {
                format!(" gop={}s", self.keyframe_interval_sec)
            } else {
                String::new()
            },
            self.audio_bitrate_kbps,
            self.audio_sample_rate,
            self.audio_channels,
            self.adaptive_bitrate
        )
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EncoderCapability {
    pub kind: EncoderKind,
    pub available: bool,
    pub hardware: bool,
    pub reason: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct EncoderCapabilities {
    pub ffmpeg_path: String,
    pub ffmpeg_version: String,
    pub video_encoders: Vec<EncoderCapability>,
    pub audio_encoders: Vec<String>,
    pub detected_at_ms: u64,
    pub error: Option<String>,
}

impl EncoderCapabilities {
    pub fn best_for(&self, requested: EncoderKind) -> (EncoderKind, Option<String>) {
        if self
            .video_encoders
            .iter()
            .any(|capability| capability.kind == requested && capability.available)
        {
            return (requested, None);
        }
        let reason = self
            .video_encoders
            .iter()
            .find(|capability| capability.kind == requested)
            .and_then(|capability| capability.reason.clone())
            .unwrap_or_else(|| format!("{} is not available in this FFmpeg build", requested.id()));
        if self
            .video_encoders
            .iter()
            .any(|capability| capability.kind == EncoderKind::LibX264 && capability.available)
        {
            (
                EncoderKind::LibX264,
                Some(format!(
                    "Requested {} unavailable ({reason}); falling back to libx264 software encoding.",
                    requested.label()
                )),
            )
        } else {
            (requested, Some(reason))
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct EncoderMetricsSnapshot {
    pub profile_key: String,
    pub requested_encoder: EncoderKind,
    pub active_encoder: EncoderKind,
    pub fallback_note: Option<String>,
    pub video_codec: String,
    pub audio_codec: String,
    pub resolution: String,
    pub fps: u32,
    pub target_video_bitrate_kbps: u32,
    pub current_video_bitrate_kbps: u32,
    pub audio_bitrate_kbps: u32,
    pub audio_sample_rate: u32,
    pub audio_channels: u16,
    pub measured_video_kbps: f32,
    pub measured_audio_kbps: f32,
    pub measured_total_kbps: f32,
    pub encoded_frames: u64,
    pub encoded_audio_tags: u64,
    pub keyframes: u64,
    pub encoded_fps: f32,
    pub encoding_latency_ms: f32,
    pub last_encoding_latency_ms: f32,
    pub max_encoding_latency_ms: f32,
    pub last_video_timestamp_ms: Option<u64>,
    pub last_audio_timestamp_ms: Option<u64>,
    pub feeder_frames_written: u64,
    pub feeder_duplicated_frames: u64,
    pub source_dropped_frames: u64,
    pub audio_underruns: u64,
    pub feeder_lag_ms: f32,
    pub encoder_errors: u64,
    pub last_error: Option<String>,
    pub adaptive_bitrate_enabled: bool,
    pub adaptive_bitrate_steps: u32,
    pub last_adaptive_reason: Option<String>,
    pub restart_count: u32,
    pub consumers: usize,
    pub active: bool,
}

/// Mutable shared encoder metrics written by feeder/parser threads and copied
/// into snapshots by the controller without disturbing media threads.
#[derive(Default)]
pub struct EncoderRuntimeMetrics {
    pub snapshot: std::sync::Mutex<EncoderMetricsSnapshot>,
    pub errors: std::sync::Mutex<std::collections::VecDeque<String>>,
}

impl EncoderRuntimeMetrics {
    pub fn new(snapshot: EncoderMetricsSnapshot) -> Self {
        Self {
            snapshot: std::sync::Mutex::new(snapshot),
            errors: std::sync::Mutex::new(std::collections::VecDeque::new()),
        }
    }

    pub fn record_error(&self, message: impl Into<String>) {
        let message = message.into();
        {
            let mut guard = self
                .snapshot
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            guard.encoder_errors = guard.encoder_errors.saturating_add(1);
            guard.last_error = Some(message.clone());
        }
        let mut errors = self
            .errors
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        errors.push_back(message);
        while errors.len() > 16 {
            errors.pop_front();
        }
    }

    pub fn snapshot(&self) -> EncoderMetricsSnapshot {
        self.snapshot
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clone()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub enum BroadcastSessionPhase {
    #[default]
    Idle,
    Starting,
    Active,
    Stopping,
    Stopped,
    Failed,
}

impl BroadcastSessionPhase {
    pub fn label(self) -> &'static str {
        match self {
            Self::Idle => "Idle",
            Self::Starting => "Starting",
            Self::Active => "Active",
            Self::Stopping => "Stopping",
            Self::Stopped => "Stopped",
            Self::Failed => "Failed",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub enum BroadcastDestinationStatus {
    #[default]
    Disabled,
    Stopped,
    Connecting,
    Connected,
    Streaming,
    Reconnecting,
    Failed,
    Stopping,
}

impl BroadcastDestinationStatus {
    pub fn label(self) -> &'static str {
        match self {
            Self::Disabled => "Disabled",
            Self::Stopped => "Stopped",
            Self::Connecting => "Connecting",
            Self::Connected => "Connected",
            Self::Streaming => "Streaming",
            Self::Reconnecting => "Reconnecting",
            Self::Failed => "Failed",
            Self::Stopping => "Stopping",
        }
    }

    pub fn is_healthy_or_trying(self) -> bool {
        matches!(
            self,
            Self::Connecting | Self::Connected | Self::Streaming | Self::Reconnecting
        )
    }

    pub fn is_active(self) -> bool {
        matches!(
            self,
            Self::Connecting
                | Self::Connected
                | Self::Streaming
                | Self::Reconnecting
                | Self::Stopping
        )
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct DestinationPipelineSnapshot {
    pub id: String,
    pub name: String,
    pub platform: crate::config::DestinationPlatform,
    pub protocol: StreamProtocol,
    pub enabled: bool,
    pub status: BroadcastDestinationStatus,
    pub error: Option<String>,
    pub profile_key: String,
    pub current_video_bitrate_kbps: u32,
    pub duration_ms: u64,
    pub actual_bitrate_kbps: f32,
    pub throughput_kbps: f32,
    pub reconnects: u64,
    pub retry_attempt: u32,
    pub packets_sent: u64,
    pub bytes_sent: u64,
    pub dropped_packets: u64,
    pub queue_depth: u64,
    pub queue_capacity: u64,
    pub queue_pressure: f32,
    pub progress_frames: u64,
    pub fps: f32,
    pub next_retry_in_ms: Option<u64>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub enum BroadcastRecordingStatus {
    #[default]
    Stopped,
    Starting,
    Recording,
    Finalizing,
    Finalized,
    Failed,
}

impl BroadcastRecordingStatus {
    pub fn is_active(self) -> bool {
        matches!(self, Self::Starting | Self::Recording | Self::Finalizing)
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Stopped => "Stopped",
            Self::Starting => "Starting",
            Self::Recording => "Recording",
            Self::Finalizing => "Finalizing",
            Self::Finalized => "Finalized",
            Self::Failed => "Failed",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct BroadcastRecordingSnapshot {
    pub status: BroadcastRecordingStatus,
    pub path: Option<String>,
    pub format: RecordingFormat,
    pub quality: RecordingQuality,
    pub profile_key: String,
    pub started_at_ms: Option<u64>,
    pub ended_at_ms: Option<u64>,
    pub duration_ms: u64,
    pub file_size_bytes: u64,
    pub bytes_written: u64,
    pub write_throughput_kbps: f32,
    pub progress_frames: u64,
    pub finalized_valid: Option<bool>,
    pub error: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct BroadcastSyncSnapshot {
    pub configured_offset_ms: f32,
    pub measured_av_offset_ms: f32,
    pub sync_drift_ms: f32,
    pub timestamp_discontinuities: u64,
    pub last_video_timestamp_ms: Option<u64>,
    pub last_audio_timestamp_ms: Option<u64>,
    pub source_overwritten_frames: u64,
    pub audio_underruns: u64,
    pub max_feeder_lag_ms: f32,
    pub max_encoding_latency_ms: f32,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct BroadcastStats {
    pub active_encoder_profiles: usize,
    pub encoder_restarts: u32,
    pub adaptive_bitrate_steps: u32,
    pub active_destinations: usize,
    pub streaming_destinations: usize,
    pub failed_destinations: usize,
    pub reconnects: u64,
    pub total_output_bytes: u64,
    pub total_packets: u64,
    pub recording_active: bool,
    pub recording_bytes: u64,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct BroadcastSnapshot {
    pub revision: u64,
    pub session_id: Option<String>,
    pub started_at_ms: Option<u64>,
    pub ended_at_ms: Option<u64>,
    pub phase: BroadcastSessionPhase,
    pub capabilities: Option<EncoderCapabilities>,
    pub encoders: Vec<EncoderMetricsSnapshot>,
    pub destinations: Vec<DestinationPipelineSnapshot>,
    pub recording: BroadcastRecordingSnapshot,
    pub stats: BroadcastStats,
    pub sync: BroadcastSyncSnapshot,
    pub errors: Vec<String>,
    pub recovery_attempts: u64,
}

impl BroadcastSnapshot {
    pub fn any_destination_active(&self) -> bool {
        self.destinations
            .iter()
            .any(|destination| destination.status.is_active())
    }

    pub fn recording_active(&self) -> bool {
        matches!(
            self.recording.status,
            BroadcastRecordingStatus::Starting
                | BroadcastRecordingStatus::Recording
                | BroadcastRecordingStatus::Finalizing
        )
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RetryPolicy {
    pub max_attempts: u32,
    pub base_delay_ms: u64,
    pub max_delay_ms: u64,
    pub factor: f32,
    pub jitter_fraction: f32,
}

impl Default for RetryPolicy {
    fn default() -> Self {
        Self {
            max_attempts: 8,
            base_delay_ms: 1_000,
            max_delay_ms: 30_000,
            factor: 1.7,
            jitter_fraction: 0.15,
        }
    }
}

impl RetryPolicy {
    pub fn delay_ms(&self, attempt: u32) -> u64 {
        let exponent = attempt.saturating_sub(1).min(16) as i32;
        let base = self.base_delay_ms as f64 * (self.factor.max(1.0) as f64).powi(exponent);
        let clamped = base.clamp(250.0, self.max_delay_ms as f64);
        // Deterministic pseudo-jitter in [-jitter, +jitter] based on attempt.
        let phase = ((attempt as f64 * 12.9898) % 1.0) * 2.0 - 1.0;
        let jittered = clamped * (1.0 + phase * self.jitter_fraction.clamp(0.0, 0.5) as f64);
        jittered.max(250.0) as u64
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AdaptiveBitrateSettings {
    pub down_hold_ms: u64,
    pub up_hold_ms: u64,
    pub step_down_ratio: f32,
    pub step_up_ratio: f32,
    pub queue_pressure_threshold: f32,
    pub encoder_lag_ms_threshold: f32,
    pub min_kbps_floor: u32,
}

impl Default for AdaptiveBitrateSettings {
    fn default() -> Self {
        Self {
            down_hold_ms: 2_500,
            up_hold_ms: 10_000,
            step_down_ratio: 0.8,
            step_up_ratio: 1.1,
            queue_pressure_threshold: 0.55,
            encoder_lag_ms_threshold: 250.0,
            min_kbps_floor: 400,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BroadcastEngineConfig {
    pub retry: RetryPolicy,
    pub adaptive: AdaptiveBitrateSettings,
    pub consumer_queue_tags: usize,
    pub encoder_ready_timeout_ms: u64,
    pub stop_grace_ms: u64,
    pub ffmpeg_path: String,
}

impl Default for BroadcastEngineConfig {
    fn default() -> Self {
        Self {
            retry: RetryPolicy::default(),
            adaptive: AdaptiveBitrateSettings::default(),
            consumer_queue_tags: 64,
            encoder_ready_timeout_ms: 5_000,
            stop_grace_ms: 1_500,
            ffmpeg_path: "ffmpeg".into(),
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct AdaptiveBitrateSample {
    pub now_ms: u64,
    pub max_queue_pressure: f32,
    pub dropped_tags_delta: u64,
    pub max_feeder_lag_ms: f32,
    pub local_encoder_congested: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct AdaptiveDecision {
    pub kbps: u32,
    pub reason: &'static str,
    pub detail: String,
    pub local_encoder: bool,
}

pub struct AdaptiveBitrateController {
    min_kbps: u32,
    max_kbps: u32,
    current_kbps: u32,
    settings: AdaptiveBitrateSettings,
    last_decision_ms: Option<u64>,
    last_dropped: u64,
    peak_seen: u32,
}

impl AdaptiveBitrateController {
    pub fn new(initial_kbps: u32, settings: AdaptiveBitrateSettings) -> Self {
        let max_kbps = initial_kbps.max(400);
        let min_kbps = ((initial_kbps as f32 * 0.3).round() as u32)
            .max(settings.min_kbps_floor)
            .min(max_kbps);
        Self {
            min_kbps,
            max_kbps,
            current_kbps: max_kbps,
            settings,
            last_decision_ms: None,
            last_dropped: 0,
            peak_seen: max_kbps,
        }
    }

    pub fn current_kbps(&self) -> u32 {
        self.current_kbps
    }

    pub fn min_kbps(&self) -> u32 {
        self.min_kbps
    }

    pub fn max_kbps(&self) -> u32 {
        self.max_kbps
    }

    pub fn peak_kbps(&self) -> u32 {
        self.peak_seen
    }

    pub fn sample(&mut self, sample: AdaptiveBitrateSample) -> Option<AdaptiveDecision> {
        let dropped_delta = sample.dropped_tags_delta;
        let congested = sample.max_queue_pressure >= self.settings.queue_pressure_threshold
            || dropped_delta > 0
            || sample.local_encoder_congested
            || sample.max_feeder_lag_ms >= self.settings.encoder_lag_ms_threshold;
        let elapsed = self
            .last_decision_ms
            .map(|last| sample.now_ms.saturating_sub(last))
            .unwrap_or(u64::MAX);
        if congested && self.current_kbps > self.min_kbps && elapsed >= self.settings.down_hold_ms {
            let next = ((self.current_kbps as f32 * self.settings.step_down_ratio).floor() as u32)
                .min(self.current_kbps.saturating_sub(50))
                .max(self.min_kbps);
            let local = sample.local_encoder_congested
                || sample.max_feeder_lag_ms >= self.settings.encoder_lag_ms_threshold;
            let reason = if local {
                "local encoder congestion"
            } else {
                "network congestion"
            };
            let detail = format!(
                "queue {:.0}% · dropped tags {} · encoder lag {:.0} ms",
                sample.max_queue_pressure * 100.0,
                dropped_delta,
                sample.max_feeder_lag_ms
            );
            if next < self.current_kbps {
                self.last_dropped = self.last_dropped.saturating_add(dropped_delta);
                return Some(AdaptiveDecision {
                    kbps: next,
                    reason,
                    detail,
                    local_encoder: local,
                });
            }
        }
        if !congested && self.current_kbps < self.max_kbps && elapsed >= self.settings.up_hold_ms {
            let next = ((self.current_kbps as f32 * self.settings.step_up_ratio).ceil() as u32)
                .max(self.current_kbps.saturating_add(50))
                .min(self.max_kbps);
            if next > self.current_kbps {
                return Some(AdaptiveDecision {
                    kbps: next,
                    reason: "stable network probe",
                    detail: format!("stable for {} ms", elapsed),
                    local_encoder: false,
                });
            }
        }
        None
    }

    /// Record that the encoder actually restarted at the requested bitrate.
    pub fn mark_applied(&mut self, kbps: u32, now_ms: u64) {
        let clamped = kbps.clamp(self.min_kbps, self.max_kbps);
        if clamped != self.current_kbps {
            self.peak_seen = self.peak_seen.max(clamped);
            self.current_kbps = clamped;
        }
        self.last_decision_ms = Some(now_ms);
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ConsumerOwner {
    Destination(String),
    Recording,
}

impl ConsumerOwner {
    pub fn label(&self) -> String {
        match self {
            Self::Destination(id) => format!("destination:{id}"),
            Self::Recording => "recording".into(),
        }
    }
}

/// Construct a destination's effective profile (also used by diagnostics/tests).
pub fn destination_profile(
    destination: &Destination,
    settings: &OutputSettings,
) -> Result<EncoderProfile, String> {
    EncoderProfile::for_destination(settings, &destination.overrides)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn adaptive_bitrate_steps_down_with_hysteresis_and_recovers_gradually() {
        let settings = AdaptiveBitrateSettings {
            down_hold_ms: 1_000,
            up_hold_ms: 5_000,
            step_down_ratio: 0.8,
            step_up_ratio: 1.1,
            queue_pressure_threshold: 0.55,
            encoder_lag_ms_threshold: 250.0,
            min_kbps_floor: 400,
        };
        let mut controller = AdaptiveBitrateController::new(2_000, settings);
        assert_eq!(controller.current_kbps(), 2_000);
        assert_eq!(controller.min_kbps(), 600);
        // Immediate congestion produces a step down with reason.
        let first = controller
            .sample(AdaptiveBitrateSample {
                now_ms: 1_000,
                max_queue_pressure: 0.8,
                dropped_tags_delta: 0,
                max_feeder_lag_ms: 10.0,
                local_encoder_congested: false,
            })
            .expect("step down");
        assert_eq!(first.kbps, 1_600);
        assert_eq!(first.reason, "network congestion");
        controller.mark_applied(first.kbps, 1_000);
        // Within hold interval no further down step even while congested.
        assert!(
            controller
                .sample(AdaptiveBitrateSample {
                    now_ms: 1_500,
                    max_queue_pressure: 0.9,
                    dropped_tags_delta: 1,
                    max_feeder_lag_ms: 10.0,
                    local_encoder_congested: false,
                })
                .is_none()
        );
        // Local encoder lag is distinguished in the decision reason.
        let local = controller
            .sample(AdaptiveBitrateSample {
                now_ms: 2_500,
                max_queue_pressure: 0.0,
                dropped_tags_delta: 0,
                max_feeder_lag_ms: 400.0,
                local_encoder_congested: true,
            })
            .expect("local step down");
        assert_eq!(local.reason, "local encoder congestion");
        assert!(local.local_encoder);
        controller.mark_applied(local.kbps, 2_500);
        // Stable conditions do not step up before up_hold, then probe upward.
        assert!(
            controller
                .sample(AdaptiveBitrateSample {
                    now_ms: 4_000,
                    max_queue_pressure: 0.0,
                    dropped_tags_delta: 0,
                    max_feeder_lag_ms: 5.0,
                    local_encoder_congested: false,
                })
                .is_none()
        );
        let up = controller
            .sample(AdaptiveBitrateSample {
                now_ms: 7_600,
                max_queue_pressure: 0.0,
                dropped_tags_delta: 0,
                max_feeder_lag_ms: 5.0,
                local_encoder_congested: false,
            })
            .expect("probe up");
        assert!(up.kbps > controller.current_kbps());
        assert_eq!(up.reason, "stable network probe");
        controller.mark_applied(up.kbps, 7_600);
        assert!(controller.current_kbps() <= controller.max_kbps());
        // Never above configured max or below min.
        controller.mark_applied(99_999, 8_000);
        assert_eq!(controller.current_kbps(), 2_000);
        controller.mark_applied(1, 9_000);
        assert_eq!(controller.current_kbps(), 600);
    }

    #[test]
    fn retry_policy_backoff_grows_with_bounded_jitter() {
        let policy = RetryPolicy {
            max_attempts: 6,
            base_delay_ms: 500,
            max_delay_ms: 4_000,
            factor: 1.7,
            jitter_fraction: 0.15,
        };
        let mut previous = 0;
        for attempt in 1..=8 {
            let delay = policy.delay_ms(attempt);
            assert!(delay >= 250, "delay below floor: {delay}");
            assert!(delay <= 4_600, "delay above bounded cap: {delay}");
            if attempt <= 4 {
                assert!(delay >= previous.min(4_000), "expected growth");
                previous = delay;
            }
        }
        assert_eq!(policy.max_attempts, 6);
    }

    #[test]
    fn profile_keys_separate_different_overrides_and_hardware_fallback() {
        let settings = OutputSettings::default();
        let mut overrides = DestinationOverrides::default();
        overrides.resolution = Some("1280x720".into());
        overrides.fps = Some(60);
        overrides.video_bitrate_kbps = Some(4500);
        overrides.audio_bitrate_kbps = Some(192);
        let profile = EncoderProfile::for_destination(&settings, &overrides).unwrap();
        assert_eq!(
            (profile.width, profile.height, profile.fps),
            (1280, 720, 60)
        );
        assert_eq!(profile.video_bitrate_kbps, 4500);
        assert_eq!(profile.audio_bitrate_kbps, 192);
        let base = EncoderProfile::from_settings(&settings).unwrap();
        assert_ne!(profile.key_label(), base.key_label());
        let capabilities = EncoderCapabilities {
            ffmpeg_path: "ffmpeg".into(),
            ffmpeg_version: "test".into(),
            video_encoders: vec![
                EncoderCapability {
                    kind: EncoderKind::LibX264,
                    available: true,
                    hardware: false,
                    reason: None,
                },
                EncoderCapability {
                    kind: EncoderKind::H264Nvenc,
                    available: false,
                    hardware: true,
                    reason: Some("no NVIDIA device".into()),
                },
            ],
            audio_encoders: vec!["aac".into()],
            detected_at_ms: 0,
            error: None,
        };
        let (actual, note) = capabilities.best_for(EncoderKind::H264Nvenc);
        assert_eq!(actual, EncoderKind::LibX264);
        assert!(note.unwrap().contains("falling back to libx264"));
    }
}
