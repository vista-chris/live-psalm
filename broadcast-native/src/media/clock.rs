//! Shared media timing and A/V synchronisation.
//!
//! Video frame timestamps and audio sample timestamps are mapped onto one
//! monotonic session timeline. Media/capture timestamps are never discarded in
//! favour of arrival wall-clock alone: the first video/audio timestamp anchors
//! a source-to-session mapping, audio chunks are tracked by sample count, and
//! the engine measures audio-clock drift against the monotonic session clock.
//! A backwards jump or large gap starts a new segment anchored to the current
//! session time so synchronisation recovers after seeks, device reconnects or
//! playback restarts.
//!
//! The configured A/V audio offset is applied to mapped audio presentation
//! timestamps and reported separately for diagnostics.

use serde::{Deserialize, Serialize};

pub const DEFAULT_DRIFT_THRESHOLD_MS: f32 = 150.0;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct MappedAudioTimestamp {
    /// Presentation timestamp on the shared session timeline (microseconds),
    /// including the configured audio offset.
    pub timestamp_us: u64,
    pub duration_us: u64,
    /// True when a gap/backwards jump started a new audio segment.
    pub discontinuity: bool,
    pub drift_ms: f32,
    pub rate: f32,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct SyncSnapshot {
    pub last_video_timestamp_us: Option<u64>,
    pub last_audio_timestamp_us: Option<u64>,
    /// (audio - video) presentation offset in milliseconds.
    pub av_offset_ms: f32,
    pub peak_av_offset_ms: f32,
    pub configured_offset_ms: f32,
    pub audio_drift_ms: f32,
    pub audio_peak_drift_ms: f32,
    pub audio_rate: f32,
    pub audio_discontinuities: u64,
    pub video_discontinuities: u64,
    pub audio_chunks: u64,
    pub video_frames: u64,
    pub variable_frame_gap_ms: f32,
    pub recovered_segments: u64,
}

#[derive(Clone, Debug)]
struct DriftTracker {
    first_audio_us: Option<u64>,
    first_session_us: Option<u64>,
    last_audio_us: u64,
    last_session_us: u64,
    smoothed_drift_us: f32,
    peak_drift_us: f32,
    samples: u64,
}

impl Default for DriftTracker {
    fn default() -> Self {
        Self {
            first_audio_us: None,
            first_session_us: None,
            last_audio_us: 0,
            last_session_us: 0,
            smoothed_drift_us: 0.0,
            peak_drift_us: 0.0,
            samples: 0,
        }
    }
}

impl DriftTracker {
    fn reset(&mut self) {
        *self = Self::default();
    }

    fn sample(&mut self, audio_us: u64, session_us: u64) {
        self.last_audio_us = audio_us;
        self.last_session_us = session_us;
        if self.first_audio_us.is_none() {
            self.first_audio_us = Some(audio_us);
            self.first_session_us = Some(session_us);
            return;
        }
        let audio_elapsed = audio_us as i128 - self.first_audio_us.unwrap_or(audio_us) as i128;
        let session_elapsed =
            session_us as i128 - self.first_session_us.unwrap_or(session_us) as i128;
        let drift = (audio_elapsed - session_elapsed) as f64;
        let alpha = 0.05;
        if self.samples == 0 {
            self.smoothed_drift_us = drift as f32;
        } else {
            self.smoothed_drift_us =
                (self.smoothed_drift_us as f64 * (1.0 - alpha) + drift * alpha) as f32;
            self.peak_drift_us = self.peak_drift_us.max(drift.abs() as f32);
        }
        self.samples += 1;
    }

    fn rate(&self) -> f32 {
        let (Some(first_audio), Some(first_session)) = (self.first_audio_us, self.first_session_us)
        else {
            return 1.0;
        };
        if self.samples == 0 {
            return 1.0;
        }
        let session_elapsed = self.last_session_us as i128 - first_session as i128;
        if session_elapsed <= 0 {
            return 1.0;
        }
        let audio_elapsed = self.last_audio_us as i128 - first_audio as i128;
        (audio_elapsed as f64 / session_elapsed as f64).clamp(0.95, 1.05) as f32
    }
}

/// Monotonic A/V session clock mapper.
#[derive(Clone, Debug)]
pub struct MediaClock {
    offset_us: i64,
    video_anchor_source_us: Option<u64>,
    video_anchor_session_us: Option<u64>,
    last_video_source_us: Option<u64>,
    last_video_session_us: Option<u64>,
    last_video_gap_us: u64,
    audio_anchor_source_us: Option<u64>,
    audio_anchor_session_us: Option<u64>,
    last_audio_source_us: Option<u64>,
    last_audio_duration_us: u64,
    last_mapped_audio_us: Option<u64>,
    drift: DriftTracker,
    peak_av_offset_us: u64,
    audio_discontinuities: u64,
    video_discontinuities: u64,
    audio_chunks: u64,
    video_frames: u64,
    recovered_segments: u64,
}

impl Default for MediaClock {
    fn default() -> Self {
        Self::new()
    }
}

impl MediaClock {
    pub fn new() -> Self {
        Self {
            offset_us: 0,
            video_anchor_source_us: None,
            video_anchor_session_us: None,
            last_video_source_us: None,
            last_video_session_us: None,
            last_video_gap_us: 0,
            audio_anchor_source_us: None,
            audio_anchor_session_us: None,
            last_audio_source_us: None,
            last_audio_duration_us: 0,
            last_mapped_audio_us: None,
            drift: DriftTracker::default(),
            peak_av_offset_us: 0,
            audio_discontinuities: 0,
            video_discontinuities: 0,
            audio_chunks: 0,
            video_frames: 0,
            recovered_segments: 0,
        }
    }

    pub fn reset(&mut self) {
        *self = Self::new();
    }

    pub fn offset_us(&self) -> i64 {
        self.offset_us
    }

    /// Configure the A/V audio offset in microseconds. The existing broadcast
    /// UI uses 0..5000 ms; the clock accepts a small negative offset too for
    /// diagnostics/tests.
    pub fn set_offset_us(&mut self, offset_us: i64) {
        self.offset_us = offset_us.clamp(-5_000_000, 5_000_000);
    }

    pub fn set_offset_ms(&mut self, offset_ms: f32) {
        let value = if offset_ms.is_finite() {
            (offset_ms as f64 * 1000.0).round() as i64
        } else {
            0
        };
        self.set_offset_us(value);
    }

    /// Map a video frame's source timestamp (microseconds) onto the shared
    /// session timeline. `session_us` is the current monotonic session time and
    /// is used only when a new segment/discontinuity needs anchoring.
    pub fn map_video_timestamp(&mut self, source_us: u64, session_us: u64) -> u64 {
        let mut discontinuity = false;
        match (self.video_anchor_source_us, self.video_anchor_session_us) {
            (Some(anchor_source), Some(_)) => {
                if source_us < anchor_source {
                    discontinuity = true;
                } else if let Some(last) = self.last_video_source_us {
                    let gap = source_us.saturating_sub(last);
                    // More than 2 seconds of missing frames is a timing
                    // discontinuity (seek/pause/reconnect); recover a new anchor.
                    if gap > 2_000_000 {
                        discontinuity = true;
                    } else if let Some(last_session) = self.last_video_session_us {
                        let session_delta = session_us.saturating_sub(last_session);
                        self.last_video_gap_us = session_delta.abs_diff(gap);
                    }
                }
            }
            _ => {}
        }
        if discontinuity || self.video_anchor_source_us.is_none() {
            if discontinuity {
                self.video_discontinuities = self.video_discontinuities.saturating_add(1);
                self.recovered_segments = self.recovered_segments.saturating_add(1);
            }
            self.video_anchor_source_us = Some(source_us);
            self.video_anchor_session_us = Some(session_us);
        }
        let source_delta =
            source_us.saturating_sub(self.video_anchor_source_us.unwrap_or(source_us));
        let mapped = self
            .video_anchor_session_us
            .unwrap_or(session_us)
            .saturating_add(source_delta);
        self.last_video_source_us = Some(source_us);
        self.last_video_session_us = Some(mapped);
        self.video_frames = self.video_frames.saturating_add(1);
        mapped
    }

    /// Map one decoded audio chunk to the session timeline. `source_us` is the
    /// audio sample-clock timestamp, `duration_us` the chunk duration and
    /// `session_us` the monotonic session time when observed.
    pub fn map_audio_chunk(
        &mut self,
        source_us: u64,
        duration_us: u64,
        session_us: u64,
    ) -> MappedAudioTimestamp {
        let duration_us = duration_us.min(120_000_000);
        let mut discontinuity = false;
        if let (Some(last), Some(anchor)) = (self.last_audio_source_us, self.audio_anchor_source_us)
        {
            let expected = last.saturating_add(self.last_audio_duration_us);
            let tolerance = 50_000u64.max(duration_us.saturating_mul(3));
            if source_us < anchor
                || source_us < expected.saturating_sub(tolerance)
                || source_us > expected.saturating_add(tolerance)
            {
                discontinuity = true;
            }
        }
        if discontinuity || self.audio_anchor_source_us.is_none() {
            if discontinuity {
                self.audio_discontinuities = self.audio_discontinuities.saturating_add(1);
                self.recovered_segments = self.recovered_segments.saturating_add(1);
            }
            self.drift.reset();
            self.audio_anchor_source_us = Some(source_us);
            self.audio_anchor_session_us = Some(session_us);
        }
        self.drift.sample(source_us, session_us);
        let anchor_source = self.audio_anchor_source_us.unwrap_or(source_us);
        let anchor_session = self.audio_anchor_session_us.unwrap_or(session_us);
        let audio_elapsed = source_us.saturating_sub(anchor_source);
        let mut mapped = anchor_session as i128 + audio_elapsed as i128
            - self.drift.smoothed_drift_us as i128
            + self.offset_us as i128;
        let mapped_u = mapped.max(0) as u64;
        if let Some(last_mapped) = self.last_mapped_audio_us {
            mapped = mapped_u.max(last_mapped.saturating_add(1)) as i128;
        }
        let mapped = mapped.max(0) as u64;
        self.last_mapped_audio_us = Some(mapped);
        self.last_audio_source_us = Some(source_us);
        self.last_audio_duration_us = duration_us;
        self.audio_chunks = self.audio_chunks.saturating_add(1);
        if let (Some(video), Some(audio)) = (self.last_video_session_us, self.last_mapped_audio_us)
        {
            let offset = audio.abs_diff(video);
            self.peak_av_offset_us = self.peak_av_offset_us.max(offset);
        }
        MappedAudioTimestamp {
            timestamp_us: mapped,
            duration_us,
            discontinuity,
            drift_ms: self.drift.smoothed_drift_us / 1000.0,
            rate: self.drift.rate(),
        }
    }

    pub fn is_drifting(&self) -> bool {
        self.drift.smoothed_drift_us.abs() > DEFAULT_DRIFT_THRESHOLD_MS * 1000.0
    }

    pub fn snapshot(&self) -> SyncSnapshot {
        let av_offset_ms = match (self.last_video_session_us, self.last_mapped_audio_us) {
            (Some(video), Some(audio)) => (audio as i128 - video as i128) as f32 / 1000.0,
            _ => 0.0,
        };
        SyncSnapshot {
            last_video_timestamp_us: self.last_video_session_us,
            last_audio_timestamp_us: self.last_mapped_audio_us,
            av_offset_ms,
            peak_av_offset_ms: self.peak_av_offset_us as f32 / 1000.0,
            configured_offset_ms: self.offset_us as f32 / 1000.0,
            audio_drift_ms: self.drift.smoothed_drift_us / 1000.0,
            audio_peak_drift_ms: self.drift.peak_drift_us / 1000.0,
            audio_rate: self.drift.rate(),
            audio_discontinuities: self.audio_discontinuities,
            video_discontinuities: self.video_discontinuities,
            audio_chunks: self.audio_chunks,
            video_frames: self.video_frames,
            variable_frame_gap_ms: self.last_video_gap_us as f32 / 1000.0,
            recovered_segments: self.recovered_segments,
        }
    }
}

/// Audio format requested from a capture device.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AudioFormat {
    pub sample_rate: u32,
    pub channels: u16,
}

impl Default for AudioFormat {
    fn default() -> Self {
        Self {
            sample_rate: 48_000,
            channels: 2,
        }
    }
}

/// Negotiate a supported capture format from a device capability list and an
/// operator preference. Falls back through common broadcast rates and channel
/// layouts without silently accepting an impossible zero-channel format.
pub fn negotiate_audio_format(
    requested: AudioFormat,
    supported_rates: &[u32],
    supported_channels: &[u16],
) -> AudioFormat {
    let rate = if supported_rates.is_empty() {
        requested.sample_rate.max(8_000)
    } else if supported_rates.contains(&requested.sample_rate) {
        requested.sample_rate
    } else {
        supported_rates
            .iter()
            .copied()
            .min_by_key(|rate| {
                let common_rank = match *rate {
                    48_000 => 0,
                    44_100 => 1,
                    32_000 => 2,
                    16_000 => 3,
                    _ => 10,
                };
                (
                    rate.abs_diff(requested.sample_rate.min(96_000)),
                    common_rank,
                )
            })
            .unwrap_or(48_000)
    };
    let channels = if supported_channels.is_empty() {
        requested.channels.max(1)
    } else if supported_channels.contains(&requested.channels) {
        requested.channels
    } else if supported_channels.contains(&2) && requested.channels >= 2 {
        2
    } else if supported_channels.contains(&1) {
        1
    } else {
        supported_channels[0]
    };
    AudioFormat {
        sample_rate: rate,
        channels: channels.max(1),
    }
}

/// Linear resampler and channel converter used for capture devices that do not
/// run at the engine's 48 kHz stereo internal rate. It is allocation-free once
/// constructed and carries interpolation phase across blocks.
#[derive(Clone, Debug)]
pub struct CaptureConverter {
    input_format: AudioFormat,
    output_format: AudioFormat,
    phase: f64,
    previous: [f32; 2],
    scratch: Vec<f32>,
}

impl CaptureConverter {
    pub fn new(input_format: AudioFormat, output_format: AudioFormat) -> Self {
        Self {
            input_format,
            output_format,
            phase: 0.0,
            previous: [0.0; 2],
            scratch: Vec::new(),
        }
    }

    pub fn input_format(&self) -> AudioFormat {
        self.input_format
    }

    pub fn output_format(&self) -> AudioFormat {
        self.output_format
    }

    /// Convert interleaved signed 16-bit PCM into interleaved f32 samples at
    /// the output format. `output` is cleared/reused rather than reallocated if
    /// it has enough capacity.
    pub fn convert_i16(&mut self, input: &[i16], output: &mut Vec<f32>) {
        let in_channels = self.input_format.channels.max(1) as usize;
        let in_frames = input.len() / in_channels;
        self.scratch.clear();
        self.scratch.reserve(in_frames.saturating_mul(2));
        for frame in 0..in_frames {
            let base = frame * in_channels;
            let left = input[base] as f32 / 32768.0;
            let right = if in_channels >= 2 {
                input[base + 1] as f32 / 32768.0
            } else {
                left
            };
            self.scratch.push(left);
            self.scratch.push(right);
        }
        let stereo = std::mem::take(&mut self.scratch);
        self.convert_f32_stereo(&stereo, output);
        self.scratch = stereo;
    }

    /// Convert interleaved stereo f32 frames (or mono source per the input
    /// format) to the output sample rate/channels.
    pub fn convert_f32_stereo(&mut self, input: &[f32], output: &mut Vec<f32>) {
        output.clear();
        let in_frames = input.len() / 2;
        if in_frames == 0 {
            return;
        }
        let ratio = self.input_format.sample_rate as f64 / self.output_format.sample_rate as f64;
        let out_channels = self.output_format.channels.max(1) as usize;
        // Position relative to current input block. Start at phase (in input
        // frames); interpolate between previous sample and current block.
        let mut pos = self.phase;
        let produce = |left: f32, right: f32, output: &mut Vec<f32>| {
            if out_channels == 1 {
                output.push((left + right) * 0.5);
            } else {
                output.push(left);
                output.push(right);
            }
        };
        while pos < in_frames as f64 {
            let index = pos.floor() as usize;
            let frac = (pos - index as f64) as f32;
            let (l0, r0) = if index == 0 {
                (self.previous[0], self.previous[1])
            } else {
                (input[(index - 1) * 2], input[(index - 1) * 2 + 1])
            };
            let (l1, r1) = (input[index * 2], input[index * 2 + 1]);
            produce(l0 + (l1 - l0) * frac, r0 + (r1 - r0) * frac, output);
            pos += ratio;
        }
        self.phase = pos - in_frames as f64;
        self.previous = [input[(in_frames - 1) * 2], input[(in_frames - 1) * 2 + 1]];
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn audio_format_negotiation_falls_back_to_supported_rate_and_channels() {
        let format = negotiate_audio_format(AudioFormat::default(), &[44_100, 16_000], &[1]);
        assert_eq!(format.sample_rate, 44_100);
        assert_eq!(format.channels, 1);
        let stereo = negotiate_audio_format(AudioFormat::default(), &[44_100, 48_000], &[1, 2]);
        assert_eq!(stereo, AudioFormat::default());
    }

    #[test]
    fn capture_converter_handles_mono_44100_to_stereo_48000() {
        let input_fmt = AudioFormat {
            sample_rate: 44_100,
            channels: 1,
        };
        let output_fmt = AudioFormat::default();
        let mut converter = CaptureConverter::new(input_fmt, output_fmt);
        let mut out = Vec::new();
        // 441 input frames at 44.1k = 10ms; expect ~480 output stereo frames.
        for _ in 0..10 {
            let chunk: Vec<i16> = (0..441)
                .map(|i| (i as i16 * 20).clamp(-32768, 32767))
                .collect();
            converter.convert_i16(&chunk, &mut out);
            assert!(out.len() % 2 == 0);
        }
        // Accumulate lengths across chunks separately to verify rate conversion.
        let mut converter = CaptureConverter::new(input_fmt, output_fmt);
        let mut total_frames = 0usize;
        let chunk = vec![1000i16; 441];
        for _ in 0..10 {
            converter.convert_i16(&chunk, &mut out);
            total_frames += out.len() / 2;
        }
        assert!(
            (total_frames as i32 - 4800).abs() <= 12,
            "got {total_frames}"
        );
        assert!(
            (out[0] - out[1]).abs() < 1e-6,
            "mono duplicates to both channels"
        );
    }

    #[test]
    fn media_clock_maps_video_and_audio_with_offset_and_recovers_discontinuity() {
        let mut clock = MediaClock::new();
        clock.set_offset_ms(120.0);
        let audio = clock.map_audio_chunk(1_000_000, 40_000, 1_000_000);
        assert!(!audio.discontinuity);
        assert_eq!(audio.timestamp_us, 1_120_000);
        let video = clock.map_video_timestamp(1_000_000, 1_000_000);
        assert_eq!(video, 1_000_000);
        let snap = clock.snapshot();
        assert!((snap.av_offset_ms - 120.0).abs() < 0.1);
        assert_eq!(snap.configured_offset_ms, 120.0);

        // Consecutive chunks keep advancing; audio timestamp is monotonic.
        let second = clock.map_audio_chunk(1_040_000, 20_000, 1_040_000);
        assert!(second.timestamp_us > audio.timestamp_us);
        assert_eq!(second.rate, 1.0);

        // Backwards jump (seek/reconnect) starts a new anchored segment.
        let seek = clock.map_audio_chunk(0, 20_000, 2_000_000);
        assert!(seek.discontinuity);
        assert_eq!(seek.timestamp_us, 2_120_000);
        assert_eq!(clock.snapshot().audio_discontinuities, 1);
        assert_eq!(clock.snapshot().recovered_segments, 1);
        // Video backwards jump also recovers.
        let _ = clock.map_video_timestamp(2_000_000, 2_000_000);
        let recovered_video = clock.map_video_timestamp(100, 3_000_000);
        assert_eq!(recovered_video, 3_000_000);
        assert_eq!(clock.snapshot().video_discontinuities, 1);
    }

    #[test]
    fn media_clock_detects_audio_drift_and_clamps_timestamp_monotonicity() {
        let mut clock = MediaClock::new();
        let mut last = 0;
        for i in 0..500u64 {
            // Audio sample clock runs 2% fast relative to session time.
            let audio_us = i * 20_400;
            let session_us = i * 20_000;
            let mapped = clock.map_audio_chunk(audio_us, 20_000, session_us);
            assert!(mapped.timestamp_us >= last);
            last = mapped.timestamp_us;
        }
        let snack = clock.snapshot();
        assert!(
            snack.audio_drift_ms.abs() > 100.0,
            "drift={}",
            snack.audio_drift_ms
        );
        assert!(clock.is_drifting());
        assert!(snack.audio_rate > 1.0);
    }
}
