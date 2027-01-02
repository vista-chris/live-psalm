//! Diagnostics log and runtime telemetry foundation.
//!
//! Mirrors the shape of `StreamStatus` / `BroadcastDiagnosticsSnapshot` from
//! `src/services/streamStatus.ts`: a bounded ring of recent events plus
//! encoder/transport counters. Phase 1 telemetry is **simulated by the mock
//! adapters** and is always flagged with `simulated: true` so the UI and
//! exported reports never present it as measured encoder output.

use std::collections::VecDeque;

use serde::{Deserialize, Serialize};

pub const MAX_DIAGNOSTIC_ENTRIES: usize = 200;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum DiagnosticSeverity {
    Info,
    Success,
    Warning,
    Error,
}

impl DiagnosticSeverity {
    pub fn label(self) -> &'static str {
        match self {
            Self::Info => "Info",
            Self::Success => "Success",
            Self::Warning => "Warning",
            Self::Error => "Error",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DiagnosticEntry {
    pub seq: u64,
    pub timestamp_ms: u64,
    pub severity: DiagnosticSeverity,
    pub category: String,
    pub message: String,
}

#[derive(Clone, Debug, Default)]
pub struct Diagnostics {
    entries: VecDeque<DiagnosticEntry>,
    next_seq: u64,
    max_entries: usize,
}

impl Diagnostics {
    pub fn new() -> Self {
        Self {
            entries: VecDeque::new(),
            next_seq: 1,
            max_entries: MAX_DIAGNOSTIC_ENTRIES,
        }
    }

    pub fn with_capacity(max_entries: usize) -> Self {
        Self {
            entries: VecDeque::new(),
            next_seq: 1,
            max_entries: max_entries.max(1),
        }
    }

    pub fn record(
        &mut self,
        severity: DiagnosticSeverity,
        category: impl Into<String>,
        message: impl Into<String>,
        now_ms: u64,
    ) -> u64 {
        let seq = self.next_seq;
        self.next_seq += 1;
        self.entries.push_back(DiagnosticEntry {
            seq,
            timestamp_ms: now_ms,
            severity,
            category: category.into(),
            message: message.into(),
        });
        while self.entries.len() > self.max_entries {
            self.entries.pop_front();
        }
        seq
    }

    pub fn info(&mut self, category: &str, message: impl Into<String>, now_ms: u64) {
        self.record(DiagnosticSeverity::Info, category, message, now_ms);
    }

    pub fn success(&mut self, category: &str, message: impl Into<String>, now_ms: u64) {
        self.record(DiagnosticSeverity::Success, category, message, now_ms);
    }

    pub fn warning(&mut self, category: &str, message: impl Into<String>, now_ms: u64) {
        self.record(DiagnosticSeverity::Warning, category, message, now_ms);
    }

    pub fn error(&mut self, category: &str, message: impl Into<String>, now_ms: u64) {
        self.record(DiagnosticSeverity::Error, category, message, now_ms);
    }

    /// Entries in chronological order (oldest first).
    pub fn entries(&self) -> Vec<DiagnosticEntry> {
        self.entries.iter().cloned().collect()
    }

    /// Newest-first list limited to `limit` entries (for UI lists).
    pub fn recent(&self, limit: usize) -> Vec<DiagnosticEntry> {
        self.entries.iter().rev().take(limit).cloned().collect()
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    pub fn clear(&mut self) {
        self.entries.clear();
    }

    pub fn count(&self, severity: DiagnosticSeverity) -> usize {
        self.entries
            .iter()
            .filter(|entry| entry.severity == severity)
            .count()
    }
}

/// Simulated runtime telemetry. A Phase 2 encoder adapter will populate real
/// counters here; `simulated` must then be set to `false`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RuntimeTelemetry {
    /// True whenever the values below come from mock adapters.
    pub simulated: bool,
    pub active: bool,
    pub fps: f32,
    pub target_fps: u32,
    pub bitrate_kbps: u32,
    pub frames_encoded: u64,
    pub dropped_frames: u64,
    pub encoder_queue: u32,
    pub audio_queue: u32,
    pub audio_delay_ms: u32,
    pub audio_restarts: u32,
    pub reconnects: u64,
    pub av_sync_offset_ms: i32,
    pub transport_packets_sent: u64,
    updated_at_ms: u64,
}

impl RuntimeTelemetry {
    pub fn simulated_idle(target_fps: u32, bitrate_kbps: u32, audio_delay_ms: u32) -> Self {
        Self {
            simulated: true,
            active: false,
            fps: 0.0,
            target_fps,
            bitrate_kbps,
            frames_encoded: 0,
            dropped_frames: 0,
            encoder_queue: 0,
            audio_queue: 0,
            audio_delay_ms,
            audio_restarts: 0,
            reconnects: 0,
            av_sync_offset_ms: 0,
            transport_packets_sent: 0,
            updated_at_ms: 0,
        }
    }

    pub fn updated_at_ms(&self) -> u64 {
        self.updated_at_ms
    }

    pub fn set_updated_at_ms(&mut self, value: u64) {
        self.updated_at_ms = value;
    }
}

impl Default for RuntimeTelemetry {
    fn default() -> Self {
        Self::simulated_idle(30, 6000, 0)
    }
}

/// Everything the diagnostics screen and bug reports need in one snapshot.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DiagnosticsSnapshot {
    pub generated_at_ms: u64,
    pub session_phase: String,
    pub session_destination: Option<String>,
    pub backend_name: String,
    pub backend_produces_pixels: bool,
    /// Measured compositor render timing, FPS, warnings and source lifecycle.
    pub compositor: crate::compositor::CompositorDiagnostics,
    /// Programme output queue depth, drops and pressure.
    pub programme_queue: crate::frame_output::FrameQueueStats,
    /// True while a Preview-only transition preview is active.
    pub preview_transition_active: bool,
    pub transport_name: String,
    pub transport_is_mock: bool,
    pub active_scene_id: String,
    pub preview_scene_id: String,
    pub active_source_keys: Vec<String>,
    pub active_scene_ids: Vec<String>,
    pub scene_count: usize,
    pub audio_input: Option<String>,
    pub telemetry: RuntimeTelemetry,
    /// Newest first.
    pub entries: Vec<DiagnosticEntry>,
    pub output_settings: crate::config::OutputSettings,
    pub recording_status: String,
    pub adapters_note: String,
    /// Native audio/video engine state, meters, source diagnostics and sync.
    pub media: crate::media::MediaDiagnostics,
    /// Native encoding/streaming/recording engine snapshot and metrics.
    pub broadcast: crate::broadcast_engine::BroadcastSnapshot,
    /// Phase 5 network server, display clients, tokens metadata and NDI state.
    pub network: crate::network::NetworkSnapshot,
}
