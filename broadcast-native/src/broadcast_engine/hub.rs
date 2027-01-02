//! Shared Programme media input for the Phase 4 broadcast engine.
//!
//! The Phase 2 compositor remains the only Programme video producer and the
//! Phase 3 audio engine remains the only Programme audio producer. They publish
//! into this hub; Phase 4 encoders/recorders are downstream consumers and never
//! feed back into scene rendering or audio mixing.

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use crate::media::mixer::PcmRing;

/// Shared Programme audio sink. The Phase 3 mixer writes post-limiter/delay
/// 48 kHz stereo float samples only while broadcast consumers are attached.
pub struct ProgrammeAudioSink {
    ring: Arc<PcmRing>,
    active: AtomicBool,
    blocks_pushed: AtomicU64,
    overruns: AtomicU64,
}

impl std::fmt::Debug for ProgrammeAudioSink {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ProgrammeAudioSink")
            .field("active", &self.active.load(Ordering::Relaxed))
            .field("used", &self.ring.used())
            .field("overruns", &self.ring.overruns())
            .finish()
    }
}

impl ProgrammeAudioSink {
    pub fn new() -> Self {
        Self {
            // 3 seconds of 48 kHz stereo f32 audio: comfortably covers encoder
            // startup while remaining strictly bounded.
            ring: Arc::new(PcmRing::with_duration(48_000, 2, 3_000)),
            active: AtomicBool::new(false),
            blocks_pushed: AtomicU64::new(0),
            overruns: AtomicU64::new(0),
        }
    }

    pub fn ring(&self) -> Arc<PcmRing> {
        self.ring.clone()
    }

    pub fn is_active(&self) -> bool {
        self.active.load(Ordering::Acquire)
    }

    pub fn set_active(&self, active: bool) {
        if active {
            self.ring.clear();
        }
        self.active.store(active, Ordering::Release);
        if !active {
            self.ring.clear();
        }
    }

    pub fn push(&self, samples: &[f32]) {
        let before = self.ring.overruns();
        let written = self.ring.push_slice(samples);
        let dropped = samples.len().saturating_sub(written) as u64;
        if dropped > 0 || self.ring.overruns() > before {
            self.overruns.fetch_add(dropped.max(1), Ordering::Relaxed);
        }
        self.blocks_pushed.fetch_add(1, Ordering::Relaxed);
    }

    pub fn blocks_pushed(&self) -> u64 {
        self.blocks_pushed.load(Ordering::Relaxed)
    }

    pub fn overruns(&self) -> u64 {
        self.overruns.load(Ordering::Relaxed)
    }

    pub fn clear(&self) {
        self.ring.clear();
    }
}

impl Default for ProgrammeAudioSink {
    fn default() -> Self {
        Self::new()
    }
}

/// One authoritative Programme video frame shared without copying.
#[derive(Clone, Debug)]
pub struct ProgrammeVideoFrame {
    pub width: u32,
    pub height: u32,
    pub rgba: Arc<[u8]>,
    pub timestamp_ms: u64,
    pub sequence: u64,
}

struct VideoState {
    latest: Option<Arc<ProgrammeVideoFrame>>,
    unconsumed: bool,
    published: u64,
    overwritten_sources: u64,
    last_sequence: Option<u64>,
}

/// Thread-safe latest Programme video slot + Programme audio sink.
pub struct ProgrammeInputHub {
    video: Mutex<VideoState>,
    audio: Arc<ProgrammeAudioSink>,
    configured_offset_ms: AtomicU64,
}

impl std::fmt::Debug for ProgrammeInputHub {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ProgrammeInputHub").finish()
    }
}

impl ProgrammeInputHub {
    pub fn new() -> Self {
        Self {
            video: Mutex::new(VideoState {
                latest: None,
                unconsumed: false,
                published: 0,
                overwritten_sources: 0,
                last_sequence: None,
            }),
            audio: Arc::new(ProgrammeAudioSink::new()),
            configured_offset_ms: AtomicU64::new(0),
        }
    }

    pub fn audio_sink(&self) -> Arc<ProgrammeAudioSink> {
        self.audio.clone()
    }

    pub fn set_configured_audio_offset_ms(&self, offset_ms: u32) {
        self.configured_offset_ms
            .store(offset_ms as u64, Ordering::Release);
    }

    pub fn configured_audio_offset_ms(&self) -> f32 {
        self.configured_offset_ms.load(Ordering::Acquire) as f32
    }

    /// Publish the authoritative Programme frame. Storing the shared pixel Arc
    /// is cheap and non-blocking; if an encoder consumes slower than the
    /// compositor, only the latest frame is retained (bounded memory) and the
    /// overwrite is counted for diagnostics.
    pub fn publish_video(&self, frame: ProgrammeVideoFrame) {
        if frame.width == 0
            || frame.height == 0
            || frame.rgba.len() != frame.width as usize * frame.height as usize * 4
        {
            return;
        }
        let mut guard = self
            .video
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if guard.unconsumed {
            guard.overwritten_sources = guard.overwritten_sources.saturating_add(1);
        }
        guard.published = guard.published.saturating_add(1);
        guard.last_sequence = Some(frame.sequence);
        guard.latest = Some(Arc::new(frame));
        guard.unconsumed = true;
    }

    /// Latest Programme video frame (bounded single slot).
    pub fn latest_video(&self) -> Option<Arc<ProgrammeVideoFrame>> {
        let mut guard = self
            .video
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        guard.unconsumed = false;
        guard.latest.clone()
    }

    pub fn latest_video_without_consume(&self) -> Option<Arc<ProgrammeVideoFrame>> {
        self.video
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .latest
            .clone()
    }

    pub fn video_stats(&self) -> (u64, u64, Option<u64>) {
        let guard = self
            .video
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        (
            guard.published,
            guard.overwritten_sources,
            guard.last_sequence,
        )
    }
}

impl Default for ProgrammeInputHub {
    fn default() -> Self {
        Self::new()
    }
}

/// Read a bounded block from a float ring, padding silence when the source has
/// not produced enough samples yet. Returns `(frames, padded, dropped_overruns)`.
pub fn read_audio_block(
    ring: &PcmRing,
    output: &mut [f32],
    channels: usize,
    underruns: &AtomicU64,
) -> usize {
    output.fill(0.0);
    let got = ring.pop_slice(output);
    if got < output.len() {
        underruns.fetch_add((output.len() - got) as u64, Ordering::Relaxed);
    }
    got / channels.max(1)
}
