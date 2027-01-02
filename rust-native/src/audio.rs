//! Audio configuration, routing and the scene-derived audio mix.
//!
//! Mirrors the rules in `src/services/audioInputGraph.ts`,
//! `src/services/sceneAudio.ts`, `src/services/audioConstraints.ts` and the
//! audio-related fields used by `StreamingStudioModal`. Real WebAudio/ALSA/
//! PipeWire acquisition is deferred to Phase 2; this module owns the validated
//! settings and computes the channel list a real `AudioInputGraph` will feed.

use std::collections::{HashMap, HashSet};

use serde::{Deserialize, Serialize};

use crate::activation::{MAX_ACTIVATION_DEPTH, collect_visible_elements};
use crate::scene::model::{ElementKind, SceneDocument};

pub const MAX_AUDIO_GAIN: f32 = 2.0;
pub const MAX_AUDIO_DELAY_MS: u32 = 5000;
pub const DEFAULT_AUDIO_GAIN: f32 = 1.0;
pub const AUDIO_SAMPLE_RATE: u32 = 48_000;

/// Convert the audio input graph source names from `audioInputGraph.ts`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum AudioGraphSource {
    Device,
    Scene,
    #[default]
    Mix,
}

impl AudioGraphSource {
    pub fn label(self) -> &'static str {
        match self {
            Self::Device => "Device",
            Self::Scene => "Scene",
            Self::Mix => "Mix",
        }
    }
}

/// Operator-facing audio input selection (`sceneAudioInputOptions`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum AudioSourceSetting {
    /// Always the selected microphone / line input.
    Device,
    /// Programme mix (enabled scene audio) when available.
    Program,
    /// Selected microphone / line input plus the scene mix.
    #[default]
    Mix,
    /// No audio track is sent to the encoder.
    Silent,
}

impl AudioSourceSetting {
    pub const ALL: [AudioSourceSetting; 4] = [Self::Device, Self::Program, Self::Mix, Self::Silent];

    pub fn label(self) -> &'static str {
        match self {
            Self::Device => "Microphone / line",
            Self::Program => "Programme mix",
            Self::Mix => "Microphone + programme",
            Self::Silent => "Silent",
        }
    }

    pub fn id(self) -> &'static str {
        match self {
            Self::Device => "device",
            Self::Program => "program",
            Self::Mix => "mix",
            Self::Silent => "silent",
        }
    }

    /// Graph source used when this setting has a scene/device feed.
    pub fn graph_source(self, has_scene_audio: bool) -> Option<AudioGraphSource> {
        match self {
            Self::Device => Some(AudioGraphSource::Device),
            Self::Program => has_scene_audio.then_some(AudioGraphSource::Scene),
            Self::Mix => Some(AudioGraphSource::Mix),
            Self::Silent => None,
        }
    }
}

/// The encoder-facing input chosen by [`AudioConfig::resolve_encoder_input`].
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum ResolvedAudioInput {
    Device {
        device_id: String,
    },
    Scene,
    Mix {
        device_id: String,
        scene_included: bool,
    },
}

impl ResolvedAudioInput {
    pub fn graph_source(&self) -> AudioGraphSource {
        match self {
            Self::Device { .. } => AudioGraphSource::Device,
            Self::Scene => AudioGraphSource::Scene,
            Self::Mix { .. } => AudioGraphSource::Mix,
        }
    }

    pub fn label(&self) -> &'static str {
        match self {
            Self::Device { .. } => "Microphone / line",
            Self::Scene => "Programme mix",
            Self::Mix { .. } => "Microphone + programme",
        }
    }
}

/// Clamp linear gain into 0..=2; non-finite input falls back to unity.
pub fn clamp_gain(value: f32) -> f32 {
    if value.is_finite() {
        value.clamp(0.0, MAX_AUDIO_GAIN)
    } else {
        DEFAULT_AUDIO_GAIN
    }
}

/// Round and clamp an A/V delay (milliseconds) into 0..=5000.
pub fn clamp_audio_delay_ms(value: i64) -> u32 {
    value.clamp(0, MAX_AUDIO_DELAY_MS as i64) as u32
}

/// Validated audio input settings (stable graph configuration).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AudioConfig {
    pub source: AudioSourceSetting,
    pub device_id: String,
    /// Linear microphone / line gain, 0..=2.
    pub gain: f32,
    pub muted: bool,
    /// Linear gain applied to the programme/scene mix, 0..=2.
    pub scene_gain: f32,
    pub scene_muted: bool,
    /// A/V alignment delay in milliseconds, 0..=5000.
    pub delay_ms: u32,
}

impl Default for AudioConfig {
    fn default() -> Self {
        Self {
            source: AudioSourceSetting::Mix,
            device_id: String::new(),
            gain: DEFAULT_AUDIO_GAIN,
            muted: false,
            scene_gain: DEFAULT_AUDIO_GAIN,
            scene_muted: false,
            delay_ms: 0,
        }
    }
}

impl AudioConfig {
    pub fn new(source: AudioSourceSetting) -> Self {
        Self {
            source,
            ..Self::default()
        }
    }

    /// Clamp every numeric field and repair non-finite values. Never rejects a
    /// config; out-of-range UI values snap back into the supported limits.
    pub fn normalized(&self) -> Self {
        Self {
            source: self.source,
            device_id: self.device_id.trim().to_string(),
            gain: clamp_gain(self.gain),
            muted: self.muted,
            scene_gain: clamp_gain(self.scene_gain),
            scene_muted: self.scene_muted,
            delay_ms: self.delay_ms.min(MAX_AUDIO_DELAY_MS),
        }
    }

    pub fn set_delay_ms(&mut self, delay_ms: i64) {
        self.delay_ms = clamp_audio_delay_ms(delay_ms);
    }

    pub fn set_gain(&mut self, gain: f32) {
        self.gain = clamp_gain(gain);
    }

    pub fn set_scene_gain(&mut self, gain: f32) {
        self.scene_gain = clamp_gain(gain);
    }

    /// Stable input graph source, or `None` when silent.
    pub fn graph_source(&self, has_scene_audio: bool) -> Option<AudioGraphSource> {
        self.source.graph_source(has_scene_audio)
    }

    /// Resolve the input the live encoder should receive:
    ///
    ///  * `device`  → selected microphone/line input
    ///  * `program` → scene mix when present, otherwise `None` (no track)
    ///  * `mix`     → microphone plus scene mix when present
    ///  * `silent`  → `None`
    ///
    /// This mirrors `sceneAudioInputOptions()` in `src/scene/sceneAudio.ts`,
    /// including the authoritative operator selection.
    pub fn resolve_encoder_input(&self, has_scene_audio: bool) -> Option<ResolvedAudioInput> {
        match self.source {
            AudioSourceSetting::Device => Some(ResolvedAudioInput::Device {
                device_id: self.device_id.clone(),
            }),
            AudioSourceSetting::Program => has_scene_audio.then_some(ResolvedAudioInput::Scene),
            AudioSourceSetting::Mix => Some(ResolvedAudioInput::Mix {
                device_id: self.device_id.clone(),
                scene_included: has_scene_audio,
            }),
            AudioSourceSetting::Silent => None,
        }
    }

    /// Effective microphone gain after mute. The scene mix has its own gain.
    pub fn effective_microphone_gain(&self) -> f32 {
        if self.muted {
            0.0
        } else {
            clamp_gain(self.gain)
        }
    }

    /// Effective scene mix gain after mute.
    pub fn effective_scene_gain(&self) -> f32 {
        if self.scene_muted {
            0.0
        } else {
            clamp_gain(self.scene_gain)
        }
    }

    /// Whether the resolved input contributes any scene audio at all.
    pub fn scene_audio_included(&self, has_scene_audio: bool) -> bool {
        match self.source {
            AudioSourceSetting::Program => has_scene_audio && !self.scene_muted,
            AudioSourceSetting::Mix => has_scene_audio && !self.scene_muted,
            _ => false,
        }
    }
}

/// Clean broadcast capture constraints (AGC/noise suppression/echo cancellation
/// disabled) as a serialisable description for the Phase 2 capture backend.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CaptureConstraints {
    pub device_id: Option<String>,
    pub echo_cancellation: bool,
    pub noise_suppression: bool,
    pub auto_gain_control: bool,
    pub channel_count: u8,
    pub sample_rate: u32,
    pub sample_size_bits: u8,
}

/// Capture constraints matching `rawAudioConstraints()`.
pub fn raw_audio_constraints(device_id: &str) -> CaptureConstraints {
    CaptureConstraints {
        device_id: (!device_id.is_empty()).then(|| device_id.to_string()),
        echo_cancellation: false,
        noise_suppression: false,
        auto_gain_control: false,
        channel_count: 2,
        sample_rate: AUDIO_SAMPLE_RATE,
        sample_size_bits: 16,
    }
}

/// Retry delays used after a lost input; the last value repeats.
pub const AUDIO_RETRY_DELAYS_MS: [u64; 4] = [500, 1000, 2000, 5000];

pub fn retry_delay_for_attempt(attempt: u32, delays: &[u64]) -> u64 {
    if delays.is_empty() {
        return 1000;
    }
    let index = (attempt as usize).min(delays.len() - 1);
    delays[index]
}

/// Status a live `AudioInputGraph` publishes. Kept in core so the workspace
/// can show device-loss recoveries without knowing about the capture backend.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AudioInputStatus {
    pub active: bool,
    pub source: AudioGraphSource,
    pub device_id: String,
    pub delay_ms: u32,
    /// Successful source swaps after a device loss.
    pub restarts: u32,
    pub error: Option<String>,
    /// Phase 1 adapters do not open real capture devices.
    pub mock: bool,
}

impl Default for AudioInputStatus {
    fn default() -> Self {
        Self {
            active: false,
            source: AudioGraphSource::Mix,
            device_id: String::new(),
            delay_ms: 0,
            restarts: 0,
            error: None,
            mock: true,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum AudioChannelKind {
    #[default]
    AudioInput,
    Media,
    Ndi,
}

impl AudioChannelKind {
    pub fn label(self) -> &'static str {
        match self {
            Self::AudioInput => "Audio input",
            Self::Media => "Media",
            Self::Ndi => "NDI",
        }
    }
}

/// One audio-bearing element discovered in the active scene graph.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AudioChannel {
    /// Stable key `kind:sceneId:elementId`.
    pub key: String,
    pub scene_id: String,
    pub element_id: String,
    pub name: String,
    pub kind: AudioChannelKind,
    /// Linear channel gain after mixer overrides.
    pub gain: f32,
    /// The element's own mute/disable state (input muted / media audio off).
    pub intrinsic_muted: bool,
    /// Final mute state (intrinsic mute OR mixer override).
    pub muted: bool,
    /// Whether this channel contributes to the live mix when unmuted.
    pub on_air: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct ChannelOverride {
    pub gain: Option<f32>,
    pub muted: Option<bool>,
}

/// The scene mix: channels discovered from the visible scene graph plus
/// per-channel operator overrides. The graph, not UI mount state, decides what
/// is active.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct AudioMixer {
    pub config: AudioConfig,
    pub overrides: HashMap<String, ChannelOverride>,
}

impl AudioMixer {
    pub fn new(config: AudioConfig) -> Self {
        Self {
            config: config.normalized(),
            overrides: HashMap::new(),
        }
    }

    pub fn set_config(&mut self, config: AudioConfig) {
        self.config = config.normalized();
    }

    /// Discover audio-capable elements in `scene` and its visible nested scenes.
    /// Order is deterministic: scene depth-first, then element document order.
    /// Disabled media and muted inputs are still listed so the operator can see
    /// why they are not on air; [`AudioChannel::on_air`] reports contribution.
    pub fn discover_channels(
        &self,
        scene: &SceneDocument,
        library: &[SceneDocument],
    ) -> Vec<AudioChannel> {
        let by_id: HashMap<String, SceneDocument> = library
            .iter()
            .cloned()
            .map(|scene| (scene.id.clone(), scene))
            .collect();
        let mut channels = Vec::new();
        let mut seen = HashSet::new();
        for (scene_id, element) in collect_visible_elements(scene, &by_id) {
            let base = element.base();
            let (kind, gain, intrinsic_muted, on_air) = match element {
                crate::scene::SceneElement::AudioInput(input) => {
                    (AudioChannelKind::AudioInput, 1.0, input.muted, !input.muted)
                }
                crate::scene::SceneElement::Media(media) => (
                    AudioChannelKind::Media,
                    clamp_gain(media.volume),
                    false,
                    media.audio_enabled && media.volume > 0.0,
                ),
                crate::scene::SceneElement::Browser(browser)
                    if browser.url.to_ascii_lowercase().starts_with("ndi://") =>
                {
                    (AudioChannelKind::Ndi, 1.0, false, true)
                }
                _ => continue,
            };
            let key_prefix = match kind {
                AudioChannelKind::AudioInput => "audio-input",
                AudioChannelKind::Media => "media",
                AudioChannelKind::Ndi => "ndi",
            };
            let key = format!("{key_prefix}:{scene_id}:{}", base.id);
            if !seen.insert(key.clone()) {
                continue;
            }
            let mut channel = AudioChannel {
                key: key.clone(),
                scene_id: scene_id.to_string(),
                element_id: base.id.clone(),
                name: base.name.clone(),
                kind,
                gain,
                intrinsic_muted,
                muted: intrinsic_muted,
                on_air,
            };
            if let Some(overrides) = self.overrides.get(&key) {
                if let Some(gain) = overrides.gain {
                    channel.gain = clamp_gain(gain);
                }
                if let Some(muted) = overrides.muted {
                    channel.muted = channel.muted || muted;
                }
            }
            channels.push(channel);
        }
        channels
    }

    pub fn has_scene_audio(&self, scene: &SceneDocument, library: &[SceneDocument]) -> bool {
        self.discover_channels(scene, library)
            .iter()
            .any(|channel| channel.on_air && !channel.muted && channel.gain > 0.0)
    }

    pub fn set_channel_gain(&mut self, key: &str, gain: f32) {
        self.overrides.entry(key.to_string()).or_default().gain = Some(clamp_gain(gain));
    }

    pub fn set_channel_muted(&mut self, key: &str, muted: bool) {
        self.overrides.entry(key.to_string()).or_default().muted = Some(muted);
    }

    pub fn clear_channel_overrides(&mut self) {
        self.overrides.clear();
    }

    /// Summary used for diagnostics, meters and UI status.
    pub fn mix_levels(&self, channels: &[AudioChannel]) -> MixLevels {
        let active: Vec<&AudioChannel> = channels
            .iter()
            .filter(|channel| channel.on_air && !channel.muted && channel.gain > 0.0)
            .collect();
        let scene_sum: f32 = active.iter().map(|channel| channel.gain).sum();
        let effective_scene_gain = if self.config.scene_muted {
            0.0
        } else {
            clamp_gain(self.config.scene_gain)
        };
        MixLevels {
            channel_count: channels.len(),
            active_channel_count: active.len(),
            scene_sum,
            effective_scene_gain,
            scene_mix_level: (scene_sum * effective_scene_gain).clamp(0.0, 16.0),
            microphone_level: clamp_gain(self.config.gain),
            microphone_muted: self.config.muted,
            delay_ms: self.config.delay_ms,
        }
    }
}

/// Computed levels for the current scene mix and microphone path.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MixLevels {
    pub channel_count: usize,
    pub active_channel_count: usize,
    /// Sum of active channel gains before the scene gain stage.
    pub scene_sum: f32,
    pub effective_scene_gain: f32,
    /// Combined scene mix gain (scene_sum × scene gain), capped for display.
    pub scene_mix_level: f32,
    pub microphone_level: f32,
    pub microphone_muted: bool,
    pub delay_ms: u32,
}

/// Names of the audio-capable element kinds (used by the editor to decide
/// whether a new element will appear in the mixer).
pub fn is_audio_capable(kind: ElementKind) -> bool {
    matches!(
        kind,
        ElementKind::AudioInput | ElementKind::Media | ElementKind::Browser
    )
}

/// Maximum nesting depth for scene audio discovery (same as activation).
pub const AUDIO_MAX_NESTED_DEPTH: usize = MAX_ACTIVATION_DEPTH;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn config_clamps_gain_and_delay() {
        let config = AudioConfig {
            source: AudioSourceSetting::Mix,
            device_id: " mic-1 ".into(),
            gain: 7.5,
            muted: false,
            scene_gain: f32::NAN,
            scene_muted: false,
            delay_ms: 9000,
        }
        .normalized();
        assert_eq!(config.device_id, "mic-1");
        assert_eq!(config.gain, MAX_AUDIO_GAIN);
        assert_eq!(config.scene_gain, DEFAULT_AUDIO_GAIN);
        assert_eq!(config.delay_ms, MAX_AUDIO_DELAY_MS);
        assert_eq!(clamp_audio_delay_ms(-40), 0);
        assert_eq!(clamp_audio_delay_ms(720), 720);
    }

    #[test]
    fn source_resolution_matches_scene_audio_rules() {
        let device = AudioConfig::new(AudioSourceSetting::Device);
        assert!(matches!(
            device.resolve_encoder_input(true),
            Some(ResolvedAudioInput::Device { .. })
        ));

        let program = AudioConfig::new(AudioSourceSetting::Program);
        assert_eq!(
            program.resolve_encoder_input(true),
            Some(ResolvedAudioInput::Scene)
        );
        assert_eq!(program.resolve_encoder_input(false), None);

        let mix = AudioConfig::new(AudioSourceSetting::Mix);
        assert_eq!(
            mix.resolve_encoder_input(true),
            Some(ResolvedAudioInput::Mix {
                device_id: String::new(),
                scene_included: true
            })
        );
        assert_eq!(
            mix.resolve_encoder_input(false),
            Some(ResolvedAudioInput::Mix {
                device_id: String::new(),
                scene_included: false
            })
        );

        let silent = AudioConfig::new(AudioSourceSetting::Silent);
        assert_eq!(silent.resolve_encoder_input(true), None);
        assert_eq!(silent.graph_source(true), None);
    }

    #[test]
    fn raw_constraints_disable_voice_processing() {
        let constraints = raw_audio_constraints("usb-1");
        assert!(!constraints.echo_cancellation);
        assert!(!constraints.noise_suppression);
        assert!(!constraints.auto_gain_control);
        assert_eq!(constraints.sample_rate, 48_000);
        assert_eq!(constraints.channel_count, 2);
        assert_eq!(constraints.device_id.as_deref(), Some("usb-1"));
    }
}
