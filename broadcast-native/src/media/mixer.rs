//! Real-time programme audio mixer and bounded lock-free sample rings.
//!
//! Hardware capture/monitor threads own blocking ALSA I/O and transfer PCM
//! through single-producer/single-consumer [`PcmRing`] buffers. The processing
//! thread drains those rings into preallocated scratch buffers, mixes the
//! selected operating mode, applies per-channel and programme gain/mute, A/V
//! delay and a safety limiter, publishes real meter values atomically and feeds
//! the monitor output ring. No allocations, locks or blocking I/O occur in the
//! per-block mix path; configuration changes are delivered between blocks.

use std::sync::Arc;

use std::sync::atomic::{AtomicU32, AtomicU64, AtomicUsize, Ordering};

use serde::{Deserialize, Serialize};

use crate::audio::{AudioChannelKind, AudioSourceSetting, clamp_gain};
use crate::broadcast_engine::hub::ProgrammeAudioSink;
use crate::media::clock::AudioFormat;

pub const ENGINE_SAMPLE_RATE: u32 = 48_000;
pub const ENGINE_CHANNELS: u16 = 2;
pub const ENGINE_BLOCK_FRAMES: usize = 480; // 10 ms at 48 kHz
pub const MAX_MIXER_SOURCES: usize = 24;
pub const MAX_MIXER_CHANNELS: usize = 24;
pub const MAX_DELAY_MS: u32 = 5_000;
pub const METER_FLOOR_DB: f32 = -60.0;

pub fn f32_to_atomic(value: f32) -> u32 {
    if value.is_finite() {
        value.to_bits()
    } else {
        0.0f32.to_bits()
    }
}

pub fn atomic_to_f32(bits: u32) -> f32 {
    f32::from_bits(bits)
}

pub fn linear_to_db(linear: f32) -> f32 {
    if !linear.is_finite() || linear <= 0.001 {
        METER_FLOOR_DB
    } else {
        (20.0 * linear.min(1.0).log10()).clamp(METER_FLOOR_DB, 0.0)
    }
}

/// Soft-knee programme limiter. Linear below 0.95 and smoothly bounded to 1.0
/// above it so summing many channels cannot clip the output integer format.
pub fn soft_limit(sample: f32) -> f32 {
    if !sample.is_finite() {
        return 0.0;
    }
    let magnitude = sample.abs();
    if magnitude <= 0.95 {
        sample
    } else {
        let excess = (magnitude - 0.95) / 0.05;
        let limited = 0.95 + 0.05 * excess.tanh();
        limited.copysign(sample)
    }
}

/// Bounded SPSC ring of interleaved f32 samples. Never allocates after
/// construction and never locks. The producer/consumer index math is
/// monotonic (`wrapping_sub`) so it is safe across wrap-around.
pub struct PcmRing {
    buffer: Box<[f32]>,
    capacity: usize,
    write: AtomicUsize,
    read: AtomicUsize,
    overruns: AtomicU64,
    underruns: AtomicU64,
}

impl std::fmt::Debug for PcmRing {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PcmRing")
            .field("capacity", &self.capacity)
            .field("used", &self.used())
            .field("overruns", &self.overruns.load(Ordering::Relaxed))
            .field("underruns", &self.underruns.load(Ordering::Relaxed))
            .finish()
    }
}

impl PcmRing {
    pub fn new(capacity_samples: usize) -> Self {
        let capacity = capacity_samples.max(1);
        Self {
            buffer: vec![0.0; capacity].into_boxed_slice(),
            capacity,
            write: AtomicUsize::new(0),
            read: AtomicUsize::new(0),
            overruns: AtomicU64::new(0),
            underruns: AtomicU64::new(0),
        }
    }

    pub fn with_duration(frames_per_second: u32, channels: u16, duration_ms: u32) -> Self {
        let samples = (frames_per_second as usize)
            .saturating_mul(channels.max(1) as usize)
            .saturating_mul(duration_ms.max(1) as usize)
            / 1000;
        Self::new(samples.max(2))
    }

    pub fn capacity(&self) -> usize {
        self.capacity
    }

    pub fn used(&self) -> usize {
        let write = self.write.load(Ordering::Acquire);
        let read = self.read.load(Ordering::Acquire);
        write.wrapping_sub(read).min(self.capacity)
    }

    pub fn free(&self) -> usize {
        self.capacity.saturating_sub(self.used())
    }

    pub fn overruns(&self) -> u64 {
        self.overruns.load(Ordering::Relaxed)
    }

    pub fn underruns(&self) -> u64 {
        self.underruns.load(Ordering::Relaxed)
    }

    /// Producer side: copy as many samples as fit. Missing samples are
    /// counted as overruns (dropped newest input) so a slow consumer never
    /// grows memory or blocks capture.
    pub fn push_slice(&self, samples: &[f32]) -> usize {
        let write = self.write.load(Ordering::Relaxed);
        let read = self.read.load(Ordering::Acquire);
        let used = write.wrapping_sub(read);
        let free = self.capacity.saturating_sub(used);
        let count = free.min(samples.len());
        if count < samples.len() {
            self.overruns
                .fetch_add((samples.len() - count) as u64, Ordering::Relaxed);
        }
        if count == 0 {
            return 0;
        }
        let start = write % self.capacity;
        let first = count.min(self.capacity - start);
        // SAFETY: single producer owns [write, write+count); consumer only
        // reads before `write` after the Release store below.
        unsafe {
            let ptr = self.buffer.as_ptr() as *mut f32;
            std::ptr::copy_nonoverlapping(samples.as_ptr(), ptr.add(start), first);
            if first < count {
                std::ptr::copy_nonoverlapping(samples.as_ptr().add(first), ptr, count - first);
            }
        }
        self.write
            .store(write.wrapping_add(count), Ordering::Release);
        count
    }

    pub fn push_sample(&self, sample: f32) -> bool {
        self.push_slice(&[sample]) == 1
    }

    /// Consumer side: copy up to `out.len()` available samples. Any remaining
    /// output slots are left untouched and counted as underruns (the audio
    /// path pads them with silence).
    pub fn pop_slice(&self, out: &mut [f32]) -> usize {
        let write = self.write.load(Ordering::Acquire);
        let read = self.read.load(Ordering::Relaxed);
        let available = write.wrapping_sub(read).min(self.capacity);
        let count = available.min(out.len());
        if count < out.len() {
            self.underruns
                .fetch_add((out.len() - count) as u64, Ordering::Relaxed);
        }
        if count == 0 {
            return 0;
        }
        let start = read % self.capacity;
        let first = count.min(self.capacity - start);
        // SAFETY: consumer owns [read, read+count); producer must not
        // overwrite until the Release store of the advanced read index below.
        unsafe {
            let ptr = self.buffer.as_ptr();
            std::ptr::copy_nonoverlapping(ptr.add(start), out.as_mut_ptr(), first);
            if first < count {
                std::ptr::copy_nonoverlapping(ptr, out.as_mut_ptr().add(first), count - first);
            }
        }
        self.read.store(read.wrapping_add(count), Ordering::Release);
        count
    }

    pub fn clear(&self) {
        let write = self.write.load(Ordering::Acquire);
        self.read.store(write, Ordering::Release);
    }
}

/// Atomic meter values updated by the processing thread and read by UI/
/// diagnostics without interfering with audio processing.
pub struct AudioMeterState {
    microphone_left: AtomicU32,
    microphone_right: AtomicU32,
    scene_left: AtomicU32,
    scene_right: AtomicU32,
    programme_left: AtomicU32,
    programme_right: AtomicU32,
    programme_rms_left: AtomicU32,
    programme_rms_right: AtomicU32,
    peak_db: AtomicU32,
    audio_clock_drift_ms: AtomicU32,
    audio_clock_us: AtomicU64,
    channel_peaks: [AtomicU32; MAX_MIXER_CHANNELS],
}

impl Default for AudioMeterState {
    fn default() -> Self {
        Self::new()
    }
}

impl AudioMeterState {
    pub fn new() -> Self {
        Self {
            microphone_left: AtomicU32::new(0),
            microphone_right: AtomicU32::new(0),
            scene_left: AtomicU32::new(0),
            scene_right: AtomicU32::new(0),
            programme_left: AtomicU32::new(0),
            programme_right: AtomicU32::new(0),
            programme_rms_left: AtomicU32::new(0),
            programme_rms_right: AtomicU32::new(0),
            peak_db: AtomicU32::new(f32_to_atomic(METER_FLOOR_DB)),
            audio_clock_drift_ms: AtomicU32::new(0),
            audio_clock_us: AtomicU64::new(0),
            channel_peaks: std::array::from_fn(|_| AtomicU32::new(0)),
        }
    }

    pub fn snapshot(&self, channel_count: usize) -> AudioMeterSnapshot {
        let channel_peaks = (0..channel_count.min(MAX_MIXER_CHANNELS))
            .map(|index| atomic_to_f32(self.channel_peaks[index].load(Ordering::Relaxed)))
            .collect();
        AudioMeterSnapshot {
            input_left: atomic_to_f32(self.microphone_left.load(Ordering::Relaxed)),
            input_right: atomic_to_f32(self.microphone_right.load(Ordering::Relaxed)),
            scene_left: atomic_to_f32(self.scene_left.load(Ordering::Relaxed)),
            scene_right: atomic_to_f32(self.scene_right.load(Ordering::Relaxed)),
            programme_left: atomic_to_f32(self.programme_left.load(Ordering::Relaxed)),
            programme_right: atomic_to_f32(self.programme_right.load(Ordering::Relaxed)),
            programme_rms: (atomic_to_f32(self.programme_rms_left.load(Ordering::Relaxed))
                + atomic_to_f32(self.programme_rms_right.load(Ordering::Relaxed)))
                * 0.5,
            peak_db: atomic_to_f32(self.peak_db.load(Ordering::Relaxed)),
            audio_clock_drift_ms: atomic_to_f32(self.audio_clock_drift_ms.load(Ordering::Relaxed)),
            audio_clock_us: self.audio_clock_us.load(Ordering::Relaxed),
            channel_peaks,
        }
    }

    fn store(
        &self,
        microphone: (f32, f32),
        scene: (f32, f32),
        programme: (f32, f32),
        rms: (f32, f32),
        drift_ms: f32,
        audio_clock_us: u64,
        channel_peaks: &[f32],
    ) {
        self.microphone_left
            .store(f32_to_atomic(microphone.0), Ordering::Relaxed);
        self.microphone_right
            .store(f32_to_atomic(microphone.1), Ordering::Relaxed);
        self.scene_left
            .store(f32_to_atomic(scene.0), Ordering::Relaxed);
        self.scene_right
            .store(f32_to_atomic(scene.1), Ordering::Relaxed);
        self.programme_left
            .store(f32_to_atomic(programme.0), Ordering::Relaxed);
        self.programme_right
            .store(f32_to_atomic(programme.1), Ordering::Relaxed);
        self.programme_rms_left
            .store(f32_to_atomic(rms.0), Ordering::Relaxed);
        self.programme_rms_right
            .store(f32_to_atomic(rms.1), Ordering::Relaxed);
        let peak = programme.0.max(programme.1);
        self.peak_db
            .store(f32_to_atomic(linear_to_db(peak)), Ordering::Relaxed);
        self.audio_clock_drift_ms
            .store(f32_to_atomic(drift_ms.abs()), Ordering::Relaxed);
        self.audio_clock_us.store(audio_clock_us, Ordering::Relaxed);
        for (index, value) in channel_peaks.iter().enumerate().take(MAX_MIXER_CHANNELS) {
            self.channel_peaks[index].store(f32_to_atomic(*value), Ordering::Relaxed);
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AudioMeterSnapshot {
    pub input_left: f32,
    pub input_right: f32,
    pub scene_left: f32,
    pub scene_right: f32,
    pub programme_left: f32,
    pub programme_right: f32,
    pub programme_rms: f32,
    pub peak_db: f32,
    pub audio_clock_drift_ms: f32,
    pub audio_clock_us: u64,
    pub channel_peaks: Vec<f32>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum MixerBus {
    Microphone,
    Scene,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum MixerSourceKind {
    CaptureDevice { device_id: String },
    Media { source_key: String },
    Synthetic,
}

#[derive(Clone, Debug)]
pub struct MixerSource {
    pub id: String,
    pub kind: MixerSourceKind,
    pub ring: Arc<PcmRing>,
}

#[derive(Clone, Debug)]
pub struct MixerChannel {
    /// Stable channel key matching `AudioChannel::key` (or `input:microphone`).
    pub key: String,
    pub label: String,
    pub kind: AudioChannelKind,
    pub bus: MixerBus,
    pub source_index: usize,
    pub gain: f32,
    pub muted: bool,
    pub on_air: bool,
}

/// Complete snapshot of mixer routing for one processing block. It is cloned
/// only when configuration changes; the audio thread swaps plans between
/// blocks.
#[derive(Clone, Debug)]
pub struct MixerPlan {
    pub revision: u64,
    pub mode: AudioSourceSetting,
    pub format: AudioFormat,
    pub block_frames: usize,
    pub mic_gain: f32,
    pub mic_muted: bool,
    pub scene_gain: f32,
    pub scene_muted: bool,
    pub delay_ms: u32,
    pub monitor_enabled: bool,
    pub monitor_volume: f32,
    pub monitor_ring: Option<Arc<PcmRing>>,
    /// Phase 4 Programme audio consumer sink. Written only while active.
    pub programme_output: Option<Arc<ProgrammeAudioSink>>,
    pub sources: Vec<MixerSource>,
    pub channels: Vec<MixerChannel>,
}

impl Default for MixerPlan {
    fn default() -> Self {
        Self {
            revision: 0,
            mode: AudioSourceSetting::Silent,
            format: AudioFormat::default(),
            block_frames: ENGINE_BLOCK_FRAMES,
            mic_gain: 1.0,
            mic_muted: false,
            scene_gain: 1.0,
            scene_muted: false,
            delay_ms: 0,
            monitor_enabled: false,
            monitor_volume: 0.7,
            monitor_ring: None,
            programme_output: None,
            sources: Vec::new(),
            channels: Vec::new(),
        }
    }
}

impl MixerPlan {
    pub fn includes_bus(&self, bus: MixerBus) -> bool {
        match self.mode {
            AudioSourceSetting::Device => bus == MixerBus::Microphone,
            AudioSourceSetting::Program => bus == MixerBus::Scene,
            AudioSourceSetting::Mix => true,
            AudioSourceSetting::Silent => false,
        }
    }

    pub fn channel_gain(&self, channel: &MixerChannel) -> f32 {
        if channel.muted || !channel.on_air || !self.includes_bus(channel.bus) {
            return 0.0;
        }
        let channel_gain = clamp_gain(channel.gain);
        let master = match channel.bus {
            MixerBus::Microphone => {
                if self.mic_muted {
                    0.0
                } else {
                    clamp_gain(self.mic_gain)
                }
            }
            MixerBus::Scene => {
                if self.scene_muted {
                    0.0
                } else {
                    clamp_gain(self.scene_gain)
                }
            }
        };
        channel_gain * master
    }
}

/// Processing results for one block (also used by tests).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct MixerBlockOutput {
    pub frames: usize,
    pub microphone_peak: (f32, f32),
    pub scene_peak: (f32, f32),
    pub programme_peak: (f32, f32),
    pub programme_rms: (f32, f32),
    pub source_underruns: u64,
    pub monitor_dropped_samples: u64,
}

/// Pure per-block programme mixer. All scratch buffers are allocated in
/// [`ProgrammeAudioMixer::new`] / [`ProgrammeAudioMixer::configure`], never in
/// `process_block`.
pub struct ProgrammeAudioMixer {
    block_frames: usize,
    source_buffers: Vec<Vec<f32>>,
    mixed: Vec<f32>,
    final_block: Vec<f32>,
    monitor_block: Vec<f32>,
    delay_history: Vec<f32>,
    delay_write: usize,
    channel_peaks: Vec<f32>,
    channel_display_peaks: Vec<f32>,
    display_microphone: (f32, f32),
    display_scene: (f32, f32),
    display_programme: (f32, f32),
    display_rms: (f32, f32),
    meters: Arc<AudioMeterState>,
    total_frames: u64,
    started_at: Option<std::time::Instant>,
}

impl ProgrammeAudioMixer {
    pub fn new(format: AudioFormat, block_frames: usize, meters: Arc<AudioMeterState>) -> Self {
        let block_frames = block_frames.max(1);
        let delay_capacity =
            (format.sample_rate as usize * MAX_DELAY_MS as usize / 1000).max(block_frames * 2) + 1;
        Self {
            block_frames,
            source_buffers: Vec::new(),
            mixed: vec![0.0; block_frames * format.channels.max(1) as usize],
            final_block: vec![0.0; block_frames * format.channels.max(1) as usize],
            monitor_block: vec![0.0; block_frames * format.channels.max(1) as usize],
            delay_history: vec![0.0; delay_capacity * 2],
            delay_write: 0,
            channel_peaks: vec![0.0; MAX_MIXER_CHANNELS],
            channel_display_peaks: vec![0.0; MAX_MIXER_CHANNELS],
            display_microphone: (0.0, 0.0),
            display_scene: (0.0, 0.0),
            display_programme: (0.0, 0.0),
            display_rms: (0.0, 0.0),
            meters,
            total_frames: 0,
            started_at: None,
        }
    }

    pub fn meters(&self) -> Arc<AudioMeterState> {
        self.meters.clone()
    }

    pub fn total_frames(&self) -> u64 {
        self.total_frames
    }

    pub fn configure(&mut self, plan: &MixerPlan) {
        let sample_len = self.block_frames * plan.format.channels.max(1) as usize;
        if self.mixed.len() != sample_len {
            self.mixed.resize(sample_len, 0.0);
            self.final_block.resize(sample_len, 0.0);
            self.monitor_block.resize(sample_len, 0.0);
        }
        if self.source_buffers.len() < plan.sources.len() {
            self.source_buffers
                .resize_with(plan.sources.len(), || vec![0.0; sample_len]);
        }
        for buffer in &mut self.source_buffers {
            if buffer.len() != sample_len {
                buffer.resize(sample_len, 0.0);
            }
        }
        let needed_channels = plan.channels.len().min(MAX_MIXER_CHANNELS);
        if self.channel_peaks.len() < needed_channels {
            self.channel_peaks.resize(needed_channels, 0.0);
        }
        if self.channel_display_peaks.len() < MAX_MIXER_CHANNELS {
            self.channel_display_peaks.resize(MAX_MIXER_CHANNELS, 0.0);
        }
        let delay_capacity = self.delay_history.len() / 2;
        if delay_capacity <= self.block_frames * 2 {
            let wanted = (plan.format.sample_rate as usize * MAX_DELAY_MS as usize / 1000)
                .max(self.block_frames * 2)
                + 1;
            self.delay_history = vec![0.0; wanted * 2];
            self.delay_write = 0;
        }
    }

    /// Process one fixed-size block. Contains no heap allocations and no
    /// blocking operations/locks. The returned meter values are also stored in
    /// the shared atomic meter state.
    pub fn process_block(&mut self, plan: &MixerPlan) -> MixerBlockOutput {
        let frames = self.block_frames;
        let channels = plan.format.channels.max(1) as usize;
        let sample_len = frames * channels;
        if self.mixed.len() != sample_len || self.source_buffers.len() < plan.sources.len() {
            self.configure(plan);
        }
        let now = std::time::Instant::now();
        let session_start = *self.started_at.get_or_insert(now);
        let session_us = now.duration_since(session_start).as_micros() as u64;
        self.mixed.fill(0.0);
        let channel_peak_len = plan.channels.len().min(MAX_MIXER_CHANNELS);
        self.channel_peaks[..channel_peak_len].fill(0.0);

        let mut source_underruns = 0u64;
        let mut input_peak = (0.0f32, 0.0f32);
        let mut scene_peak = (0.0f32, 0.0f32);
        // Drain each unique source ring exactly once per block.
        for (index, source) in plan.sources.iter().enumerate() {
            let Some(buffer) = self.source_buffers.get_mut(index) else {
                continue;
            };
            buffer.fill(0.0);
            let before = source.ring.underruns();
            source.ring.pop_slice(&mut buffer[..sample_len]);
            source_underruns =
                source_underruns.saturating_add(source.ring.underruns().saturating_sub(before));
            let peak_l = buffer
                .iter()
                .step_by(2)
                .fold(0.0f32, |peak, value| peak.max(value.abs()));
            let peak_r = buffer
                .iter()
                .skip(1)
                .step_by(2)
                .fold(0.0f32, |peak, value| peak.max(value.abs()));
            let _ = (source.kind.clone(), peak_l, peak_r);
        }

        for (channel_index, channel) in plan.channels.iter().enumerate() {
            if channel.bus == MixerBus::Microphone
                && (plan.mode == AudioSourceSetting::Device || plan.mode == AudioSourceSetting::Mix)
            {
                if let Some(buffer) = self.source_buffers.get(channel.source_index) {
                    for frame in 0..frames {
                        input_peak.0 = input_peak.0.max(buffer[frame * 2].abs());
                        input_peak.1 = input_peak.1.max(buffer[frame * 2 + 1].abs());
                    }
                }
            }
            let gain = plan.channel_gain(channel);
            let Some(buffer) = self.source_buffers.get(channel.source_index) else {
                continue;
            };
            if gain <= 0.0 {
                continue;
            }
            let mut peak = 0.0f32;
            for frame in 0..frames {
                let left = buffer[frame * 2] * gain;
                let right = if channels >= 2 {
                    buffer[frame * 2 + 1] * gain
                } else {
                    left
                };
                peak = peak.max(left.abs()).max(right.abs());
                self.mixed[frame * 2] += left;
                if channels >= 2 {
                    self.mixed[frame * 2 + 1] += right;
                }
                if channel.bus == MixerBus::Scene
                    && (plan.mode == AudioSourceSetting::Program
                        || plan.mode == AudioSourceSetting::Mix)
                {
                    scene_peak.0 = scene_peak.0.max(left.abs());
                    scene_peak.1 = scene_peak.1.max(right.abs());
                }
            }
            if channel_index < channel_peak_len {
                self.channel_peaks[channel_index] = peak;
            }
        }

        // Delay line is applied before the final safety limiter so every
        // output sample (monitor and programme meters) is bounded.
        let delay_frames = ((plan.delay_ms.min(MAX_DELAY_MS) as u64
            * plan.format.sample_rate as u64)
            / 1000) as usize;
        let delay_cap = self.delay_history.len() / 2;
        let delay_frames = delay_frames.min(delay_cap.saturating_sub(1));
        let mut programme_peak = (0.0f32, 0.0f32);
        let mut sum_sq_l = 0.0f64;
        let mut sum_sq_r = 0.0f64;
        for frame in 0..frames {
            let write_index = self.delay_write % delay_cap;
            self.delay_history[write_index * 2] = self.mixed[frame * 2];
            self.delay_history[write_index * 2 + 1] = if channels >= 2 {
                self.mixed[frame * 2 + 1]
            } else {
                self.mixed[frame * 2]
            };
            let read_index = (self.delay_write + delay_cap - delay_frames) % delay_cap;
            let left = soft_limit(self.delay_history[read_index * 2]);
            let right = soft_limit(self.delay_history[read_index * 2 + 1]);
            self.final_block[frame * 2] = left;
            if channels >= 2 {
                self.final_block[frame * 2 + 1] = right;
            }
            programme_peak.0 = programme_peak.0.max(left.abs());
            programme_peak.1 = programme_peak.1.max(right.abs());
            sum_sq_l += (left as f64) * (left as f64);
            sum_sq_r += (right as f64) * (right as f64);
            self.delay_write = (self.delay_write + 1) % delay_cap;
        }
        let rms = (
            (sum_sq_l / frames.max(1) as f64).sqrt() as f32,
            (sum_sq_r / frames.max(1) as f64).sqrt() as f32,
        );

        let mut monitor_dropped = 0u64;
        if plan.monitor_enabled {
            if let Some(ring) = &plan.monitor_ring {
                let gain = clamp_gain(plan.monitor_volume);
                for frame in 0..frames {
                    self.monitor_block[frame * 2] = self.final_block[frame * 2] * gain;
                    self.monitor_block[frame * 2 + 1] = if channels >= 2 {
                        self.final_block[frame * 2 + 1] * gain
                    } else {
                        self.final_block[frame * 2] * gain
                    };
                }
                let written = ring.push_slice(&self.monitor_block[..sample_len]);
                monitor_dropped = (sample_len - written) as u64;
            }
        }
        if let Some(sink) = &plan.programme_output {
            if sink.is_active() {
                sink.push(&self.final_block[..sample_len]);
            }
        }

        self.total_frames = self.total_frames.saturating_add(frames as u64);
        let audio_clock_us = self.total_frames * 1_000_000 / plan.format.sample_rate.max(1) as u64;
        let drift_ms = audio_clock_us as f32 / 1000.0 - session_us as f32 / 1000.0;
        // Standard peak-meter ballistics: follow fast attacks and decay 20%
        // per 10 ms block so a UI polling at 8-15 Hz still displays real peaks
        // instead of sampling a single silent inter-block instant.
        const DECAY: f32 = 0.8;
        self.display_microphone.0 = input_peak.0.max(self.display_microphone.0 * DECAY);
        self.display_microphone.1 = input_peak.1.max(self.display_microphone.1 * DECAY);
        self.display_scene.0 = scene_peak.0.max(self.display_scene.0 * DECAY);
        self.display_scene.1 = scene_peak.1.max(self.display_scene.1 * DECAY);
        self.display_programme.0 = programme_peak.0.max(self.display_programme.0 * DECAY);
        self.display_programme.1 = programme_peak.1.max(self.display_programme.1 * DECAY);
        self.display_rms.0 = rms.0.max(self.display_rms.0 * DECAY);
        self.display_rms.1 = rms.1.max(self.display_rms.1 * DECAY);
        for index in 0..channel_peak_len {
            self.channel_display_peaks[index] =
                self.channel_peaks[index].max(self.channel_display_peaks[index] * DECAY);
        }
        self.meters.store(
            self.display_microphone,
            self.display_scene,
            self.display_programme,
            self.display_rms,
            drift_ms,
            audio_clock_us,
            &self.channel_display_peaks,
        );

        MixerBlockOutput {
            frames,
            microphone_peak: input_peak,
            scene_peak,
            programme_peak,
            programme_rms: rms,
            source_underruns,
            monitor_dropped_samples: monitor_dropped,
        }
    }
}

/// Internal helper used by diagnostics/tests: a small FIFO of channel levels
/// with stable labels.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AudioChannelLevel {
    pub key: String,
    pub label: String,
    pub kind: AudioChannelKind,
    pub gain: f32,
    pub muted: bool,
    pub active: bool,
    pub peak: f32,
}

/// Convenience for building channel levels from a mixer plan + meter state.
pub fn channel_levels_from(
    plan: &MixerPlan,
    meters: &AudioMeterSnapshot,
) -> Vec<AudioChannelLevel> {
    plan.channels
        .iter()
        .enumerate()
        .map(|(index, channel)| AudioChannelLevel {
            key: channel.key.clone(),
            label: channel.label.clone(),
            kind: channel.kind,
            gain: channel.gain,
            muted: channel.muted,
            active: plan.channel_gain(channel) > 0.0,
            peak: meters.channel_peaks.get(index).copied().unwrap_or(0.0),
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn plan_for(
        sources: &[(&str, MixerSourceKind)],
        channels: Vec<MixerChannel>,
        mode: AudioSourceSetting,
    ) -> MixerPlan {
        MixerPlan {
            revision: 1,
            mode,
            format: AudioFormat::default(),
            block_frames: 8,
            sources: sources
                .iter()
                .map(|(id, kind)| MixerSource {
                    id: (*id).to_string(),
                    kind: kind.clone(),
                    ring: Arc::new(PcmRing::new(1024)),
                })
                .collect(),
            channels,
            ..MixerPlan::default()
        }
    }

    #[test]
    fn pcm_ring_is_bounded_and_reports_overruns_underruns() {
        let ring = PcmRing::new(4);
        assert_eq!(ring.push_slice(&[1.0, 2.0, 3.0]), 3);
        assert_eq!(ring.push_slice(&[4.0, 5.0]), 1);
        assert_eq!(ring.used(), 4);
        assert!(ring.overruns() > 0);
        let mut out = [0.0; 6];
        let got = ring.pop_slice(&mut out);
        assert_eq!(got, 4);
        assert_eq!(&out[..4], &[1.0, 2.0, 3.0, 4.0]);
        assert!(ring.underruns() > 0);
        assert_eq!(ring.used(), 0);
        // Wrap-around works without allocation.
        assert_eq!(ring.push_slice(&[7.0, 8.0]), 2);
        let mut small = [0.0; 2];
        assert_eq!(ring.pop_slice(&mut small), 2);
        assert_eq!(small, [7.0, 8.0]);
    }

    #[test]
    fn mixer_applies_gain_mute_modes_and_prevents_clipping() {
        let meters = Arc::new(AudioMeterState::new());
        let mut mixer = ProgrammeAudioMixer::new(AudioFormat::default(), 8, meters.clone());
        let mic_kind = MixerSourceKind::CaptureDevice {
            device_id: "mic".into(),
        };
        let scene_kind = MixerSourceKind::Media {
            source_key: "media:a".into(),
        };
        let mut plan = plan_for(
            &[("mic", mic_kind), ("media:a", scene_kind)],
            vec![
                MixerChannel {
                    key: "input:microphone".into(),
                    label: "Microphone".into(),
                    kind: AudioChannelKind::AudioInput,
                    bus: MixerBus::Microphone,
                    source_index: 0,
                    gain: 1.0,
                    muted: false,
                    on_air: true,
                },
                MixerChannel {
                    key: "media:scene:a".into(),
                    label: "Media".into(),
                    kind: AudioChannelKind::Media,
                    bus: MixerBus::Scene,
                    source_index: 1,
                    gain: 1.0,
                    muted: false,
                    on_air: true,
                },
            ],
            AudioSourceSetting::Mix,
        );
        mixer.configure(&plan);
        for _ in 0..8 {
            plan.sources[0].ring.push_sample(0.25);
            plan.sources[1].ring.push_sample(0.75);
        }
        // Source rings are interleaved stereo; push full 8-frame blocks.
        for _ in 0..4 {
            plan.sources[0].ring.push_sample(0.1);
            plan.sources[0].ring.push_sample(0.1);
            plan.sources[1].ring.push_sample(0.2);
            plan.sources[1].ring.push_sample(0.2);
        }
        // Note: rings already had single samples; refill cleanly for deterministic test.
        plan.sources[0].ring.clear();
        plan.sources[1].ring.clear();
        let mut mic = vec![0.0; 16];
        let mut scene = vec![0.0; 16];
        for i in 0..8 {
            mic[i * 2] = 0.8;
            mic[i * 2 + 1] = 0.8;
            scene[i * 2] = 0.8;
            scene[i * 2 + 1] = 0.8;
        }
        plan.sources[0].ring.push_slice(&mic);
        plan.sources[1].ring.push_slice(&scene);
        plan.mic_gain = 1.0;
        plan.scene_gain = 1.0;
        let out = mixer.process_block(&plan);
        assert!(
            (out.programme_peak.0 - 1.0).abs() < 0.01,
            "mixed sum is limited: {:?}",
            out.programme_peak
        );
        assert!(out.programme_peak.0 <= 1.0);
        assert!(out.microphone_peak.0 > 0.7);
        assert!(out.scene_peak.0 > 0.7);
        let snapshot = meters.snapshot(2);
        assert!(snapshot.programme_rms > 0.0);
        assert!(snapshot.peak_db <= 0.0);

        // Mute and mode switch: Device omits the scene channel; Silent is zero.
        plan.mode = AudioSourceSetting::Device;
        plan.sources[0].ring.push_slice(&mic);
        plan.sources[1].ring.push_slice(&scene);
        let device = mixer.process_block(&plan);
        assert!((device.programme_peak.0 - 0.8).abs() < 0.01);
        assert!(device.scene_peak.0 == 0.0);
        plan.mic_muted = true;
        plan.sources[0].ring.push_slice(&mic);
        let muted = mixer.process_block(&plan);
        assert_eq!(muted.programme_peak, (0.0, 0.0));
        plan.mode = AudioSourceSetting::Silent;
        plan.mic_muted = false;
        plan.sources[0].ring.push_slice(&mic);
        let silent = mixer.process_block(&plan);
        assert_eq!(silent.programme_peak, (0.0, 0.0));
        plan.mode = AudioSourceSetting::Program;
        plan.mic_gain = 2.0;
        plan.scene_gain = 2.0;
        plan.sources[0].ring.push_slice(&mic);
        plan.sources[1].ring.push_slice(&scene);
        let program = mixer.process_block(&plan);
        assert!(program.programme_peak.0 <= 1.0, "clipping prevented");
        assert!(
            program.microphone_peak.0 == 0.0,
            "programme mode excludes mic"
        );
    }

    #[test]
    fn mixer_applies_delay_to_programme_output() {
        let meters = Arc::new(AudioMeterState::new());
        let mut mixer = ProgrammeAudioMixer::new(AudioFormat::default(), 8, meters);
        let mut plan = plan_for(
            &[("s", MixerSourceKind::Synthetic)],
            vec![MixerChannel {
                key: "media:x".into(),
                label: "M".into(),
                kind: AudioChannelKind::Media,
                bus: MixerBus::Scene,
                source_index: 0,
                gain: 1.0,
                muted: false,
                on_air: true,
            }],
            AudioSourceSetting::Program,
        );
        mixer.configure(&plan);
        let mut first = vec![0.0; 16];
        first[0] = 0.5;
        first[1] = 0.5;
        plan.sources[0].ring.push_slice(&first);
        let immediate = mixer.process_block(&plan);
        assert!(immediate.programme_peak.0 > 0.4);

        // Reset and run with 10 ms of delay (480 frames = 60 test blocks of 8).
        let meters = Arc::new(AudioMeterState::new());
        let mut delayed = ProgrammeAudioMixer::new(AudioFormat::default(), 8, meters);
        delayed.configure(&plan);
        plan.delay_ms = 10;
        plan.sources[0].ring.clear();
        plan.sources[0].ring.push_slice(&first);
        let first_delayed = delayed.process_block(&plan);
        assert_eq!(
            first_delayed.programme_peak.0, 0.0,
            "initial samples are delayed"
        );
        let mut nonzero = false;
        for _ in 0..80 {
            plan.sources[0].ring.push_slice(&vec![0.0; 16]);
            if delayed.process_block(&plan).programme_peak.0 > 0.0 {
                nonzero = true;
                break;
            }
        }
        assert!(nonzero, "delayed audio emerges after the configured offset");
    }

    #[test]
    fn soft_limiter_bounds_extreme_values() {
        for value in [0.0, 0.95, 1.0, 2.0, 100.0, -100.0] {
            let limited = soft_limit(value);
            assert!(limited.abs() <= 1.0);
            assert!(limited.is_finite());
        }
    }
}
