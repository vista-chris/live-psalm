//! Validated stream, recording and destination configuration.
//!
//! The numeric limits and operator-facing error messages mirror
//! `electron/encoder-config.cjs` and `src/types/broadcastStudio.ts` so the
//! native workspace accepts the same values as the Electron app.

use serde::{Deserialize, Serialize};

use crate::scene::model::create_id;

pub const RESOLUTION_PRESETS: &[(&str, u32, u32)] = &[
    ("480p", 854, 480),
    ("720p", 1280, 720),
    ("1080p", 1920, 1080),
    ("1440p", 2560, 1440),
    ("4k", 3840, 2160),
];

pub const SUPPORTED_FPS: [u32; 5] = [24, 25, 30, 50, 60];
pub const MIN_BITRATE_KBPS: u32 = 400;
pub const MAX_BITRATE_KBPS: u32 = 80_000;
pub const MIN_FPS: u32 = 1;
pub const MAX_FPS: u32 = 120;
pub const MIN_AUDIO_BITRATE_KBPS: u32 = 64;
pub const MAX_AUDIO_BITRATE_KBPS: u32 = 512;
pub const MIN_KEYFRAME_INTERVAL_SEC: u32 = 1;
pub const MAX_KEYFRAME_INTERVAL_SEC: u32 = 10;

/// Operator-facing configuration error. `field` lets the UI highlight a row.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ConfigError {
    pub field: &'static str,
    pub message: String,
}

impl ConfigError {
    pub fn new(field: &'static str, message: impl Into<String>) -> Self {
        Self {
            field,
            message: message.into(),
        }
    }
}

impl std::fmt::Display for ConfigError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for ConfigError {}

/// Parse `WxH` (x, ×, or X) into even, in-range dimensions. Matches
/// `parseResolution()` from `encoder-config.cjs`: odd dimensions round down to
/// the nearest even number; dimensions outside 320x180–7680x4320 are rejected.
pub fn parse_resolution(value: &str) -> Option<(u32, u32)> {
    let lowered = value.trim().to_ascii_lowercase().replace('×', "x");
    let (left, right) = lowered.split_once('x')?;
    let left = left.trim();
    let right = right.trim();
    if !(3..=5).contains(&left.len()) || !(3..=5).contains(&right.len()) {
        return None;
    }
    if !left.bytes().all(|b| b.is_ascii_digit()) || !right.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let width = left.parse::<u32>().ok()? & !1;
    let height = right.parse::<u32>().ok()? & !1;
    if !(320..=7680).contains(&width) || !(180..=4320).contains(&height) {
        return None;
    }
    Some((width, height))
}

/// Validated values that may actually be passed to an encoder.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ValidatedStreamSettings {
    pub width: u32,
    pub height: u32,
    pub resolution: String,
    pub fps: u32,
    pub bitrate_kbps: u32,
    /// True when fps is valid but not one of the five UI presets (24, 25, 30, 50, 60).
    pub non_standard_fps: bool,
}

/// Normalise and validate stream settings. Never silently substitutes another
/// resolution or frame rate: the first invalid field returns an operator-facing
/// error, exactly like `normalizeStreamSettings()`.
pub fn normalize_stream_settings(
    resolution: &str,
    fps: u32,
    bitrate_kbps: u32,
) -> Result<ValidatedStreamSettings, ConfigError> {
    let Some((width, height)) = parse_resolution(resolution) else {
        return Err(ConfigError::new(
            "resolution",
            format!(
                "Invalid output resolution \"{resolution}\". Use WxH between 320x180 and 7680x4320."
            ),
        ));
    };
    if !(MIN_FPS..=MAX_FPS).contains(&fps) {
        return Err(ConfigError::new(
            "fps",
            format!("Invalid frame rate \"{fps}\". Use {MIN_FPS}-{MAX_FPS} fps."),
        ));
    }
    if !(MIN_BITRATE_KBPS..=MAX_BITRATE_KBPS).contains(&bitrate_kbps) {
        return Err(ConfigError::new(
            "bitrate",
            format!(
                "Invalid bitrate \"{bitrate_kbps}\". Use {MIN_BITRATE_KBPS}-{MAX_BITRATE_KBPS} kbps."
            ),
        ));
    }
    Ok(ValidatedStreamSettings {
        width,
        height,
        resolution: format!("{width}x{height}"),
        fps,
        bitrate_kbps,
        non_standard_fps: !SUPPORTED_FPS.contains(&fps),
    })
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum EncoderKind {
    #[default]
    #[serde(rename = "libx264")]
    LibX264,
    #[serde(rename = "h264_nvenc")]
    H264Nvenc,
    #[serde(rename = "h264_vaapi")]
    H264Vaapi,
    #[serde(rename = "h264_qsv")]
    H264Qsv,
}

impl EncoderKind {
    pub const ALL: [EncoderKind; 4] = [
        Self::LibX264,
        Self::H264Nvenc,
        Self::H264Vaapi,
        Self::H264Qsv,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::LibX264 => "Software (x264)",
            Self::H264Nvenc => "NVIDIA NVENC",
            Self::H264Vaapi => "VA-API",
            Self::H264Qsv => "Intel Quick Sync",
        }
    }

    pub fn id(self) -> &'static str {
        match self {
            Self::LibX264 => "libx264",
            Self::H264Nvenc => "h264_nvenc",
            Self::H264Vaapi => "h264_vaapi",
            Self::H264Qsv => "h264_qsv",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum EncoderPreset {
    Low,
    #[default]
    Standard,
    High,
    Custom,
}

impl EncoderPreset {
    pub const ALL: [EncoderPreset; 4] = [Self::Low, Self::Standard, Self::High, Self::Custom];

    pub fn label(self) -> &'static str {
        match self {
            Self::Low => "Low",
            Self::Standard => "Standard",
            Self::High => "High",
            Self::Custom => "Custom",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum RecordingFormat {
    #[default]
    Mp4,
    Mkv,
    Flv,
}

impl RecordingFormat {
    pub const ALL: [RecordingFormat; 3] = [Self::Mp4, Self::Mkv, Self::Flv];

    pub fn label(self) -> &'static str {
        match self {
            Self::Mp4 => "MP4",
            Self::Mkv => "MKV",
            Self::Flv => "FLV",
        }
    }

    pub fn extension(self) -> &'static str {
        match self {
            Self::Mp4 => "mp4",
            Self::Mkv => "mkv",
            Self::Flv => "flv",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum RecordingQuality {
    #[default]
    Stream,
    High,
}

impl RecordingQuality {
    pub const ALL: [RecordingQuality; 2] = [Self::Stream, Self::High];

    pub fn label(self) -> &'static str {
        match self {
            Self::Stream => "Match stream",
            Self::High => "High quality",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum StreamProtocol {
    Rtmp,
    #[default]
    Rtmps,
    Srt,
}

impl StreamProtocol {
    pub const ALL: [StreamProtocol; 3] = [Self::Rtmp, Self::Rtmps, Self::Srt];

    pub fn label(self) -> &'static str {
        match self {
            Self::Rtmp => "RTMP",
            Self::Rtmps => "RTMPS",
            Self::Srt => "SRT",
        }
    }

    pub fn id(self) -> &'static str {
        match self {
            Self::Rtmp => "rtmp",
            Self::Rtmps => "rtmps",
            Self::Srt => "srt",
        }
    }

    pub fn scheme(self) -> &'static str {
        match self {
            Self::Rtmp => "rtmp://",
            Self::Rtmps => "rtmps://",
            Self::Srt => "srt://",
        }
    }
}

pub fn resolution_label(resolution: &str) -> String {
    let Some((width, height)) = parse_resolution(resolution) else {
        return resolution.to_string();
    };
    for (name, w, h) in RESOLUTION_PRESETS {
        if *w == width && *h == height {
            return format!("{name} ({width}×{height})");
        }
    }
    format!("{width}×{height}")
}

/// Output and recording settings foundation (mirrors `BroadcastOutputConfig`
/// plus the normalized stream controls used by the streaming dialog).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OutputSettings {
    /// Target resolution as `WxH`.
    pub resolution: String,
    pub fps: u32,
    pub bitrate_kbps: u32,
    pub audio_bitrate_kbps: u32,
    /// Output AAC sample rate in Hz (8000–96000; common broadcast rates 48000/44100/32000).
    pub audio_sample_rate: u32,
    /// Output channel layout: 1 (mono) or 2 (stereo).
    pub audio_channels: u16,
    pub encoder: EncoderKind,
    pub preset: EncoderPreset,
    pub keyframe_interval_sec: u32,
    pub protocol: StreamProtocol,
    pub recording_format: RecordingFormat,
    pub recording_quality: RecordingQuality,
    pub recording_dir: String,
    /// Optional fixed file name (without folders); empty uses timestamped name.
    pub recording_filename: String,
    /// Allow adaptive bitrate to step streaming encoders on sustained congestion.
    pub adaptive_bitrate: bool,
}

impl Default for OutputSettings {
    fn default() -> Self {
        Self {
            resolution: "1920x1080".into(),
            fps: 30,
            bitrate_kbps: 6000,
            audio_bitrate_kbps: 160,
            audio_sample_rate: 48_000,
            audio_channels: 2,
            encoder: EncoderKind::LibX264,
            preset: EncoderPreset::Standard,
            keyframe_interval_sec: 2,
            protocol: StreamProtocol::Rtmps,
            recording_format: RecordingFormat::Mp4,
            recording_quality: RecordingQuality::Stream,
            recording_dir: "~/Videos/Live Psalm".into(),
            recording_filename: String::new(),
            adaptive_bitrate: true,
        }
    }
}

impl OutputSettings {
    /// Validate the stream fields, returning normalized encoder values.
    pub fn validated_stream(&self) -> Result<ValidatedStreamSettings, ConfigError> {
        normalize_stream_settings(&self.resolution, self.fps, self.bitrate_kbps)
    }

    /// Validate every output/recording field. Stream errors come first so the
    /// operator fixes the most consequential field before secondary settings.
    pub fn validate(&self) -> Result<ValidatedStreamSettings, ConfigError> {
        let stream = self.validated_stream()?;
        if !(MIN_AUDIO_BITRATE_KBPS..=MAX_AUDIO_BITRATE_KBPS).contains(&self.audio_bitrate_kbps) {
            return Err(ConfigError::new(
                "audio_bitrate",
                format!(
                    "Invalid audio bitrate \"{}\". Use {MIN_AUDIO_BITRATE_KBPS}-{MAX_AUDIO_BITRATE_KBPS} kbps.",
                    self.audio_bitrate_kbps
                ),
            ));
        }
        if !(8_000..=96_000).contains(&self.audio_sample_rate) {
            return Err(ConfigError::new(
                "audio_sample_rate",
                format!(
                    "Invalid audio sample rate \"{}\". Use 8000-96000 Hz.",
                    self.audio_sample_rate
                ),
            ));
        }
        if !(1..=2).contains(&self.audio_channels) {
            return Err(ConfigError::new(
                "audio_channels",
                "Audio channels must be 1 (mono) or 2 (stereo).",
            ));
        }
        if !(MIN_KEYFRAME_INTERVAL_SEC..=MAX_KEYFRAME_INTERVAL_SEC)
            .contains(&self.keyframe_interval_sec)
        {
            return Err(ConfigError::new(
                "keyframe_interval",
                format!(
                    "Invalid keyframe interval \"{}\". Use {MIN_KEYFRAME_INTERVAL_SEC}-{MAX_KEYFRAME_INTERVAL_SEC} seconds.",
                    self.keyframe_interval_sec
                ),
            ));
        }
        if self.recording_dir.trim().is_empty() {
            return Err(ConfigError::new(
                "recording_dir",
                "Choose a folder for recordings before starting a recording.",
            ));
        }
        let filename = self.recording_filename.trim();
        if !filename.is_empty()
            && (filename.contains('/') || filename.contains('\\') || filename.contains(".."))
        {
            return Err(ConfigError::new(
                "recording_filename",
                "Recording filename must be a plain file name without folders or '..'.",
            ));
        }
        Ok(stream)
    }

    pub fn keyframe_interval_frames(&self, fps: u32) -> u32 {
        self.keyframe_interval_sec.max(1) * fps.max(1)
    }

    pub fn estimated_video_mb_per_minute(&self) -> f32 {
        self.bitrate_kbps as f32 / 8.0 * 60.0 / 1024.0
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum DestinationPlatform {
    #[default]
    YouTube,
    Facebook,
    Twitch,
    Custom,
}

impl DestinationPlatform {
    pub const ALL: [DestinationPlatform; 4] =
        [Self::YouTube, Self::Facebook, Self::Twitch, Self::Custom];

    pub fn label(self) -> &'static str {
        match self {
            Self::YouTube => "YouTube",
            Self::Facebook => "Facebook",
            Self::Twitch => "Twitch",
            Self::Custom => "Custom",
        }
    }
}

/// Streaming destination. `stream_key` is stored in clear in this Phase 1
/// foundation but is never logged or rendered unmasked — see [`Self::masked_key`].
fn default_true() -> bool {
    true
}

/// Optional per-destination encoding overrides. Destinations with identical
/// effective profiles share one encoder; differing overrides get a dedicated
/// encoder profile while the Programme compositor/audio engine remain shared.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase", default)]
pub struct DestinationOverrides {
    pub resolution: Option<String>,
    pub fps: Option<u32>,
    pub video_bitrate_kbps: Option<u32>,
    pub audio_bitrate_kbps: Option<u32>,
    pub adaptive_bitrate: Option<bool>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Destination {
    pub id: String,
    pub name: String,
    pub platform: DestinationPlatform,
    pub protocol: StreamProtocol,
    pub server_url: String,
    pub stream_key: String,
    #[serde(default = "default_true")]
    pub enabled: bool,
    #[serde(default = "default_true")]
    pub tls_verify: bool,
    #[serde(default)]
    pub overrides: DestinationOverrides,
}

impl Destination {
    pub fn new(
        name: impl Into<String>,
        platform: DestinationPlatform,
        protocol: StreamProtocol,
        server_url: impl Into<String>,
        stream_key: impl Into<String>,
    ) -> Self {
        Self {
            id: create_id("dest"),
            name: name.into(),
            platform,
            protocol,
            server_url: server_url.into(),
            stream_key: stream_key.into(),
            enabled: true,
            tls_verify: true,
            overrides: DestinationOverrides::default(),
        }
    }

    /// Sample destination with clearly-labelled mock credentials so the UI
    /// never ships a real-looking stream key.
    pub fn sample_youtube() -> Self {
        Self {
            id: "dest-youtube-sample".into(),
            name: "YouTube (sample)".into(),
            platform: DestinationPlatform::YouTube,
            protocol: StreamProtocol::Rtmps,
            server_url: "rtmps://a.rtmp.youtube.com/live2".into(),
            stream_key: "mock-youtube-stream-key".into(),
            enabled: false,
            tls_verify: true,
            overrides: DestinationOverrides::default(),
        }
    }

    pub fn sample_custom() -> Self {
        Self {
            id: "dest-custom-sample".into(),
            name: "Custom RTMP (sample)".into(),
            platform: DestinationPlatform::Custom,
            protocol: StreamProtocol::Rtmp,
            server_url: "rtmp://127.0.0.1/live".into(),
            stream_key: "mock-local-stream-key".into(),
            enabled: false,
            tls_verify: true,
            overrides: DestinationOverrides::default(),
        }
    }

    pub fn validate(&self) -> Result<(), ConfigError> {
        if self.name.trim().is_empty() {
            return Err(ConfigError::new(
                "destination_name",
                "Enter a name for the destination.",
            ));
        }
        let url = self.server_url.trim();
        let expected = self.protocol.scheme();
        if !url.to_ascii_lowercase().starts_with(expected) || url.len() <= expected.len() {
            return Err(ConfigError::new(
                "destination_url",
                format!(
                    "The server URL for {} must start with {expected}.",
                    self.protocol.label()
                ),
            ));
        }
        if url.chars().any(char::is_whitespace) {
            return Err(ConfigError::new(
                "destination_url",
                "The server URL cannot contain spaces.",
            ));
        }
        // RTMP(S) always needs a stream key. SRT carries its stream id inside
        // the URL or key, so an empty key is tolerated there.
        if self.protocol != StreamProtocol::Srt && self.stream_key.trim().is_empty() {
            return Err(ConfigError::new(
                "destination_key",
                "Enter the stream key provided by the destination.",
            ));
        }
        if let Some(resolution) = &self.overrides.resolution {
            if parse_resolution(resolution).is_none() {
                return Err(ConfigError::new(
                    "destination_video",
                    "Destination resolution override must be WxH between 320x180 and 7680x4320.",
                ));
            }
        }
        if let Some(fps) = self.overrides.fps {
            if !(MIN_FPS..=MAX_FPS).contains(&fps) {
                return Err(ConfigError::new(
                    "destination_video",
                    "Destination frame-rate override is out of range.",
                ));
            }
        }
        if let Some(bitrate) = self.overrides.video_bitrate_kbps {
            if !(MIN_BITRATE_KBPS..=MAX_BITRATE_KBPS).contains(&bitrate) {
                return Err(ConfigError::new(
                    "destination_video",
                    "Destination video bitrate override is out of range.",
                ));
            }
        }
        if let Some(bitrate) = self.overrides.audio_bitrate_kbps {
            if !(MIN_AUDIO_BITRATE_KBPS..=MAX_AUDIO_BITRATE_KBPS).contains(&bitrate) {
                return Err(ConfigError::new(
                    "destination_audio",
                    "Destination audio bitrate override is out of range.",
                ));
            }
        }
        Ok(())
    }

    /// Server URL plus key for display only. Never used for logging.
    pub fn masked_key(&self) -> String {
        let key = self.stream_key.trim();
        if key.is_empty() {
            return "(not set)".into();
        }
        let tail: String = key
            .chars()
            .rev()
            .take(4)
            .collect::<String>()
            .chars()
            .rev()
            .collect();
        if key.chars().count() <= 4 {
            "••••".into()
        } else {
            format!("••••{tail}")
        }
    }

    /// Redact the stream key and URL credentials from arbitrary text before it
    /// can enter logs, diagnostics or UI error messages.
    pub fn redact(&self, text: &str) -> String {
        let mut out = text.to_string();
        let key = self.stream_key.trim();
        if key.len() >= 3 {
            out = out.replace(key, "[redacted]");
            let base = self.server_url.trim().trim_end_matches('/');
            let endpoint = format!("{base}/{key}");
            out = out.replace(&endpoint, "[redacted endpoint]");
        }
        let mut result = String::with_capacity(out.len());
        for (idx, token) in out.split_whitespace().enumerate() {
            if idx > 0 {
                result.push(' ');
            }
            if (token.starts_with("rtmp://")
                || token.starts_with("rtmps://")
                || token.starts_with("srt://"))
                && token.contains('@')
            {
                if let (Some(scheme_end), Some(at)) = (token.find("://"), token.find('@')) {
                    result.push_str(&token[..scheme_end + 3]);
                    result.push_str("***@");
                    result.push_str(&token[at + 1..]);
                    continue;
                }
            }
            result.push_str(token);
        }
        result
    }

    /// Combined endpoint an encoder will connect to. For RTMP(S) the key is
    /// appended as a path segment; for SRT it is passed as `streamid`.
    pub fn endpoint(&self) -> String {
        let base = self.server_url.trim().trim_end_matches('/');
        match self.protocol {
            StreamProtocol::Rtmp | StreamProtocol::Rtmps => {
                if self.stream_key.trim().is_empty() {
                    base.to_string()
                } else {
                    format!("{base}/{}", self.stream_key.trim())
                }
            }
            StreamProtocol::Srt => {
                if self.stream_key.trim().is_empty() {
                    base.to_string()
                } else {
                    format!("{base}?streamid={}", self.stream_key.trim())
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolution_parser_matches_js_rules() {
        assert_eq!(parse_resolution("1920x1080"), Some((1920, 1080)));
        assert_eq!(parse_resolution(" 1280 × 720 "), Some((1280, 720)));
        // Odd dimensions round down to even.
        assert_eq!(parse_resolution("1921x1081"), Some((1920, 1080)));
        assert_eq!(parse_resolution("319x180"), None);
        assert_eq!(parse_resolution("7682x4320"), None);
        assert_eq!(parse_resolution("1920*1080"), None);
        assert_eq!(parse_resolution("abcxdef"), None);
    }

    #[test]
    fn stream_validation_reports_operator_messages() {
        let ok = normalize_stream_settings("1280x720", 60, 4500).unwrap();
        assert_eq!(ok.width, 1280);
        assert_eq!(ok.height, 720);
        assert_eq!(ok.resolution, "1280x720");
        assert!(!ok.non_standard_fps);

        let err = normalize_stream_settings("1024x576", 15, 3000).unwrap();
        assert!(err.non_standard_fps);

        let bad = normalize_stream_settings("nope", 30, 3000).unwrap_err();
        assert_eq!(bad.field, "resolution");
        let bad = normalize_stream_settings("1920x1080", 121, 3000).unwrap_err();
        assert_eq!(bad.field, "fps");
        let bad = normalize_stream_settings("1920x1080", 30, 399).unwrap_err();
        assert_eq!(bad.field, "bitrate");
    }

    #[test]
    fn destination_validation_and_masking() {
        let sample = Destination::sample_youtube();
        assert!(sample.validate().is_ok());
        assert_eq!(sample.masked_key(), "••••-key");
        assert!(sample.endpoint().ends_with("/mock-youtube-stream-key"));

        let mut broken = Destination::new(
            "Custom",
            DestinationPlatform::Custom,
            StreamProtocol::Rtmp,
            "https://example.com/live",
            "",
        );
        assert_eq!(broken.validate().unwrap_err().field, "destination_url");
        broken.server_url = "rtmp://example.com/live".into();
        assert_eq!(broken.validate().unwrap_err().field, "destination_key");
        broken.stream_key = "abc".into();
        assert!(broken.validate().is_ok());

        let srt = Destination::new(
            "SRT",
            DestinationPlatform::Custom,
            StreamProtocol::Srt,
            "srt://example.com:9000",
            "",
        );
        assert!(srt.validate().is_ok());
    }
}
