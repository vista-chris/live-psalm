//! Phase 4 native encoding, streaming and recording engine.
//!
//! The Phase 2 Programme compositor and Phase 3 Programme audio engine produce
//! authoritative media into [`ProgrammeInputHub`]. This module consumes those
//! outputs through supervised FFmpeg encode/mux processes:
//! * shared FLV encoder profiles per distinct encoding configuration;
//! * independent bounded per-destination RTMP/RTMPS muxer processes;
//! * independent local MP4/MKV/FLV recording muxer using the same encoded
//!   stream when compatible or a dedicated profile when recording quality /
//!   adaptive bitrate requires it;
//! * explicit session lifecycle, retry/backoff with jitter, auth failure
//!   classification, secret redaction, bounded queues and real metrics.

pub mod encoder;
pub mod flv;
pub mod hub;
pub mod model;
pub mod supervisor;

pub use encoder::{AudioDistributor, SharedEncoder, detect_capabilities};
pub use hub::{ProgrammeAudioSink, ProgrammeInputHub, ProgrammeVideoFrame, read_audio_block};
pub use model::{
    AdaptiveBitrateController, AdaptiveBitrateSample, AdaptiveDecision, BroadcastDestinationStatus,
    BroadcastEngineConfig, BroadcastRecordingSnapshot, BroadcastRecordingStatus,
    BroadcastSessionPhase, BroadcastSnapshot, BroadcastStats, BroadcastSyncSnapshot, ConsumerOwner,
    DestinationPipelineSnapshot, EncoderCapabilities, EncoderCapability, EncoderMetricsSnapshot,
    EncoderProfile, RetryPolicy,
};

use std::collections::{HashMap, HashSet, VecDeque};
use std::process::Command;
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use crate::broadcast_engine::encoder::ControllerMessage;
use crate::broadcast_engine::supervisor::{MuxerHandle, redact_secret};
use crate::config::{Destination, OutputSettings, RecordingFormat, StreamProtocol};
use crate::scene::model::now_millis;

#[derive(Debug)]
enum RuntimeCommand {
    StartStreaming {
        destinations: Vec<Destination>,
        settings: OutputSettings,
        now_ms: u64,
    },
    StopStreaming {
        now_ms: u64,
    },
    StartRecording {
        settings: OutputSettings,
        path: String,
        now_ms: u64,
    },
    StopRecording {
        now_ms: u64,
    },
    Shutdown,
}

struct RuntimeHandle {
    command_tx: Sender<RuntimeCommand>,
    thread: Option<JoinHandle<()>>,
}

/// Public Phase 4 broadcast engine. Owns a background controller thread that
/// supervises FFmpeg encoder/mux processes; all methods are non-blocking and
/// state is observed via [`BroadcastEngine::snapshot`].
pub struct BroadcastEngine {
    hub: Arc<ProgrammeInputHub>,
    config: BroadcastEngineConfig,
    snapshot: Arc<Mutex<BroadcastSnapshot>>,
    runtime: Option<RuntimeHandle>,
}

impl std::fmt::Debug for BroadcastEngine {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("BroadcastEngine")
            .field("running", &self.runtime.is_some())
            .field("snapshot", &self.snapshot.lock().map(|s| s.phase))
            .finish()
    }
}

impl BroadcastEngine {
    pub fn new(hub: Arc<ProgrammeInputHub>) -> Self {
        Self::with_config(hub, BroadcastEngineConfig::default())
    }

    pub fn with_config(hub: Arc<ProgrammeInputHub>, config: BroadcastEngineConfig) -> Self {
        Self {
            hub,
            config,
            snapshot: Arc::new(Mutex::new(BroadcastSnapshot::default())),
            runtime: None,
        }
    }

    pub fn snapshot(&self) -> BroadcastSnapshot {
        self.snapshot
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clone()
    }

    /// Update the controller configuration before its runtime thread starts.
    pub fn set_config(&mut self, config: BroadcastEngineConfig) -> Result<(), String> {
        if self.runtime.is_some() {
            return Err(
                "Broadcast engine is already running; stop it before changing configuration."
                    .into(),
            );
        }
        self.config = config;
        Ok(())
    }

    fn ensure_runtime(&mut self) -> &RuntimeHandle {
        if self.runtime.is_none() {
            let (command_tx, command_rx) = mpsc::channel();
            let (event_tx, event_rx) = mpsc::channel();
            let snapshot = self.snapshot.clone();
            let hub = self.hub.clone();
            let config = self.config.clone();
            let thread = thread::Builder::new()
                .name("broadcast-controller".into())
                .spawn(move || {
                    controller_loop(hub, config, snapshot, command_rx, event_tx, event_rx);
                })
                .ok();
            self.runtime = Some(RuntimeHandle { command_tx, thread });
        }
        self.runtime.as_ref().expect("runtime exists")
    }

    pub fn start_streaming(
        &mut self,
        destinations: Vec<Destination>,
        settings: OutputSettings,
        now_ms: u64,
    ) -> Result<(), String> {
        if destinations.is_empty() {
            return Err("Enable at least one streaming destination first.".into());
        }
        for destination in &destinations {
            destination.validate().map_err(|error| error.to_string())?;
            match destination.protocol {
                StreamProtocol::Rtmp | StreamProtocol::Rtmps => {}
                StreamProtocol::Srt => {
                    return Err(format!(
                        "Destination '{}' uses SRT, which is not implemented in Phase 4.",
                        destination.name
                    ));
                }
            }
        }
        let snapshot = self.snapshot();
        if snapshot.streaming_active() {
            return Err("Streaming is already active.".into());
        }
        let runtime = self.ensure_runtime();
        runtime
            .command_tx
            .send(RuntimeCommand::StartStreaming {
                destinations,
                settings,
                now_ms,
            })
            .map_err(|_| "Broadcast controller is not running.".to_string())
    }

    pub fn stop_streaming(&mut self, now_ms: u64) -> Result<(), String> {
        if self.runtime.is_none() {
            return Ok(());
        }
        self.ensure_runtime()
            .command_tx
            .send(RuntimeCommand::StopStreaming { now_ms })
            .map_err(|_| "Broadcast controller is not running.".to_string())
    }

    pub fn start_recording(
        &mut self,
        settings: OutputSettings,
        path: String,
        now_ms: u64,
    ) -> Result<(), String> {
        settings.validate().map_err(|error| error.to_string())?;
        if path.trim().is_empty() {
            return Err("Recording path is empty.".into());
        }
        if self.snapshot().recording_active() {
            return Err("A recording is already active.".into());
        }
        let runtime = self.ensure_runtime();
        runtime
            .command_tx
            .send(RuntimeCommand::StartRecording {
                settings,
                path,
                now_ms,
            })
            .map_err(|_| "Broadcast controller is not running.".to_string())
    }

    pub fn stop_recording(&mut self, now_ms: u64) -> Result<(), String> {
        if self.runtime.is_none() {
            return Ok(());
        }
        self.ensure_runtime()
            .command_tx
            .send(RuntimeCommand::StopRecording { now_ms })
            .map_err(|_| "Broadcast controller is not running.".to_string())
    }

    pub fn shutdown(&mut self) {
        if let Some(mut runtime) = self.runtime.take() {
            let _ = runtime.command_tx.send(RuntimeCommand::Shutdown);
            if let Some(thread) = runtime.thread.take() {
                let _ = thread.join();
            }
        }
    }
}

impl Drop for BroadcastEngine {
    fn drop(&mut self) {
        self.shutdown();
    }
}

impl BroadcastSnapshot {
    pub fn streaming_active(&self) -> bool {
        self.any_destination_active()
    }
}

struct ProfileRuntime {
    base_key: EncoderProfile,
    current_profile: EncoderProfile,
    encoder: SharedEncoder,
    adaptive: Option<AdaptiveBitrateController>,
    audio_subscriber_id: u64,
    audio_ring: Arc<crate::media::mixer::PcmRing>,
    adaptive_steps: u32,
    last_adaptive_reason: Option<String>,
    last_adaptive_check: Instant,
    adaptive_started: Instant,
    last_dropped_tags: u64,
}

struct DestinationRuntime {
    destination: Destination,
    base_profile: EncoderProfile,
    status: BroadcastDestinationStatus,
    error: Option<String>,
    attempts: u32,
    next_retry_at: Option<Instant>,
    connected_at: Option<Instant>,
    started_at: Option<Instant>,
    handle: Option<MuxerHandle>,
    fanout_id: Option<u64>,
    consumer_id: Option<u64>,
    queue: Option<Arc<supervisor::ConsumerQueueStats>>,
    dropped_seen: u64,
    reconnects: u64,
    last_bytes: u64,
    last_throughput_sample: Instant,
    throughput_kbps: f32,
    actual_bitrate_kbps: f32,
    progress_frames: u64,
    fps: f32,
    bytes_sent: u64,
    auth_failed: bool,
    stopping: bool,
    streaming_since: Option<Instant>,
}

struct RecordingRuntime {
    settings: OutputSettings,
    path: String,
    base_profile: EncoderProfile,
    status: BroadcastRecordingStatus,
    error: Option<String>,
    started_at_ms: Option<u64>,
    ended_at_ms: Option<u64>,
    started_instant: Option<Instant>,
    handle: Option<MuxerHandle>,
    fanout_id: Option<u64>,
    consumer_id: Option<u64>,
    queue: Option<Arc<supervisor::ConsumerQueueStats>>,
    finalized_valid: Option<bool>,
    bytes_written: u64,
    last_bytes: u64,
    last_sample: Instant,
    throughput_kbps: f32,
    progress_frames: u64,
    duration_ms: u64,
    file_size_bytes: u64,
    stopping: bool,
}

struct ControllerState {
    hub: Arc<ProgrammeInputHub>,
    config: BroadcastEngineConfig,
    capabilities: Option<EncoderCapabilities>,
    distributor: Option<AudioDistributor>,
    profiles: HashMap<EncoderProfile, ProfileRuntime>,
    destinations: HashMap<String, DestinationRuntime>,
    recording: Option<RecordingRuntime>,
    streaming_active: bool,
    session_id: Option<String>,
    started_at_ms: Option<u64>,
    ended_at_ms: Option<u64>,
    phase: BroadcastSessionPhase,
    errors: VecDeque<String>,
    recovery_attempts: u64,
    encoder_restarts: u32,
    adaptive_steps_total: u32,
    next_consumer_id: u64,
    snapshot: Arc<Mutex<BroadcastSnapshot>>,
    last_published: BroadcastSnapshot,
    dirty: bool,
}

impl ControllerState {
    fn new(
        hub: Arc<ProgrammeInputHub>,
        config: BroadcastEngineConfig,
        snapshot: Arc<Mutex<BroadcastSnapshot>>,
    ) -> Self {
        Self {
            hub,
            config,
            capabilities: None,
            distributor: None,
            profiles: HashMap::new(),
            destinations: HashMap::new(),
            recording: None,
            streaming_active: false,
            session_id: None,
            started_at_ms: None,
            ended_at_ms: None,
            phase: BroadcastSessionPhase::Idle,
            errors: VecDeque::new(),
            recovery_attempts: 0,
            encoder_restarts: 0,
            adaptive_steps_total: 0,
            next_consumer_id: 1,
            snapshot,
            last_published: BroadcastSnapshot::default(),
            dirty: false,
        }
    }

    fn record_error(&mut self, message: impl Into<String>) {
        let message = message.into();
        if !message.trim().is_empty() {
            self.errors.push_back(message);
            while self.errors.len() > 32 {
                self.errors.pop_front();
            }
            self.dirty = true;
        }
    }

    fn ensure_capabilities(&mut self, now_ms: u64) -> Result<EncoderCapabilities, String> {
        if let Some(capabilities) = &self.capabilities {
            if capabilities.error.is_none() {
                return Ok(capabilities.clone());
            }
        }
        let capabilities = detect_capabilities(&self.config.ffmpeg_path, now_ms);
        if let Some(error) = &capabilities.error {
            self.record_error(error.clone());
        }
        self.capabilities = Some(capabilities.clone());
        self.dirty = true;
        let usable = capabilities
            .video_encoders
            .iter()
            .any(|capability| capability.available);
        if !usable {
            return Err(capabilities
                .error
                .clone()
                .unwrap_or_else(|| "No usable H.264 encoder found in FFmpeg.".into()));
        }
        Ok(capabilities)
    }

    fn allocate_consumer_id(&mut self) -> u64 {
        let id = self.next_consumer_id;
        self.next_consumer_id = self.next_consumer_id.wrapping_add(1);
        id
    }

    fn publish(&mut self, force: bool) {
        let candidate = self.build_snapshot();
        if !force && candidate == self.last_published {
            return;
        }
        let next_revision = self.last_published.revision.wrapping_add(1);
        let mut published = candidate;
        published.revision = next_revision;
        self.last_published = published.clone();
        if let Ok(mut guard) = self.snapshot.lock() {
            *guard = published;
        }
        self.dirty = false;
    }

    fn build_snapshot(&self) -> BroadcastSnapshot {
        let mut encoders: Vec<EncoderMetricsSnapshot> = self
            .profiles
            .values()
            .map(|runtime| {
                let mut snapshot = runtime.encoder.metrics_arc().snapshot();
                snapshot.current_video_bitrate_kbps = runtime.current_profile.video_bitrate_kbps;
                snapshot.target_video_bitrate_kbps = runtime.base_key.video_bitrate_kbps;
                snapshot.adaptive_bitrate_enabled = runtime.base_key.adaptive_bitrate;
                snapshot.adaptive_bitrate_steps = runtime.adaptive_steps;
                snapshot.last_adaptive_reason = runtime.last_adaptive_reason.clone();
                snapshot.restart_count = self.encoder_restarts;
                snapshot.consumers = runtime.encoder.fanout.consumer_count();
                snapshot
            })
            .collect();
        encoders.sort_by(|a, b| a.profile_key.cmp(&b.profile_key));

        let mut destinations: Vec<DestinationPipelineSnapshot> = self
            .destinations
            .values()
            .map(|runtime| self.destination_snapshot(runtime))
            .collect();
        destinations.sort_by(|a, b| a.name.cmp(&b.name).then_with(|| a.id.cmp(&b.id)));

        let now = Instant::now();
        let (_hub_published, source_overwritten, _) = self.hub.video_stats();
        let mut max_lag = 0.0f32;
        let mut max_latency = 0.0f32;
        let mut audio_underruns = 0u64;
        let mut restart_total = 0u32;
        for runtime in self.profiles.values() {
            let metrics = runtime.encoder.metrics_arc().snapshot();
            max_lag = max_lag.max(metrics.feeder_lag_ms);
            max_latency = max_latency.max(metrics.max_encoding_latency_ms);
            audio_underruns = audio_underruns.saturating_add(metrics.audio_underruns);
            restart_total = restart_total.saturating_add(metrics.restart_count);
        }
        let mut last_video_ts: Option<u64> = None;
        let mut last_audio_ts: Option<u64> = None;
        if let Some(runtime) = self.profiles.values().next() {
            let metrics = runtime.encoder.metrics_arc().snapshot();
            last_video_ts = metrics.last_video_timestamp_ms;
            last_audio_ts = metrics.last_audio_timestamp_ms;
        }
        let measured_av_offset_ms = match (last_video_ts, last_audio_ts) {
            (Some(video), Some(audio)) => audio as f32 - video as f32,
            _ => 0.0,
        };
        let sync = BroadcastSyncSnapshot {
            configured_offset_ms: self.hub.configured_audio_offset_ms(),
            measured_av_offset_ms,
            sync_drift_ms: max_lag + measured_av_offset_ms.abs(),
            timestamp_discontinuities: restart_total as u64
                + self
                    .profiles
                    .values()
                    .map(|runtime| {
                        runtime
                            .encoder
                            .metrics_arc()
                            .snapshot()
                            .source_dropped_frames
                    })
                    .sum::<u64>(),
            last_video_timestamp_ms: last_video_ts,
            last_audio_timestamp_ms: last_audio_ts,
            source_overwritten_frames: source_overwritten,
            audio_underruns,
            max_feeder_lag_ms: max_lag,
            max_encoding_latency_ms: max_latency,
        };

        let active_destinations = destinations
            .iter()
            .filter(|dest| dest.status.is_active())
            .count();
        let streaming_destinations = destinations
            .iter()
            .filter(|dest| {
                matches!(
                    dest.status,
                    BroadcastDestinationStatus::Connected | BroadcastDestinationStatus::Streaming
                )
            })
            .count();
        let failed_destinations = destinations
            .iter()
            .filter(|dest| dest.status == BroadcastDestinationStatus::Failed)
            .count();
        let total_output_bytes: u64 = destinations.iter().map(|d| d.bytes_sent).sum::<u64>()
            + self
                .recording
                .as_ref()
                .map(|recording| recording.bytes_written)
                .unwrap_or(0);
        let total_packets = destinations.iter().map(|d| d.packets_sent).sum::<u64>()
            + self
                .recording
                .as_ref()
                .map(|recording| recording.progress_frames)
                .unwrap_or(0);
        let stats = BroadcastStats {
            active_encoder_profiles: self.profiles.len(),
            encoder_restarts: restart_total,
            adaptive_bitrate_steps: self.adaptive_steps_total,
            active_destinations,
            streaming_destinations,
            failed_destinations,
            reconnects: self.destinations.values().map(|d| d.reconnects).sum(),
            total_output_bytes,
            total_packets,
            recording_active: self
                .recording
                .as_ref()
                .is_some_and(|recording| recording.status.is_active()),
            recording_bytes: self
                .recording
                .as_ref()
                .map(|recording| recording.bytes_written)
                .unwrap_or(0),
        };

        let recording = self
            .recording
            .as_ref()
            .map(|runtime| self.recording_snapshot(runtime, now))
            .unwrap_or_else(|| BroadcastRecordingSnapshot {
                format: self.last_published.recording.format,
                ..BroadcastRecordingSnapshot::default()
            });
        let errors: Vec<String> = self.errors.iter().cloned().collect();

        BroadcastSnapshot {
            revision: self.last_published.revision,
            session_id: self.session_id.clone(),
            started_at_ms: self.started_at_ms,
            ended_at_ms: self.ended_at_ms,
            phase: self.phase,
            capabilities: self.capabilities.clone(),
            encoders,
            destinations,
            recording,
            stats,
            sync,
            errors,
            recovery_attempts: self.recovery_attempts,
        }
    }

    fn destination_snapshot(&self, runtime: &DestinationRuntime) -> DestinationPipelineSnapshot {
        let now = Instant::now();
        let progress = runtime
            .handle
            .as_ref()
            .map(|handle| handle.progress())
            .unwrap_or_default();
        let duration_ms = runtime
            .connected_at
            .or(runtime.started_at)
            .map(|start| now.duration_since(start).as_millis() as u64)
            .unwrap_or(0);
        let current_bitrate = self
            .profiles
            .get(&runtime.base_profile)
            .map(|profile| profile.current_profile.video_bitrate_kbps)
            .unwrap_or(runtime.base_profile.video_bitrate_kbps);
        let bytes_sent = runtime
            .handle
            .as_ref()
            .map(|handle| {
                handle
                    .shared
                    .bytes_written
                    .load(std::sync::atomic::Ordering::Relaxed)
            })
            .unwrap_or(runtime.bytes_sent)
            .max(progress.total_size);
        let (queue_depth, queue_capacity, queue_pressure) = runtime
            .queue
            .as_ref()
            .map(|queue| (queue.depth(), queue.capacity_tags as u64, queue.pressure()))
            .unwrap_or((0, 0, 0.0));
        let dropped_packets = runtime
            .queue
            .as_ref()
            .map(|queue| {
                queue
                    .dropped_tags
                    .load(std::sync::atomic::Ordering::Relaxed)
            })
            .unwrap_or(0);
        let next_retry_in_ms = runtime
            .next_retry_at
            .map(|at| at.saturating_duration_since(now).as_millis() as u64);
        DestinationPipelineSnapshot {
            id: runtime.destination.id.clone(),
            name: runtime.destination.name.clone(),
            platform: runtime.destination.platform,
            protocol: runtime.destination.protocol,
            enabled: runtime.destination.enabled,
            status: runtime.status,
            error: runtime.error.clone(),
            profile_key: runtime.base_profile.key_label(),
            current_video_bitrate_kbps: current_bitrate,
            duration_ms,
            actual_bitrate_kbps: runtime.actual_bitrate_kbps.max(progress.bitrate_kbps),
            throughput_kbps: runtime.throughput_kbps,
            reconnects: runtime.reconnects,
            retry_attempt: runtime.attempts,
            packets_sent: progress.frame.max(runtime.progress_frames),
            bytes_sent,
            dropped_packets,
            queue_depth,
            queue_capacity,
            queue_pressure,
            progress_frames: progress.frame.max(runtime.progress_frames),
            fps: if progress.fps > 0.0 {
                progress.fps
            } else {
                runtime.fps
            },
            next_retry_in_ms,
        }
    }

    fn recording_snapshot(
        &self,
        runtime: &RecordingRuntime,
        now: Instant,
    ) -> BroadcastRecordingSnapshot {
        let progress = runtime
            .handle
            .as_ref()
            .map(|handle| handle.progress())
            .unwrap_or_default();
        let duration_ms = if matches!(
            runtime.status,
            BroadcastRecordingStatus::Finalized | BroadcastRecordingStatus::Failed
        ) {
            runtime.duration_ms
        } else {
            let started = runtime
                .started_instant
                .map(|start| now.duration_since(start).as_millis() as u64)
                .unwrap_or(0);
            started.max(progress.out_time_us / 1000)
        };
        let bytes_written = runtime
            .handle
            .as_ref()
            .map(|handle| {
                handle
                    .shared
                    .bytes_written
                    .load(std::sync::atomic::Ordering::Relaxed)
            })
            .unwrap_or(runtime.bytes_written)
            .max(progress.total_size);
        BroadcastRecordingSnapshot {
            status: runtime.status,
            path: Some(runtime.path.clone()),
            format: runtime.settings.recording_format,
            quality: runtime.settings.recording_quality,
            profile_key: runtime.base_profile.key_label(),
            started_at_ms: runtime.started_at_ms,
            ended_at_ms: runtime.ended_at_ms,
            duration_ms,
            file_size_bytes: runtime.file_size_bytes.max(bytes_written),
            bytes_written,
            write_throughput_kbps: runtime.throughput_kbps,
            progress_frames: progress.frame.max(runtime.progress_frames),
            finalized_valid: runtime.finalized_valid,
            error: runtime.error.clone(),
        }
    }
}

fn controller_loop(
    hub: Arc<ProgrammeInputHub>,
    config: BroadcastEngineConfig,
    snapshot: Arc<Mutex<BroadcastSnapshot>>,
    command_rx: Receiver<RuntimeCommand>,
    event_tx: Sender<ControllerMessage>,
    event_rx: Receiver<ControllerMessage>,
) {
    let mut state = ControllerState::new(hub, config, snapshot);
    let now = now_millis();
    let _ = state.ensure_capabilities(now);
    state.publish(true);

    let mut shutdown = false;
    loop {
        if shutdown {
            break;
        }
        while let Ok(command) = command_rx.try_recv() {
            if matches!(command, RuntimeCommand::Shutdown) {
                shutdown = true;
                break;
            }
            handle_command(&mut state, command, &event_tx);
        }
        if shutdown {
            break;
        }
        while let Ok(event) = event_rx.try_recv() {
            handle_event(&mut state, event, &event_tx);
        }
        poll_runtime(&mut state, &event_tx);
        state.publish(state.dirty);
        match command_rx.recv_timeout(Duration::from_millis(25)) {
            Ok(RuntimeCommand::Shutdown) => {
                shutdown = true;
            }
            Ok(command) => handle_command(&mut state, command, &event_tx),
            Err(mpsc::RecvTimeoutError::Timeout) => {}
            Err(mpsc::RecvTimeoutError::Disconnected) => break,
        }
    }
    shutdown_runtime(&mut state);
    state.publish(true);
}

fn handle_command(
    state: &mut ControllerState,
    command: RuntimeCommand,
    event_tx: &Sender<ControllerMessage>,
) {
    match command {
        RuntimeCommand::StartStreaming {
            destinations,
            settings,
            now_ms,
        } => start_streaming(state, destinations, settings, now_ms, event_tx),
        RuntimeCommand::StopStreaming { now_ms } => stop_streaming(state, now_ms),
        RuntimeCommand::StartRecording {
            settings,
            path,
            now_ms,
        } => start_recording(state, settings, path, now_ms, event_tx),
        RuntimeCommand::StopRecording { now_ms } => stop_recording(state, now_ms),
        RuntimeCommand::Shutdown => {}
    }
}

fn ensure_session_started(state: &mut ControllerState, now_ms: u64) {
    if state.session_id.is_none() {
        let suffix = state.next_consumer_id;
        state.session_id = Some(format!("broadcast-{now_ms}-{suffix}"));
        state.started_at_ms = Some(now_ms);
    }
    state.ended_at_ms = None;
    state.dirty = true;
}

fn ensure_distributor(state: &mut ControllerState) {
    if state.distributor.is_none() {
        state.distributor = Some(AudioDistributor::start(state.hub.audio_sink()));
    }
}

fn ensure_profile(
    state: &mut ControllerState,
    base_profile: EncoderProfile,
    now_ms: u64,
    event_tx: &Sender<ControllerMessage>,
) -> Result<(), String> {
    if state.profiles.contains_key(&base_profile) {
        return Ok(());
    }
    let capabilities = state.ensure_capabilities(now_ms)?;
    ensure_distributor(state);
    let (subscriber_id, audio_ring) = state
        .distributor
        .as_ref()
        .expect("distributor exists")
        .register();
    let encoder = match SharedEncoder::start(
        base_profile.clone(),
        &capabilities,
        state.hub.clone(),
        audio_ring.clone(),
        &state.config,
        event_tx.clone(),
    ) {
        Ok(encoder) => encoder,
        Err(error) => {
            if let Some(distributor) = &state.distributor {
                distributor.unregister(subscriber_id);
            }
            cleanup_distributor(state);
            state.record_error(redact_error(&base_profile, &error));
            return Err(error);
        }
    };
    let mut metrics = encoder.metrics_arc().snapshot();
    metrics.restart_count = state.encoder_restarts;
    if let Ok(mut guard) = encoder.metrics_arc().snapshot.lock() {
        *guard = metrics;
    }
    let adaptive = base_profile.adaptive_bitrate.then(|| {
        AdaptiveBitrateController::new(
            base_profile.video_bitrate_kbps,
            state.config.adaptive.clone(),
        )
    });
    state.profiles.insert(
        base_profile.clone(),
        ProfileRuntime {
            base_key: base_profile.clone(),
            current_profile: base_profile.clone(),
            encoder,
            adaptive,
            audio_subscriber_id: subscriber_id,
            audio_ring,
            adaptive_steps: 0,
            last_adaptive_reason: None,
            last_adaptive_check: Instant::now(),
            adaptive_started: Instant::now(),
            last_dropped_tags: 0,
        },
    );
    if let Some(fallback) = state
        .profiles
        .get(&base_profile)
        .and_then(|runtime| runtime.encoder.fallback_note.clone())
    {
        state.record_error(fallback);
    }
    state.dirty = true;
    Ok(())
}

fn cleanup_distributor(state: &mut ControllerState) {
    if state.profiles.is_empty() {
        if let Some(mut distributor) = state.distributor.take() {
            distributor.stop();
        }
    }
}

fn start_streaming(
    state: &mut ControllerState,
    destinations: Vec<Destination>,
    settings: OutputSettings,
    now_ms: u64,
    event_tx: &Sender<ControllerMessage>,
) {
    if state.streaming_active {
        state.record_error("Streaming start ignored: streaming is already active.");
        return;
    }
    let enabled: Vec<Destination> = destinations
        .into_iter()
        .filter(|destination| destination.enabled)
        .collect();
    state.destinations.clear();
    if enabled.is_empty() {
        state.record_error("No enabled streaming destinations.");
        state.phase = BroadcastSessionPhase::Failed;
        state.dirty = true;
        return;
    }
    ensure_session_started(state, now_ms);
    state.streaming_active = true;
    state.phase = BroadcastSessionPhase::Starting;
    state.dirty = true;
    state.publish(true);
    let _ = state.ensure_capabilities(now_ms);
    let fallback_profile = EncoderProfile::from_settings(&settings).unwrap_or(EncoderProfile {
        width: 1920,
        height: 1080,
        fps: 30,
        video_bitrate_kbps: 6000,
        audio_bitrate_kbps: 160,
        audio_sample_rate: 48_000,
        audio_channels: 2,
        keyframe_interval_sec: 2,
        encoder: crate::config::EncoderKind::LibX264,
        preset: crate::config::EncoderPreset::Standard,
        adaptive_bitrate: false,
    });
    let mut groups: HashMap<EncoderProfile, Vec<String>> = HashMap::new();
    for destination in enabled {
        let base_profile = match EncoderProfile::for_destination(&settings, &destination.overrides)
        {
            Ok(profile) => profile,
            Err(error) => {
                let id = destination.id.clone();
                state.destinations.insert(
                    id,
                    DestinationRuntime {
                        destination,
                        base_profile: fallback_profile.clone(),
                        status: BroadcastDestinationStatus::Failed,
                        error: Some(error.clone()),
                        attempts: 0,
                        next_retry_at: None,
                        connected_at: None,
                        started_at: None,
                        handle: None,
                        fanout_id: None,
                        consumer_id: None,
                        queue: None,
                        dropped_seen: 0,
                        reconnects: 0,
                        last_bytes: 0,
                        last_throughput_sample: Instant::now(),
                        throughput_kbps: 0.0,
                        actual_bitrate_kbps: 0.0,
                        progress_frames: 0,
                        fps: 0.0,
                        bytes_sent: 0,
                        auth_failed: false,
                        stopping: false,
                        streaming_since: None,
                    },
                );
                state.record_error(error);
                continue;
            }
        };
        groups
            .entry(base_profile.clone())
            .or_default()
            .push(destination.id.clone());
        state.destinations.insert(
            destination.id.clone(),
            DestinationRuntime {
                destination,
                base_profile,
                status: BroadcastDestinationStatus::Connecting,
                error: None,
                attempts: 0,
                next_retry_at: None,
                connected_at: None,
                started_at: None,
                handle: None,
                fanout_id: None,
                consumer_id: None,
                queue: None,
                dropped_seen: 0,
                reconnects: 0,
                last_bytes: 0,
                last_throughput_sample: Instant::now(),
                throughput_kbps: 0.0,
                actual_bitrate_kbps: 0.0,
                progress_frames: 0,
                fps: 0.0,
                bytes_sent: 0,
                auth_failed: false,
                stopping: false,
                streaming_since: None,
            },
        );
    }
    for (profile, destination_ids) in groups {
        match ensure_profile(state, profile.clone(), now_ms, event_tx) {
            Ok(()) => {
                for destination_id in destination_ids {
                    if let Err(error) =
                        spawn_destination_consumer(state, &destination_id, event_tx, now_ms)
                    {
                        if let Some(runtime) = state.destinations.get_mut(&destination_id) {
                            runtime.status = BroadcastDestinationStatus::Failed;
                            runtime.error =
                                Some(redact_destination_error(&runtime.destination, &error));
                        }
                        state.record_error(error);
                    }
                }
            }
            Err(error) => {
                for destination_id in destination_ids {
                    if let Some(runtime) = state.destinations.get_mut(&destination_id) {
                        runtime.status = BroadcastDestinationStatus::Failed;
                        runtime.error = Some(redact_destination_error(
                            &runtime.destination,
                            &format!("Encoder startup failed: {error}"),
                        ));
                    }
                }
            }
        }
    }
    update_phase(state);
    state.dirty = true;
}

fn spawn_destination_consumer(
    state: &mut ControllerState,
    destination_id: &str,
    event_tx: &Sender<ControllerMessage>,
    now_ms: u64,
) -> Result<(), String> {
    let (base_profile, destination) = {
        let runtime = state
            .destinations
            .get(destination_id)
            .ok_or_else(|| "Destination is no longer configured.".to_string())?;
        (runtime.base_profile.clone(), runtime.destination.clone())
    };
    if destination.protocol == StreamProtocol::Srt {
        return Err("SRT streaming is not implemented in Phase 4.".into());
    }
    let registration = {
        let profile = state
            .profiles
            .get(&base_profile)
            .ok_or_else(|| "Encoder profile is not running.".to_string())?;
        profile
            .encoder
            .fanout
            .register_consumer(
                ConsumerOwner::Destination(destination.id.clone()),
                state.config.consumer_queue_tags,
            )
            .map_err(|error| redact_destination_error(&destination, &error))?
    };
    let command = build_destination_command(&state.config.ffmpeg_path, &destination)?;
    let consumer_id = state.allocate_consumer_id();
    let owner = ConsumerOwner::Destination(destination.id.clone());
    let events = event_tx.clone();
    let secret = destination.stream_key.clone();
    let queue = registration.queue.clone();
    let fanout_id = registration.id;
    let _stop = registration.stop.clone();
    let handle = match MuxerHandle::spawn(
        command,
        registration.bootstrap.wire_chunks(),
        registration.receiver,
        registration.queue.clone(),
        Some(secret),
        move |exit| {
            let _ = events.send(ControllerMessage::ConsumerExited {
                id: consumer_id,
                owner,
                exit,
            });
        },
    ) {
        Ok(handle) => handle,
        Err(error) => {
            if let Some(profile) = state.profiles.get(&base_profile) {
                profile.encoder.fanout.unregister_consumer(fanout_id);
            }
            return Err(error);
        }
    };
    let runtime = state
        .destinations
        .get_mut(destination_id)
        .ok_or_else(|| "Destination disappeared during startup.".to_string())?;
    runtime.handle = Some(handle);
    runtime.fanout_id = Some(fanout_id);
    runtime.consumer_id = Some(consumer_id);
    runtime.queue = Some(queue);
    runtime.status = BroadcastDestinationStatus::Connecting;
    runtime.connected_at = None;
    runtime.streaming_since = None;
    runtime.started_at = Some(Instant::now());
    runtime.error = None;
    runtime.stopping = false;
    runtime.last_throughput_sample = Instant::now();
    runtime.last_bytes = 0;
    let _ = now_ms;
    state.dirty = true;
    Ok(())
}

fn build_destination_command(
    ffmpeg_path: &str,
    destination: &Destination,
) -> Result<Command, String> {
    let endpoint = destination.endpoint();
    let mut command = Command::new(ffmpeg_path);
    command.args([
        "-hide_banner",
        "-loglevel",
        "warning",
        "-nostdin",
        "-f",
        "flv",
        "-i",
        "pipe:0",
        "-map",
        "0:v:0",
        "-map",
        "0:a:0?",
        "-c",
        "copy",
        "-f",
        "flv",
        "-progress",
        "pipe:1",
        "-stats_period",
        "0.25",
        "-nostats",
    ]);
    if destination.protocol == StreamProtocol::Rtmps {
        command.args([
            "-tls_verify",
            if destination.tls_verify { "1" } else { "0" },
        ]);
    }
    command.arg(endpoint);
    command
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped());
    Ok(command)
}

fn build_recording_command(ffmpeg_path: &str, settings: &OutputSettings, path: &str) -> Command {
    let mut command = Command::new(ffmpeg_path);
    command.args([
        "-hide_banner",
        "-loglevel",
        "warning",
        "-nostdin",
        "-y",
        "-f",
        "flv",
        "-i",
        "pipe:0",
        "-map",
        "0:v:0",
        "-map",
        "0:a:0?",
        "-c",
        "copy",
        "-progress",
        "pipe:1",
        "-stats_period",
        "0.25",
        "-nostats",
    ]);
    match settings.recording_format {
        RecordingFormat::Mp4 => {
            command.args(["-movflags", "+faststart", "-f", "mp4"]);
        }
        RecordingFormat::Mkv => {
            command.args(["-f", "matroska"]);
        }
        RecordingFormat::Flv => {
            command.args(["-f", "flv"]);
        }
    }
    command.arg(path);
    command
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped());
    command
}

fn stop_streaming(state: &mut ControllerState, now_ms: u64) {
    if !state.streaming_active && state.destinations.values().all(|d| !d.status.is_active()) {
        if state.destinations.is_empty() {
            return;
        }
    }
    state.phase = BroadcastSessionPhase::Stopping;
    state.dirty = true;
    state.publish(true);
    let ids: Vec<String> = state.destinations.keys().cloned().collect();
    for id in ids {
        let (mut handle, fanout_id, base_profile) = {
            let Some(runtime) = state.destinations.get_mut(&id) else {
                continue;
            };
            runtime.consumer_id = None;
            runtime.stopping = true;
            if runtime.status.is_active() {
                runtime.status = BroadcastDestinationStatus::Stopping;
            }
            (
                runtime.handle.take(),
                runtime.fanout_id.take(),
                runtime.base_profile.clone(),
            )
        };
        if let Some(fanout_id) = fanout_id {
            if let Some(profile) = state.profiles.get(&base_profile) {
                profile.encoder.fanout.unregister_consumer(fanout_id);
            }
        }
        if let Some(handle) = handle.as_mut() {
            handle.abort();
        }
        if let Some(runtime) = state.destinations.get_mut(&id) {
            runtime.queue = None;
            runtime.handle = None;
            runtime.fanout_id = None;
            runtime.next_retry_at = None;
            runtime.connected_at = None;
            runtime.streaming_since = None;
            runtime.stopping = false;
            runtime.status = if runtime.destination.enabled {
                BroadcastDestinationStatus::Stopped
            } else {
                BroadcastDestinationStatus::Disabled
            };
            runtime.error = None;
        }
    }
    state.streaming_active = false;
    cleanup_unused_profiles(state);
    let recording_active = state.recording.as_ref().is_some_and(|recording| {
        matches!(
            recording.status,
            BroadcastRecordingStatus::Starting | BroadcastRecordingStatus::Recording
        )
    });
    if recording_active {
        state.phase = BroadcastSessionPhase::Active;
    } else {
        state.phase = BroadcastSessionPhase::Stopped;
        state.ended_at_ms = Some(now_ms);
    }
    state.dirty = true;
}

fn cleanup_unused_profiles(state: &mut ControllerState) {
    let mut needed: HashSet<EncoderProfile> = HashSet::new();
    for runtime in state.destinations.values() {
        if matches!(
            runtime.status,
            BroadcastDestinationStatus::Connecting
                | BroadcastDestinationStatus::Connected
                | BroadcastDestinationStatus::Streaming
                | BroadcastDestinationStatus::Reconnecting
        ) {
            needed.insert(runtime.base_profile.clone());
        }
    }
    if let Some(recording) = &state.recording {
        if matches!(
            recording.status,
            BroadcastRecordingStatus::Starting
                | BroadcastRecordingStatus::Recording
                | BroadcastRecordingStatus::Finalizing
        ) {
            needed.insert(recording.base_profile.clone());
        }
    }
    let remove: Vec<EncoderProfile> = state
        .profiles
        .keys()
        .filter(|profile| !needed.contains(*profile))
        .cloned()
        .collect();
    for key in remove {
        if let Some(mut runtime) = state.profiles.remove(&key) {
            runtime.encoder.stop();
            if let Some(distributor) = &state.distributor {
                distributor.unregister(runtime.audio_subscriber_id);
            }
        }
    }
    cleanup_distributor(state);
    state.dirty = true;
}

fn start_recording(
    state: &mut ControllerState,
    settings: OutputSettings,
    path: String,
    now_ms: u64,
    event_tx: &Sender<ControllerMessage>,
) {
    if state.recording.as_ref().is_some_and(|recording| {
        matches!(
            recording.status,
            BroadcastRecordingStatus::Starting
                | BroadcastRecordingStatus::Recording
                | BroadcastRecordingStatus::Finalizing
        )
    }) {
        state.record_error("Recording start ignored: a recording is already active.");
        return;
    }
    ensure_session_started(state, now_ms);
    state.dirty = true;
    let _ = state.ensure_capabilities(now_ms);
    let base_profile = match EncoderProfile::for_recording(&settings, state.streaming_active) {
        Ok(profile) => profile,
        Err(error) => {
            state.record_error(error);
            update_phase(state);
            return;
        }
    };
    let expanded_path = expand_home(&path);
    if let Some(parent) = std::path::Path::new(&expanded_path).parent() {
        if let Err(error) = std::fs::create_dir_all(parent) {
            let message = format!("Could not create recording folder: {error}");
            state.record_error(message.clone());
            state.recording = Some(RecordingRuntime {
                settings,
                path: expanded_path,
                base_profile,
                status: BroadcastRecordingStatus::Failed,
                error: Some(message),
                started_at_ms: Some(now_ms),
                ended_at_ms: Some(now_ms),
                started_instant: None,
                handle: None,
                fanout_id: None,
                consumer_id: None,
                queue: None,
                finalized_valid: Some(false),
                bytes_written: 0,
                last_bytes: 0,
                last_sample: Instant::now(),
                throughput_kbps: 0.0,
                progress_frames: 0,
                duration_ms: 0,
                file_size_bytes: 0,
                stopping: false,
            });
            update_phase(state);
            return;
        }
    }
    state.recording = Some(RecordingRuntime {
        settings: settings.clone(),
        path: expanded_path.clone(),
        base_profile: base_profile.clone(),
        status: BroadcastRecordingStatus::Starting,
        error: None,
        started_at_ms: Some(now_ms),
        ended_at_ms: None,
        started_instant: Some(Instant::now()),
        handle: None,
        fanout_id: None,
        consumer_id: None,
        queue: None,
        finalized_valid: None,
        bytes_written: 0,
        last_bytes: 0,
        last_sample: Instant::now(),
        throughput_kbps: 0.0,
        progress_frames: 0,
        duration_ms: 0,
        file_size_bytes: 0,
        stopping: false,
    });
    state.publish(true);
    if let Err(error) = ensure_profile(state, base_profile.clone(), now_ms, event_tx) {
        if let Some(recording) = state.recording.as_mut() {
            recording.status = BroadcastRecordingStatus::Failed;
            recording.error = Some(error.clone());
            recording.ended_at_ms = Some(now_ms);
            recording.finalized_valid = Some(false);
        }
        state.record_error(error);
        cleanup_unused_profiles(state);
        update_phase(state);
        return;
    }
    let registration = {
        let Some(profile) = state.profiles.get(&base_profile) else {
            if let Some(recording) = state.recording.as_mut() {
                recording.status = BroadcastRecordingStatus::Failed;
                recording.error = Some("Recording encoder profile is unavailable.".into());
                recording.ended_at_ms = Some(now_ms);
                recording.finalized_valid = Some(false);
            }
            return;
        };
        match profile
            .encoder
            .fanout
            .register_consumer(ConsumerOwner::Recording, state.config.consumer_queue_tags)
        {
            Ok(registration) => registration,
            Err(error) => {
                if let Some(recording) = state.recording.as_mut() {
                    recording.status = BroadcastRecordingStatus::Failed;
                    recording.error = Some(error.clone());
                    recording.ended_at_ms = Some(now_ms);
                    recording.finalized_valid = Some(false);
                }
                state.record_error(error);
                cleanup_unused_profiles(state);
                return;
            }
        }
    };
    let consumer_id = state.allocate_consumer_id();
    let command = build_recording_command(&state.config.ffmpeg_path, &settings, &expanded_path);
    let events = event_tx.clone();
    let queue = registration.queue.clone();
    let fanout_id = registration.id;
    let handle = match MuxerHandle::spawn(
        command,
        registration.bootstrap.wire_chunks(),
        registration.receiver,
        registration.queue.clone(),
        None,
        move |exit| {
            let _ = events.send(ControllerMessage::ConsumerExited {
                id: consumer_id,
                owner: ConsumerOwner::Recording,
                exit,
            });
        },
    ) {
        Ok(handle) => handle,
        Err(error) => {
            if let Some(profile) = state.profiles.get(&base_profile) {
                profile.encoder.fanout.unregister_consumer(fanout_id);
            }
            if let Some(recording) = state.recording.as_mut() {
                recording.status = BroadcastRecordingStatus::Failed;
                recording.error = Some(error.clone());
                recording.ended_at_ms = Some(now_ms);
                recording.finalized_valid = Some(false);
            }
            state.record_error(error);
            cleanup_unused_profiles(state);
            return;
        }
    };
    if let Some(recording) = state.recording.as_mut() {
        recording.handle = Some(handle);
        recording.fanout_id = Some(fanout_id);
        recording.consumer_id = Some(consumer_id);
        recording.queue = Some(queue);
        recording.status = BroadcastRecordingStatus::Starting;
    }
    update_phase(state);
    state.dirty = true;
}

fn stop_recording(state: &mut ControllerState, now_ms: u64) {
    let Some(recording) = state.recording.as_mut() else {
        return;
    };
    if matches!(
        recording.status,
        BroadcastRecordingStatus::Stopped
            | BroadcastRecordingStatus::Finalized
            | BroadcastRecordingStatus::Failed
    ) {
        // Idempotent.
        return;
    }
    recording.status = BroadcastRecordingStatus::Finalizing;
    recording.stopping = true;
    let path = recording.path.clone();
    let base_profile = recording.base_profile.clone();
    let fanout_id = recording.fanout_id.take();
    let mut handle = recording.handle.take();
    recording.consumer_id = None;
    state.dirty = true;
    state.publish(true);
    if let Some(fanout_id) = fanout_id {
        if let Some(profile) = state.profiles.get(&base_profile) {
            profile.encoder.fanout.unregister_consumer(fanout_id);
        }
    }
    let exit = handle
        .as_mut()
        .map(|handle| handle.finish_gracefully(Duration::from_millis(state.config.stop_grace_ms)));
    let validation = validate_recording_file(&state.config.ffmpeg_path, &path);
    let file_size = std::fs::metadata(&path).map(|meta| meta.len()).unwrap_or(0);
    let duration_ms = validation.as_ref().map(|v| v.duration_ms).unwrap_or(0);
    let success =
        exit.as_ref().is_none_or(|exit| exit.success) && validation.is_ok() && file_size > 0;
    if let Some(recording) = state.recording.as_mut() {
        recording.fanout_id = None;
        recording.queue = None;
        recording.stopping = false;
        recording.ended_at_ms = Some(now_ms);
        recording.file_size_bytes = file_size;
        recording.duration_ms = duration_ms;
        if success {
            recording.status = BroadcastRecordingStatus::Finalized;
            recording.finalized_valid = Some(true);
            recording.error = None;
        } else {
            recording.status = BroadcastRecordingStatus::Failed;
            recording.finalized_valid = Some(false);
            recording.error = Some(validation.err().unwrap_or_else(|| {
                "Recording finalization failed or produced an invalid file.".into()
            }));
            let error_message = recording.error.clone().unwrap_or_default();
            state.record_error(error_message);
        }
    }
    cleanup_unused_profiles(state);
    update_phase(state);
    state.dirty = true;
}

fn expand_home(path: &str) -> String {
    let trimmed = path.trim();
    if let Some(rest) = trimmed.strip_prefix("~/") {
        if let Ok(home) = std::env::var("HOME") {
            return format!("{}/{}", home.trim_end_matches('/'), rest);
        }
    } else if trimmed == "~" {
        if let Ok(home) = std::env::var("HOME") {
            return home;
        }
    }
    trimmed.to_string()
}

struct RecordingValidation {
    duration_ms: u64,
}

fn validate_recording_file(ffmpeg_path: &str, path: &str) -> Result<RecordingValidation, String> {
    let metadata = std::fs::metadata(path)
        .map_err(|error| format!("recording file missing after finalization: {error}"))?;
    if metadata.len() == 0 {
        return Err("recording file is empty".into());
    }
    let ffprobe = if ffmpeg_path.ends_with("ffmpeg") {
        ffmpeg_path.trim_end_matches("ffmpeg").to_string() + "ffprobe"
    } else {
        "ffprobe".to_string()
    };
    let output = Command::new(&ffprobe)
        .args([
            "-v",
            "error",
            "-print_format",
            "json",
            "-show_format",
            "-show_streams",
            path,
        ])
        .output()
        .map_err(|error| format!("ffprobe unavailable for recording validation: {error}"))?;
    if !output.status.success() {
        return Err("ffprobe rejected the finalized recording".into());
    }
    let json: serde_json::Value = serde_json::from_slice(&output.stdout)
        .map_err(|error| format!("ffprobe validation JSON error: {error}"))?;
    let streams = json
        .get("streams")
        .and_then(|value| value.as_array())
        .cloned()
        .unwrap_or_default();
    let has_video = streams.iter().any(|stream| {
        stream.get("codec_type").and_then(|v| v.as_str()) == Some("video")
            && stream
                .get("codec_name")
                .and_then(|v| v.as_str())
                .is_some_and(|codec| codec == "h264")
    });
    let has_audio = streams.iter().any(|stream| {
        stream.get("codec_type").and_then(|v| v.as_str()) == Some("audio")
            && stream
                .get("codec_name")
                .and_then(|v| v.as_str())
                .is_some_and(|codec| codec == "aac")
    });
    if !has_video {
        return Err("recording validation failed: no H.264 video stream".into());
    }
    if !has_audio {
        return Err("recording validation failed: no AAC audio stream".into());
    }
    let duration_seconds = json
        .get("format")
        .and_then(|format| format.get("duration"))
        .and_then(|value| value.as_str())
        .and_then(|value| value.parse::<f64>().ok())
        .unwrap_or(0.0);
    let duration_ms = (duration_seconds.max(0.0) * 1000.0).round() as u64;
    if duration_ms == 0 {
        return Err("recording validation failed: zero duration".into());
    }
    Ok(RecordingValidation { duration_ms })
}

fn redact_error(profile: &EncoderProfile, error: &str) -> String {
    let _ = profile;
    redact_secret(error, None)
}

fn redact_destination_error(destination: &Destination, error: &str) -> String {
    destination.redact(error)
}

fn classify_auth_failure(message: &str) -> bool {
    let lower = message.to_ascii_lowercase();
    [
        "401",
        "403",
        "unauthorized",
        "authentication",
        "access denied",
        "forbidden",
        "invalid stream key",
        "invalid key",
        "permission denied",
    ]
    .iter()
    .any(|needle| lower.contains(needle))
}

fn poll_runtime(state: &mut ControllerState, event_tx: &Sender<ControllerMessage>) {
    let now = Instant::now();
    // Poll destination progress and update real status/metrics.
    let dest_ids: Vec<String> = state.destinations.keys().cloned().collect();
    for id in dest_ids {
        let mut reconnect_due = false;
        let mut status_changed = false;
        {
            let Some(runtime) = state.destinations.get_mut(&id) else {
                continue;
            };
            if let Some(handle) = &runtime.handle {
                let progress = handle.progress();
                if progress.progress_events > 0
                    || handle
                        .shared
                        .tags_written
                        .load(std::sync::atomic::Ordering::Relaxed)
                        > 0
                {
                    if runtime.status == BroadcastDestinationStatus::Connecting {
                        runtime.status = BroadcastDestinationStatus::Connected;
                        runtime.connected_at = Some(now);
                        runtime.started_at = runtime.started_at.or(Some(now));
                        status_changed = true;
                    }
                    if matches!(
                        runtime.status,
                        BroadcastDestinationStatus::Connected
                            | BroadcastDestinationStatus::Connecting
                    ) && (progress.frame > 0 || progress.out_time_us > 0)
                    {
                        runtime.status = BroadcastDestinationStatus::Streaming;
                        runtime.streaming_since = Some(now);
                        status_changed = true;
                    }
                    if runtime.status == BroadcastDestinationStatus::Streaming
                        && runtime.streaming_since.is_none()
                    {
                        runtime.streaming_since = Some(now);
                    }
                    if runtime
                        .streaming_since
                        .is_some_and(|since| now.duration_since(since) >= Duration::from_secs(5))
                        && runtime.attempts > 0
                    {
                        runtime.attempts = 0;
                        status_changed = true;
                    }
                }
                if progress.frame > runtime.progress_frames {
                    runtime.progress_frames = progress.frame;
                }
                if progress.fps > 0.0 {
                    runtime.fps = progress.fps;
                }
                runtime.actual_bitrate_kbps = if progress.bitrate_kbps > 0.0 {
                    progress.bitrate_kbps
                } else {
                    runtime.actual_bitrate_kbps
                };
                let bytes = handle
                    .shared
                    .bytes_written
                    .load(std::sync::atomic::Ordering::Relaxed)
                    .max(progress.total_size);
                let elapsed = now
                    .duration_since(runtime.last_throughput_sample)
                    .as_secs_f32();
                if elapsed >= 0.2 {
                    let delta = bytes.saturating_sub(runtime.last_bytes);
                    runtime.throughput_kbps = delta as f32 * 8.0 / 1000.0 / elapsed.max(0.001);
                    runtime.last_bytes = bytes;
                    runtime.last_throughput_sample = now;
                }
                runtime.bytes_sent = runtime.bytes_sent.max(bytes);
                if let Some(queue) = &runtime.queue {
                    runtime.dropped_seen = runtime.dropped_seen.max(
                        queue
                            .dropped_tags
                            .load(std::sync::atomic::Ordering::Relaxed),
                    );
                }
            } else if runtime.status == BroadcastDestinationStatus::Reconnecting {
                if runtime.next_retry_at.is_some_and(|at| now >= at) {
                    reconnect_due = true;
                }
            }
            if reconnect_due && state.streaming_active && !runtime.auth_failed {
                runtime.next_retry_at = None;
                runtime.status = BroadcastDestinationStatus::Connecting;
                runtime.streaming_since = None;
                runtime.error = None;
                status_changed = true;
            }
        }
        if reconnect_due {
            let now_ms = now_millis();
            let base_profile = state
                .destinations
                .get(&id)
                .map(|runtime| runtime.base_profile.clone());
            let mut result = Ok(());
            if let Some(base_profile) = base_profile {
                if !state.profiles.contains_key(&base_profile) {
                    if let Err(error) = ensure_profile(state, base_profile, now_ms, event_tx) {
                        result = Err(format!("Encoder restart failed: {error}"));
                    }
                }
                if result.is_ok() {
                    result = spawn_destination_consumer(state, &id, event_tx, now_ms);
                }
            }
            if let Err(error) = result {
                if let Some(runtime) = state.destinations.get_mut(&id) {
                    let message = redact_destination_error(&runtime.destination, &error);
                    runtime.error = Some(message.clone());
                    schedule_destination_retry(state, &id, &message, now);
                }
            }
        }
        if status_changed {
            state.dirty = true;
        }
    }
    // Poll recording progress.
    if let Some(recording) = state.recording.as_mut() {
        if let Some(handle) = &recording.handle {
            let progress = handle.progress();
            if recording.status == BroadcastRecordingStatus::Starting
                && (progress.progress_events > 0
                    || handle
                        .shared
                        .tags_written
                        .load(std::sync::atomic::Ordering::Relaxed)
                        > 0)
            {
                recording.status = BroadcastRecordingStatus::Recording;
                state.dirty = true;
            }
            if progress.frame > recording.progress_frames {
                recording.progress_frames = progress.frame;
            }
            if progress.out_time_us / 1000 > recording.duration_ms {
                recording.duration_ms = progress.out_time_us / 1000;
            }
            let bytes = handle
                .shared
                .bytes_written
                .load(std::sync::atomic::Ordering::Relaxed)
                .max(progress.total_size);
            let elapsed = now.duration_since(recording.last_sample).as_secs_f32();
            if elapsed >= 0.2 {
                let delta = bytes.saturating_sub(recording.last_bytes);
                recording.throughput_kbps = delta as f32 * 8.0 / 1000.0 / elapsed.max(0.001);
                recording.last_bytes = bytes;
                recording.last_sample = now;
            }
            recording.bytes_written = recording.bytes_written.max(bytes);
            recording.file_size_bytes = recording.file_size_bytes.max(bytes);
        }
    }
    // Adaptive bitrate sampling per streaming profile (never for recording
    // profiles; recording uses adaptive_bitrate=false keys).
    let keys: Vec<EncoderProfile> = state
        .profiles
        .keys()
        .filter(|key| key.adaptive_bitrate)
        .cloned()
        .collect();
    for key in keys {
        let (max_pressure, dropped_total, feeder_lag) = {
            let Some(profile) = state.profiles.get(&key) else {
                continue;
            };
            if now.duration_since(profile.last_adaptive_check) < Duration::from_millis(250) {
                continue;
            }
            let mut max_pressure = 0.0f32;
            let mut dropped_total = 0u64;
            for destination in state.destinations.values() {
                if destination.base_profile != key {
                    continue;
                }
                if let Some(queue) = &destination.queue {
                    max_pressure = max_pressure.max(queue.pressure());
                    dropped_total = dropped_total.saturating_add(
                        queue
                            .dropped_tags
                            .load(std::sync::atomic::Ordering::Relaxed),
                    );
                }
            }
            let metrics = profile.encoder.metrics_arc().snapshot();
            (max_pressure, dropped_total, metrics.feeder_lag_ms)
        };
        let decision = {
            let Some(profile) = state.profiles.get_mut(&key) else {
                continue;
            };
            profile.last_adaptive_check = now;
            let dropped_delta = dropped_total.saturating_sub(profile.last_dropped_tags);
            let local = feeder_lag >= state.config.adaptive.encoder_lag_ms_threshold;
            let sample_now_ms = profile.adaptive_started.elapsed().as_millis() as u64;
            let Some(controller) = profile.adaptive.as_mut() else {
                continue;
            };
            let sample = AdaptiveBitrateSample {
                now_ms: sample_now_ms,
                max_queue_pressure: max_pressure,
                dropped_tags_delta: dropped_delta,
                max_feeder_lag_ms: feeder_lag,
                local_encoder_congested: local,
            };
            let decision = controller.sample(sample);
            profile.last_dropped_tags = dropped_total;
            decision
        };
        if let Some(decision) = decision {
            restart_profile_for_bitrate(state, &key, decision, now_millis(), event_tx);
        }
    }
    if state.dirty {
        state.publish(false);
    }
}

fn schedule_destination_retry(state: &mut ControllerState, id: &str, message: &str, now: Instant) {
    let policy = state.config.retry.clone();
    let Some(runtime) = state.destinations.get_mut(id) else {
        return;
    };
    if runtime.auth_failed {
        runtime.status = BroadcastDestinationStatus::Failed;
        runtime.error = Some(format!("Authentication failed: {message}"));
        runtime.next_retry_at = None;
        return;
    }
    runtime.attempts = runtime.attempts.saturating_add(1);
    runtime.reconnects = runtime.reconnects.saturating_add(1);
    state.recovery_attempts = state.recovery_attempts.saturating_add(1);
    let error = redact_destination_error(&runtime.destination, message);
    runtime.error = Some(error);
    if runtime.attempts > policy.max_attempts {
        runtime.status = BroadcastDestinationStatus::Failed;
        runtime.next_retry_at = None;
        runtime.error = Some(format!(
            "Destination failed after {} reconnect attempts: {}",
            runtime.attempts,
            runtime.error.clone().unwrap_or_default()
        ));
    } else {
        runtime.status = BroadcastDestinationStatus::Reconnecting;
        runtime.next_retry_at =
            Some(now + Duration::from_millis(policy.delay_ms(runtime.attempts)));
    }
    state.dirty = true;
}

fn handle_event(
    state: &mut ControllerState,
    event: ControllerMessage,
    event_tx: &Sender<ControllerMessage>,
) {
    match event {
        ControllerMessage::ConsumerExited { id, owner, exit } => match owner {
            ConsumerOwner::Destination(destination_id) => {
                let current = state
                    .destinations
                    .get(&destination_id)
                    .and_then(|runtime| runtime.consumer_id)
                    == Some(id);
                if !current {
                    return;
                }
                let (fanout_id, base_profile, stopping, destination) = {
                    let Some(runtime) = state.destinations.get_mut(&destination_id) else {
                        return;
                    };
                    runtime.consumer_id = None;
                    (
                        runtime.fanout_id.take(),
                        runtime.base_profile.clone(),
                        runtime.stopping,
                        runtime.destination.clone(),
                    )
                };
                if let Some(fanout_id) = fanout_id {
                    if let Some(profile) = state.profiles.get(&base_profile) {
                        profile.encoder.fanout.unregister_consumer(fanout_id);
                    }
                }
                let mut handle = state
                    .destinations
                    .get_mut(&destination_id)
                    .and_then(|runtime| runtime.handle.take());
                let shared_error = handle
                    .as_ref()
                    .and_then(|handle| handle.shared.last_error());
                if let Some(handle) = handle.as_mut() {
                    // Reap/join the already-exited muxer threads.
                    handle.abort();
                }
                if let Some(runtime) = state.destinations.get_mut(&destination_id) {
                    runtime.fanout_id = None;
                    runtime.queue = None;
                    runtime.handle = None;
                    runtime.connected_at = None;
                    runtime.streaming_since = None;
                    runtime.next_retry_at = None;
                    runtime.stopping = false;
                    if stopping {
                        runtime.status = if runtime.destination.enabled {
                            BroadcastDestinationStatus::Stopped
                        } else {
                            BroadcastDestinationStatus::Disabled
                        };
                        runtime.error = None;
                        state.dirty = true;
                        return;
                    }
                    let message = shared_error.unwrap_or_else(|| {
                        format!(
                            "destination muxer exited unexpectedly (code {:?})",
                            exit.code
                        )
                    });
                    let message = redact_destination_error(&runtime.destination, &message);
                    if classify_auth_failure(&message) {
                        runtime.auth_failed = true;
                    }
                    runtime.error = Some(message.clone());
                    state.record_error(format!("Destination '{}': {}", destination.name, message));
                    schedule_destination_retry(state, &destination_id, &message, Instant::now());
                }
            }
            ConsumerOwner::Recording => {
                let current = state
                    .recording
                    .as_ref()
                    .and_then(|recording| recording.consumer_id)
                    == Some(id);
                if !current {
                    return;
                }
                let (fanout_id, base_profile, stopping) = {
                    let Some(recording) = state.recording.as_mut() else {
                        return;
                    };
                    recording.consumer_id = None;
                    (
                        recording.fanout_id.take(),
                        recording.base_profile.clone(),
                        recording.stopping,
                    )
                };
                if let Some(fanout_id) = fanout_id {
                    if let Some(profile) = state.profiles.get(&base_profile) {
                        profile.encoder.fanout.unregister_consumer(fanout_id);
                    }
                }
                let mut handle = state
                    .recording
                    .as_mut()
                    .and_then(|recording| recording.handle.take());
                let shared_error = handle
                    .as_ref()
                    .and_then(|handle| handle.shared.last_error());
                if let Some(handle) = handle.as_mut() {
                    handle.abort();
                }
                let was_stopping = stopping;
                if let Some(recording) = state.recording.as_mut() {
                    recording.fanout_id = None;
                    recording.queue = None;
                    recording.stopping = false;
                    if !was_stopping {
                        let message = shared_error.unwrap_or_else(|| {
                            format!("recording muxer exited unexpectedly (code {:?})", exit.code)
                        });
                        recording.status = BroadcastRecordingStatus::Failed;
                        recording.error = Some(message.clone());
                        recording.finalized_valid = Some(false);
                        recording.ended_at_ms = Some(now_millis());
                        state.record_error(format!("Recording failed: {message}"));
                        cleanup_unused_profiles(state);
                        update_phase(state);
                    }
                }
                let _ = event_tx;
            }
        },
        ControllerMessage::ConsumerBackpressure {
            id,
            owner,
            queue,
            depth,
            capacity,
        } => match owner {
            ConsumerOwner::Destination(destination_id) => {
                let current = state
                    .destinations
                    .get(&destination_id)
                    .and_then(|runtime| runtime.consumer_id)
                    == Some(id);
                if !current {
                    return;
                }
                let (fanout_id, base_profile, destination, mut handle) = {
                    let Some(runtime) = state.destinations.get_mut(&destination_id) else {
                        return;
                    };
                    runtime.consumer_id = None;
                    (
                        runtime.fanout_id.take(),
                        runtime.base_profile.clone(),
                        runtime.destination.clone(),
                        runtime.handle.take(),
                    )
                };
                if let Some(fanout_id) = fanout_id {
                    if let Some(profile) = state.profiles.get(&base_profile) {
                        profile.encoder.fanout.unregister_consumer(fanout_id);
                    }
                }
                if let Some(handle) = handle.as_mut() {
                    handle.abort();
                }
                if let Some(runtime) = state.destinations.get_mut(&destination_id) {
                    runtime.fanout_id = None;
                    runtime.queue = Some(queue.clone());
                    runtime.handle = None;
                    runtime.connected_at = None;
                    runtime.streaming_since = None;
                    runtime.dropped_seen = queue
                        .dropped_tags
                        .load(std::sync::atomic::Ordering::Relaxed);
                    runtime.actual_bitrate_kbps = 0.0;
                }
                let message = format!(
                    "destination delivery queue overflow ({depth}/{capacity} tags); slow connection isolated for reconnect"
                );
                state.record_error(format!("Destination '{}': {}", destination.name, message));
                schedule_destination_retry(state, &destination_id, &message, Instant::now());
            }
            ConsumerOwner::Recording => {
                let current = state
                    .recording
                    .as_ref()
                    .and_then(|recording| recording.consumer_id)
                    == Some(id);
                if !current {
                    return;
                }
                let (fanout_id, base_profile, mut handle) = {
                    let Some(recording) = state.recording.as_mut() else {
                        return;
                    };
                    recording.consumer_id = None;
                    (
                        recording.fanout_id.take(),
                        recording.base_profile.clone(),
                        recording.handle.take(),
                    )
                };
                if let Some(fanout_id) = fanout_id {
                    if let Some(profile) = state.profiles.get(&base_profile) {
                        profile.encoder.fanout.unregister_consumer(fanout_id);
                    }
                }
                if let Some(handle) = handle.as_mut() {
                    handle.abort();
                }
                if let Some(recording) = state.recording.as_mut() {
                    recording.fanout_id = None;
                    recording.queue = Some(queue.clone());
                    recording.handle = None;
                    recording.status = BroadcastRecordingStatus::Failed;
                    recording.finalized_valid = Some(false);
                    recording.ended_at_ms = Some(now_millis());
                    recording.error = Some(format!(
                        "recording write queue overflow ({depth}/{capacity} tags); local storage could not keep up"
                    ));
                    let error_message = recording.error.clone().unwrap_or_default();
                    state.record_error(error_message);
                }
                cleanup_unused_profiles(state);
                update_phase(state);
            }
        },
        ControllerMessage::EncoderExited {
            profile,
            exit,
            error,
            metrics,
        } => {
            let Some(key) = state
                .profiles
                .iter()
                .find(|(_, runtime)| Arc::ptr_eq(&runtime.encoder.metrics, &metrics))
                .map(|(key, _)| key.clone())
            else {
                return;
            };
            let Some(mut runtime) = state.profiles.remove(&key) else {
                return;
            };
            runtime.encoder.stop();
            if let Some(distributor) = &state.distributor {
                distributor.unregister(runtime.audio_subscriber_id);
            }
            let message = error.unwrap_or_else(|| {
                format!(
                    "encoder '{}' exited unexpectedly (code {:?})",
                    profile.key_label(),
                    exit.code
                )
            });
            state.record_error(message.clone());
            state.encoder_restarts = state.encoder_restarts.saturating_add(1);
            // Abort affected destination consumers and schedule reconnect; a
            // retry will start a fresh encoder profile.
            let affected: Vec<String> = state
                .destinations
                .iter()
                .filter(|(_, destination)| destination.base_profile == key)
                .map(|(id, _)| id.clone())
                .collect();
            for destination_id in affected {
                let (fanout_id, mut handle, stopping) = {
                    let Some(destination) = state.destinations.get_mut(&destination_id) else {
                        continue;
                    };
                    destination.consumer_id = None;
                    (
                        destination.fanout_id.take(),
                        destination.handle.take(),
                        destination.stopping,
                    )
                };
                let _ = fanout_id;
                if let Some(handle) = handle.as_mut() {
                    handle.abort();
                }
                if let Some(destination) = state.destinations.get_mut(&destination_id) {
                    destination.handle = None;
                    destination.queue = None;
                    destination.connected_at = None;
                    destination.fanout_id = None;
                    if stopping {
                        destination.status = BroadcastDestinationStatus::Stopped;
                    } else {
                        let redacted = redact_destination_error(&destination.destination, &message);
                        destination.error = Some(redacted.clone());
                        schedule_destination_retry(
                            state,
                            &destination_id,
                            &redacted,
                            Instant::now(),
                        );
                    }
                }
            }
            // Recording cannot rely on a restarted encoder mid-file; fail and
            // release its muxer so no partial file is reported as complete.
            if let Some(recording) = state.recording.as_mut() {
                if recording.base_profile == key
                    && matches!(
                        recording.status,
                        BroadcastRecordingStatus::Starting | BroadcastRecordingStatus::Recording
                    )
                {
                    recording.consumer_id = None;
                    let fanout_id = recording.fanout_id.take();
                    let _ = fanout_id;
                    if let Some(mut handle) = recording.handle.take() {
                        handle.abort();
                    }
                    recording.queue = None;
                    recording.status = BroadcastRecordingStatus::Failed;
                    recording.finalized_valid = Some(false);
                    recording.ended_at_ms = Some(now_millis());
                    recording.error = Some(format!("Encoder exited during recording: {message}"));
                    let error_message = recording.error.clone().unwrap_or_default();
                    state.record_error(error_message);
                }
            }
            cleanup_unused_profiles(state);
            update_phase(state);
            let _ = event_tx;
        }
    }
}

fn restart_profile_for_bitrate(
    state: &mut ControllerState,
    key: &EncoderProfile,
    decision: AdaptiveDecision,
    now_ms: u64,
    event_tx: &Sender<ControllerMessage>,
) {
    let Some(mut runtime) = state.profiles.remove(key) else {
        return;
    };
    let old_bitrate = runtime.current_profile.video_bitrate_kbps;
    if decision.kbps >= old_bitrate {
        state.profiles.insert(key.clone(), runtime);
        return;
    }
    let adaptive_now_ms = runtime.adaptive_started.elapsed().as_millis() as u64;
    // Detach affected destinations first; their status becomes Reconnecting
    // while the encoder restarts with the new bitrate.
    let affected: Vec<String> = state
        .destinations
        .iter()
        .filter(|(_, destination)| {
            destination.base_profile == *key
                && matches!(
                    destination.status,
                    BroadcastDestinationStatus::Connecting
                        | BroadcastDestinationStatus::Connected
                        | BroadcastDestinationStatus::Streaming
                        | BroadcastDestinationStatus::Reconnecting
                )
        })
        .map(|(id, _)| id.clone())
        .collect();
    for destination_id in &affected {
        let (fanout_id, mut handle) = {
            let Some(destination) = state.destinations.get_mut(destination_id) else {
                continue;
            };
            destination.consumer_id = None;
            (destination.fanout_id.take(), destination.handle.take())
        };
        if let Some(fanout_id) = fanout_id {
            runtime.encoder.fanout.unregister_consumer(fanout_id);
        }
        if let Some(handle) = handle.as_mut() {
            handle.abort();
        }
        if let Some(destination) = state.destinations.get_mut(destination_id) {
            destination.handle = None;
            destination.queue = None;
            destination.fanout_id = None;
            destination.connected_at = None;
            destination.status = BroadcastDestinationStatus::Reconnecting;
            destination.error = None;
            destination.next_retry_at = Some(Instant::now());
            destination.reconnects = destination.reconnects.saturating_add(1);
        }
    }
    // Stop old encoder, register a fresh audio subscriber ring and restart
    // with the lower bitrate. Recording never shares adaptive profiles.
    runtime.encoder.stop();
    if let Some(distributor) = &state.distributor {
        distributor.unregister(runtime.audio_subscriber_id);
    }
    let capabilities = match state.ensure_capabilities(now_ms) {
        Ok(capabilities) => capabilities,
        Err(error) => {
            state.record_error(error.clone());
            for destination_id in affected {
                if let Some(destination) = state.destinations.get_mut(&destination_id) {
                    destination.status = BroadcastDestinationStatus::Failed;
                    destination.error = Some(error.clone());
                }
            }
            cleanup_unused_profiles(state);
            update_phase(state);
            return;
        }
    };
    ensure_distributor(state);
    let (subscriber_id, audio_ring) = state
        .distributor
        .as_ref()
        .expect("distributor exists")
        .register();
    let mut new_profile = runtime.current_profile.clone();
    new_profile.video_bitrate_kbps = decision.kbps;
    let new_encoder = match SharedEncoder::start(
        new_profile.clone(),
        &capabilities,
        state.hub.clone(),
        audio_ring.clone(),
        &state.config,
        event_tx.clone(),
    ) {
        Ok(encoder) => encoder,
        Err(error) => {
            if let Some(distributor) = &state.distributor {
                distributor.unregister(subscriber_id);
            }
            state.record_error(format!("Adaptive bitrate restart failed: {error}"));
            for destination_id in affected {
                if let Some(destination) = state.destinations.get_mut(&destination_id) {
                    destination.status = BroadcastDestinationStatus::Failed;
                    destination.error = Some(error.clone());
                }
            }
            cleanup_unused_profiles(state);
            update_phase(state);
            return;
        }
    };
    runtime.audio_subscriber_id = subscriber_id;
    runtime.audio_ring = audio_ring;
    runtime.encoder = new_encoder;
    runtime.current_profile = new_profile.clone();
    runtime.adaptive_steps = runtime.adaptive_steps.saturating_add(1);
    state.adaptive_steps_total = state.adaptive_steps_total.saturating_add(1);
    state.encoder_restarts = state.encoder_restarts.saturating_add(1);
    let reason = format!(
        "{} -> {} kbps ({})",
        old_bitrate, decision.kbps, decision.reason
    );
    runtime.last_adaptive_reason = Some(reason.clone());
    if let Some(adaptive) = runtime.adaptive.as_mut() {
        adaptive.mark_applied(decision.kbps, adaptive_now_ms);
    }
    let metrics_arc = runtime.encoder.metrics_arc();
    if let Ok(mut metrics) = metrics_arc.snapshot.lock() {
        metrics.restart_count = state.encoder_restarts;
        metrics.adaptive_bitrate_steps = runtime.adaptive_steps;
        metrics.last_adaptive_reason = Some(reason);
        metrics.current_video_bitrate_kbps = new_profile.video_bitrate_kbps;
    }
    state.profiles.insert(key.clone(), runtime);
    state.record_error(format!(
        "Adaptive bitrate changed {} -> {} kbps ({}); reconnecting affected destinations",
        old_bitrate, decision.kbps, decision.reason
    ));
    state.dirty = true;
}

fn update_phase(state: &mut ControllerState) {
    if state.phase == BroadcastSessionPhase::Stopping {
        return;
    }
    let recording_active = state.recording.as_ref().is_some_and(|recording| {
        matches!(
            recording.status,
            BroadcastRecordingStatus::Starting | BroadcastRecordingStatus::Recording
        )
    });
    let healthy_dest = state
        .destinations
        .values()
        .any(|destination| destination.status.is_healthy_or_trying());
    if state.streaming_active || recording_active {
        state.phase = if healthy_dest || recording_active {
            BroadcastSessionPhase::Active
        } else if state
            .destinations
            .values()
            .any(|d| d.status == BroadcastDestinationStatus::Failed)
        {
            BroadcastSessionPhase::Failed
        } else {
            BroadcastSessionPhase::Starting
        };
    } else if state.phase != BroadcastSessionPhase::Idle {
        let failed = state
            .destinations
            .values()
            .any(|destination| destination.status == BroadcastDestinationStatus::Failed);
        let had_activity = state.started_at_ms.is_some();
        if failed && !had_activity {
            state.phase = BroadcastSessionPhase::Failed;
        } else if state.started_at_ms.is_some() {
            state.phase = BroadcastSessionPhase::Stopped;
        }
    }
    state.dirty = true;
}

fn shutdown_runtime(state: &mut ControllerState) {
    // Gracefully stop recording first to finalize any file, then streams.
    if state.recording.as_ref().is_some_and(|recording| {
        matches!(
            recording.status,
            BroadcastRecordingStatus::Starting | BroadcastRecordingStatus::Recording
        )
    }) {
        stop_recording(state, now_millis());
    }
    stop_streaming(state, now_millis());
    let keys: Vec<EncoderProfile> = state.profiles.keys().cloned().collect();
    for key in keys {
        if let Some(mut runtime) = state.profiles.remove(&key) {
            runtime.encoder.stop();
            if let Some(distributor) = &state.distributor {
                distributor.unregister(runtime.audio_subscriber_id);
            }
        }
    }
    cleanup_distributor(state);
    if state.phase != BroadcastSessionPhase::Failed {
        state.phase = BroadcastSessionPhase::Stopped;
    }
    state.dirty = true;
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::broadcast_engine::model::{AdaptiveBitrateSettings, BroadcastEngineConfig};
    use crate::broadcast_engine::{EncoderProfile, detect_capabilities};
    use crate::config::{OutputSettings, RecordingQuality};

    #[test]
    fn auth_failure_classifier_handles_non_retryable_cases() {
        assert!(classify_auth_failure("Server returned 403 Forbidden"));
        assert!(classify_auth_failure("401 Unauthorized"));
        assert!(classify_auth_failure("access denied for stream key"));
        assert!(!classify_auth_failure("Connection refused"));
        assert!(!classify_auth_failure("Input/output error"));
    }

    #[test]
    fn adaptive_restart_actually_changes_encoder_bitrate_parameters() {
        let hub = Arc::new(ProgrammeInputHub::new());
        let mut config = BroadcastEngineConfig::default();
        config.adaptive = AdaptiveBitrateSettings {
            down_hold_ms: 100,
            up_hold_ms: 1000,
            ..config.adaptive.clone()
        };
        let snapshot = Arc::new(Mutex::new(BroadcastSnapshot::default()));
        let (event_tx, _event_rx) = mpsc::channel();
        let mut state = ControllerState::new(hub, config, snapshot);
        let now = now_millis();
        let capabilities = detect_capabilities(&state.config.ffmpeg_path, now);
        assert!(
            capabilities
                .video_encoders
                .iter()
                .any(|c| c.kind == crate::config::EncoderKind::LibX264 && c.available)
        );
        let mut settings = OutputSettings::default();
        settings.resolution = "320x180".into();
        settings.fps = 15;
        settings.bitrate_kbps = 800;
        settings.audio_bitrate_kbps = 64;
        settings.keyframe_interval_sec = 1;
        settings.adaptive_bitrate = true;
        let profile = EncoderProfile::from_settings(&settings).unwrap();
        ensure_profile(&mut state, profile.clone(), now, &event_tx).unwrap();
        assert_eq!(
            state
                .profiles
                .get(&profile)
                .unwrap()
                .current_profile
                .video_bitrate_kbps,
            800
        );
        let decision = AdaptiveDecision {
            kbps: 640,
            reason: "network congestion",
            detail: "test".into(),
            local_encoder: false,
        };
        restart_profile_for_bitrate(&mut state, &profile, decision, now, &event_tx);
        let runtime = state
            .profiles
            .get(&profile)
            .expect("profile remains active");
        assert_eq!(runtime.current_profile.video_bitrate_kbps, 640);
        assert_eq!(runtime.adaptive_steps, 1);
        assert_eq!(
            runtime.last_adaptive_reason.as_deref(),
            Some("800 -> 640 kbps (network congestion)")
        );
        let metrics = runtime.encoder.metrics_arc().snapshot();
        assert_eq!(metrics.current_video_bitrate_kbps, 640);
        assert_eq!(metrics.adaptive_bitrate_steps, 1);
        assert!(metrics.active);
        // Verify the real FFmpeg argument builder uses the changed bitrate.
        let video = std::path::Path::new("/tmp/v.fifo");
        let audio = std::path::Path::new("/tmp/a.fifo");
        let command = encoder::build_encoder_command_for_test(
            "ffmpeg",
            &runtime.current_profile,
            crate::config::EncoderKind::LibX264,
            video,
            audio,
        );
        let args: Vec<String> = command
            .get_args()
            .map(|arg| arg.to_string_lossy().into_owned())
            .collect();
        assert!(args.contains(&"640k".to_string()), "args: {args:?}");
        assert!(args.contains(&"libx264".to_string()));
        assert!(args.contains(&"aac".to_string()));
        shutdown_runtime(&mut state);
        assert!(state.profiles.is_empty());
    }

    #[test]
    fn recording_profile_separates_from_adaptive_streaming_and_high_quality() {
        let settings = OutputSettings::default();
        let adaptive_stream = EncoderProfile::from_settings(&settings).unwrap();
        let recording = EncoderProfile::for_recording(&settings, true).unwrap();
        assert!(adaptive_stream.adaptive_bitrate);
        assert!(!recording.adaptive_bitrate);
        assert_ne!(adaptive_stream, recording);
        let mut high = settings.clone();
        high.recording_quality = RecordingQuality::High;
        let recording_high = EncoderProfile::for_recording(&high, true).unwrap();
        assert!(recording_high.video_bitrate_kbps > recording.video_bitrate_kbps);
    }
}
