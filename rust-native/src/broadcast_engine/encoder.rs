//! Shared Programme encoder profile, FLV fan-out and feeder threads.
//!
//! One FFmpeg encode process per distinct encoding profile consumes raw RGBA
//! Programme video and 48 kHz stereo float Programme audio over supervised
//! named pipes, encodes H.264/AAC, and writes FLV tags to stdout. A parser
//! thread fans those tags out to multiple bounded per-destination/recording
//! queues; consumers never block the compositor, audio mixer or UI.

use std::collections::HashMap;
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, Sender, SyncSender, TrySendError};
use std::sync::{Arc, Condvar, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use crate::broadcast_engine::flv::{FlvBootstrap, FlvParser, FlvTag, FlvTagKind};
use crate::broadcast_engine::hub::{ProgrammeInputHub, ProgrammeVideoFrame};
use crate::broadcast_engine::model::{
    BroadcastEngineConfig, ConsumerOwner, EncoderCapabilities, EncoderCapability,
    EncoderMetricsSnapshot, EncoderProfile, EncoderRuntimeMetrics,
};
use crate::broadcast_engine::supervisor::{
    ConsumerQueueStats, ExitInfo, ExitSlot, FifoWriter, create_fifo, probe_encoder, redact_secret,
    spawn_supervised, status_to_exit, terminate_and_wait,
};
use crate::config::{EncoderKind, EncoderPreset};
use crate::media::mixer::PcmRing;

/// Internal controller message/event channel payload.
pub(crate) enum ControllerMessage {
    ConsumerExited {
        id: u64,
        owner: ConsumerOwner,
        exit: ExitInfo,
    },
    ConsumerBackpressure {
        id: u64,
        owner: ConsumerOwner,
        queue: Arc<ConsumerQueueStats>,
        depth: u64,
        capacity: usize,
    },
    EncoderExited {
        profile: EncoderProfile,
        exit: ExitInfo,
        error: Option<String>,
        metrics: Arc<EncoderRuntimeMetrics>,
    },
}

pub struct ConsumerRegistration {
    pub id: u64,
    pub bootstrap: FlvBootstrap,
    pub receiver: Receiver<Arc<[u8]>>,
    pub stop: Arc<AtomicBool>,
    pub queue: Arc<ConsumerQueueStats>,
}

struct FanoutConsumer {
    sender: SyncSender<Arc<[u8]>>,
    stop: Arc<AtomicBool>,
    queue: Arc<ConsumerQueueStats>,
    owner: ConsumerOwner,
    awaiting_keyframe: bool,
}

struct FanoutState {
    header: Option<Arc<[u8]>>,
    script_tags: Vec<Arc<[u8]>>,
    video_seq: Option<Arc<[u8]>>,
    audio_seq: Option<Arc<[u8]>>,
    consumers: HashMap<u64, FanoutConsumer>,
    next_id: u64,
    failed: Option<String>,
    closed: bool,
}

pub struct EncoderFanout {
    state: Mutex<FanoutState>,
    changed: Condvar,
    metrics: Arc<EncoderRuntimeMetrics>,
    events: Sender<ControllerMessage>,
    total_video_bytes: AtomicU64,
    total_audio_bytes: AtomicU64,
}

impl EncoderFanout {
    fn new(metrics: Arc<EncoderRuntimeMetrics>, events: Sender<ControllerMessage>) -> Self {
        Self {
            state: Mutex::new(FanoutState {
                header: None,
                script_tags: Vec::new(),
                video_seq: None,
                audio_seq: None,
                consumers: HashMap::new(),
                next_id: 1,
                failed: None,
                closed: false,
            }),
            changed: Condvar::new(),
            metrics,
            events,
            total_video_bytes: AtomicU64::new(0),
            total_audio_bytes: AtomicU64::new(0),
        }
    }

    fn is_ready(state: &FanoutState) -> bool {
        state.header.is_some() && state.video_seq.is_some() && state.audio_seq.is_some()
    }

    fn set_header(&self, header: Arc<[u8]>) {
        let mut guard = self
            .state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        guard.header = Some(header);
        if Self::is_ready(&guard) {
            self.changed.notify_all();
        }
    }

    fn notify_failed(&self, message: String) {
        let mut guard = self
            .state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if guard.failed.is_none() {
            guard.failed = Some(message);
        }
        self.changed.notify_all();
    }

    fn close(&self) {
        let mut guard = self
            .state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        guard.closed = true;
        for (_, consumer) in guard.consumers.drain() {
            consumer.stop.store(true, Ordering::Release);
        }
        self.changed.notify_all();
    }

    pub fn wait_ready(
        &self,
        timeout: Duration,
        stop: &AtomicBool,
        exit: &ExitSlot,
    ) -> Result<(), String> {
        let deadline = Instant::now() + timeout;
        let mut guard = self
            .state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        loop {
            if let Some(error) = guard.failed.clone() {
                return Err(error);
            }
            if Self::is_ready(&guard) {
                return Ok(());
            }
            if stop.load(Ordering::Acquire) {
                return Err("encoder stopped during startup".into());
            }
            if exit.is_exited() {
                let message = self
                    .metrics
                    .snapshot()
                    .last_error
                    .unwrap_or_else(|| "encoder exited during startup".into());
                return Err(message);
            }
            let now = Instant::now();
            if now >= deadline {
                return Err("encoder did not become ready in time".into());
            }
            let wait = (deadline - now).min(Duration::from_millis(25));
            let (next, _) = self
                .changed
                .wait_timeout(guard, wait)
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            guard = next;
        }
    }

    pub fn register_consumer(
        &self,
        owner: ConsumerOwner,
        capacity_tags: usize,
    ) -> Result<ConsumerRegistration, String> {
        let mut guard = self
            .state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if guard.closed {
            return Err("encoder fan-out is closed".into());
        }
        if let Some(error) = &guard.failed {
            return Err(error.clone());
        }
        if !Self::is_ready(&guard) {
            return Err("encoder is not ready yet".into());
        }
        let (sender, receiver) = mpsc::sync_channel(capacity_tags.max(1));
        let id = guard.next_id;
        guard.next_id = guard.next_id.wrapping_add(1);
        let stop = Arc::new(AtomicBool::new(false));
        let queue = Arc::new(ConsumerQueueStats::new(capacity_tags));
        let mut tags = Vec::new();
        tags.extend(guard.script_tags.iter().cloned());
        if let Some(seq) = &guard.video_seq {
            tags.push(seq.clone());
        }
        if let Some(seq) = &guard.audio_seq {
            tags.push(seq.clone());
        }
        let bootstrap = FlvBootstrap {
            header: guard.header.clone(),
            tags,
        };
        guard.consumers.insert(
            id,
            FanoutConsumer {
                sender,
                stop: stop.clone(),
                queue: queue.clone(),
                owner,
                awaiting_keyframe: true,
            },
        );
        Ok(ConsumerRegistration {
            id,
            bootstrap,
            receiver,
            stop,
            queue,
        })
    }

    pub fn unregister_consumer(&self, id: u64) {
        let mut guard = self
            .state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if let Some(consumer) = guard.consumers.remove(&id) {
            consumer.stop.store(true, Ordering::Release);
        }
    }

    pub fn consumer_count(&self) -> usize {
        self.state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .consumers
            .len()
    }

    fn process_tag(&self, tag: FlvTag, session_start: Instant) {
        let now = Instant::now();
        let elapsed_secs = session_start.elapsed().as_secs_f32().max(0.001);
        let video_total = if tag.kind == FlvTagKind::Video {
            self.total_video_bytes
                .fetch_add(tag.raw.len() as u64, Ordering::Relaxed)
                + tag.raw.len() as u64
        } else {
            self.total_video_bytes.load(Ordering::Relaxed)
        };
        let audio_total = if tag.kind == FlvTagKind::Audio {
            self.total_audio_bytes
                .fetch_add(tag.raw.len() as u64, Ordering::Relaxed)
                + tag.raw.len() as u64
        } else {
            self.total_audio_bytes.load(Ordering::Relaxed)
        };
        {
            let mut metrics = self
                .metrics
                .snapshot
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            if tag.kind == FlvTagKind::Video && !tag.sequence_header {
                metrics.last_video_timestamp_ms = Some(tag.timestamp_ms as u64);
                metrics.encoded_frames = metrics.encoded_frames.saturating_add(1);
                if tag.keyframe {
                    metrics.keyframes = metrics.keyframes.saturating_add(1);
                }
                let latency_ms = now.duration_since(session_start).as_secs_f32() * 1000.0
                    - tag.timestamp_ms as f32;
                metrics.last_encoding_latency_ms = latency_ms.max(0.0);
                metrics.max_encoding_latency_ms = metrics
                    .max_encoding_latency_ms
                    .max(metrics.last_encoding_latency_ms);
                let count = metrics.encoded_frames as f32;
                metrics.encoding_latency_ms = (metrics.encoding_latency_ms * (count - 1.0)
                    + metrics.last_encoding_latency_ms)
                    / count;
                metrics.encoded_fps = metrics.encoded_frames as f32 / elapsed_secs.max(0.001);
            }
            if tag.kind == FlvTagKind::Audio && !tag.sequence_header {
                metrics.last_audio_timestamp_ms = Some(tag.timestamp_ms as u64);
                metrics.encoded_audio_tags = metrics.encoded_audio_tags.saturating_add(1);
            }
            metrics.measured_video_kbps =
                video_total as f32 * 8.0 / 1000.0 / elapsed_secs.max(0.001);
            metrics.measured_audio_kbps =
                audio_total as f32 * 8.0 / 1000.0 / elapsed_secs.max(0.001);
            metrics.measured_total_kbps = metrics.measured_video_kbps + metrics.measured_audio_kbps;
        }

        let mut guard = self
            .state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if guard.closed {
            return;
        }
        match tag.kind {
            FlvTagKind::Script => {
                if let Some(slot) = guard.script_tags.last_mut() {
                    *slot = tag.raw.clone();
                } else {
                    guard.script_tags.push(tag.raw.clone());
                }
            }
            FlvTagKind::Video if tag.sequence_header => {
                guard.video_seq = Some(tag.raw.clone());
            }
            FlvTagKind::Audio if tag.sequence_header => {
                guard.audio_seq = Some(tag.raw.clone());
            }
            _ => {}
        }
        if Self::is_ready(&guard) {
            self.changed.notify_all();
        }
        let mut remove = Vec::new();
        let mut overflow_events = Vec::new();
        for (id, consumer) in guard.consumers.iter_mut() {
            if consumer.awaiting_keyframe {
                if tag.kind == FlvTagKind::Video && tag.keyframe {
                    consumer.awaiting_keyframe = false;
                } else {
                    continue;
                }
            }
            consumer.queue.on_enqueue();
            match consumer.sender.try_send(tag.raw.clone()) {
                Ok(()) => {}
                Err(TrySendError::Full(_)) => {
                    consumer.queue.on_dequeue();
                    consumer.queue.dropped_tags.fetch_add(1, Ordering::Relaxed);
                    consumer.stop.store(true, Ordering::Release);
                    remove.push(*id);
                    overflow_events.push((*id, consumer.owner.clone(), consumer.queue.clone()));
                }
                Err(TrySendError::Disconnected(_)) => {
                    consumer.queue.on_dequeue();
                    remove.push(*id);
                }
            }
        }
        for id in remove {
            guard.consumers.remove(&id);
        }
        drop(guard);
        for (id, owner, queue) in overflow_events {
            let _ = self.events.send(ControllerMessage::ConsumerBackpressure {
                id,
                owner,
                depth: queue.depth(),
                capacity: queue.capacity_tags,
                queue,
            });
        }
    }
}

/// FFmpeg capability discovery with real synthetic probes.
pub fn detect_capabilities(ffmpeg_path: &str, now_ms: u64) -> EncoderCapabilities {
    let mut capabilities = EncoderCapabilities {
        ffmpeg_path: ffmpeg_path.to_string(),
        detected_at_ms: now_ms,
        ..EncoderCapabilities::default()
    };
    let version = Command::new(ffmpeg_path).arg("-version").output();
    match version {
        Ok(output) if output.status.success() => {
            let text = String::from_utf8_lossy(&output.stdout);
            capabilities.ffmpeg_version =
                text.lines().next().unwrap_or_default().trim().to_string();
        }
        Ok(output) => {
            capabilities.error = Some(format!(
                "ffmpeg -version exited with code {}",
                output.status.code().unwrap_or(-1)
            ));
            return capabilities;
        }
        Err(error) => {
            capabilities.error = Some(format!("ffmpeg unavailable: {error}"));
            return capabilities;
        }
    }
    let encoders_list = Command::new(ffmpeg_path)
        .args(["-hide_banner", "-encoders"])
        .output();
    let encoders_text = match encoders_list {
        Ok(output) if output.status.success() => {
            String::from_utf8_lossy(&output.stdout).into_owned()
        }
        _ => {
            capabilities.error = Some("could not query ffmpeg encoder list".into());
            return capabilities;
        }
    };
    capabilities.audio_encoders = encoders_text
        .lines()
        .filter_map(|line| {
            let mut parts = line.split_whitespace();
            let descriptor = parts.next()?;
            let name = parts.next()?;
            if descriptor.contains('A') && (name == "aac" || name.starts_with("libfdk_aac")) {
                Some(name.to_string())
            } else {
                None
            }
        })
        .collect();
    for kind in EncoderKind::ALL {
        let listed = encoders_text.lines().any(|line| {
            line.split_whitespace()
                .nth(1)
                .is_some_and(|name| name == kind.id())
        });
        let hardware = kind != EncoderKind::LibX264;
        let capability = if listed {
            let (input_args, output_args) = encoder_probe_arguments(kind);
            match probe_encoder(
                ffmpeg_path,
                kind.id(),
                &input_args,
                &output_args,
                Duration::from_millis(3_500),
            ) {
                Ok(()) => EncoderCapability {
                    kind,
                    available: true,
                    hardware,
                    reason: None,
                },
                Err(reason) => EncoderCapability {
                    kind,
                    available: false,
                    hardware,
                    reason: Some(reason),
                },
            }
        } else {
            EncoderCapability {
                kind,
                available: false,
                hardware,
                reason: Some("not reported by ffmpeg -encoders".into()),
            }
        };
        capabilities.video_encoders.push(capability);
    }
    capabilities
}

fn encoder_probe_arguments(kind: EncoderKind) -> (Vec<String>, Vec<String>) {
    match kind {
        EncoderKind::LibX264 => (
            Vec::new(),
            vec![
                "-preset".into(),
                "ultrafast".into(),
                "-tune".into(),
                "zerolatency".into(),
                "-pix_fmt".into(),
                "yuv420p".into(),
            ],
        ),
        EncoderKind::H264Nvenc => (
            Vec::new(),
            vec![
                "-preset".into(),
                "p1".into(),
                "-pix_fmt".into(),
                "yuv420p".into(),
            ],
        ),
        EncoderKind::H264Qsv => (
            Vec::new(),
            vec![
                "-preset".into(),
                "veryfast".into(),
                "-pix_fmt".into(),
                "nv12".into(),
            ],
        ),
        EncoderKind::H264Vaapi => (
            vec!["-vaapi_device".into(), "/dev/dri/renderD128".into()],
            vec!["-vf".into(), "format=nv12,hwupload".into()],
        ),
    }
}

fn x264_preset(preset: EncoderPreset) -> &'static str {
    match preset {
        EncoderPreset::Low => "ultrafast",
        EncoderPreset::Standard => "veryfast",
        EncoderPreset::High => "medium",
        EncoderPreset::Custom => "medium",
    }
}

fn hardware_preset(preset: EncoderPreset) -> &'static str {
    match preset {
        EncoderPreset::Low => "p1",
        EncoderPreset::Standard => "p4",
        EncoderPreset::High => "p5",
        EncoderPreset::Custom => "p4",
    }
}

fn build_encoder_command(
    ffmpeg_path: &str,
    profile: &EncoderProfile,
    actual: EncoderKind,
    video_fifo: &Path,
    audio_fifo: &Path,
) -> Command {
    let (input_args, _) = encoder_probe_arguments(actual);
    let mut command = Command::new(ffmpeg_path);
    command.args(["-hide_banner", "-loglevel", "error", "-nostdin"]);
    for arg in input_args {
        command.arg(arg);
    }
    command
        .args([
            "-probesize",
            "32",
            "-analyzeduration",
            "0",
            "-f",
            "rawvideo",
            "-pix_fmt",
            "rgba",
            "-video_size",
            &format!("{}x{}", profile.width, profile.height),
            "-framerate",
            &profile.fps.to_string(),
            "-i",
        ])
        .arg(video_fifo)
        .args([
            "-probesize",
            "32",
            "-analyzeduration",
            "0",
            "-f",
            "f32le",
            "-ar",
            "48000",
            "-ac",
            "2",
            "-i",
        ])
        .arg(audio_fifo)
        .args(["-map", "0:v:0", "-map", "1:a:0"]);
    let gop = profile.gop_frames().to_string();
    let bitrate = format!("{}k", profile.video_bitrate_kbps);
    let maxrate = format!("{}k", profile.video_bitrate_kbps);
    let bufsize = format!("{}k", profile.video_bitrate_kbps.saturating_mul(2));
    match actual {
        EncoderKind::LibX264 => {
            command.args([
                "-c:v",
                "libx264",
                "-preset",
                x264_preset(profile.preset),
                "-tune",
                "zerolatency",
                "-profile:v",
                "main",
                "-pix_fmt",
                "yuv420p",
                "-g",
                &gop,
                "-keyint_min",
                &gop,
                "-sc_threshold",
                "0",
                "-b:v",
                &bitrate,
                "-maxrate",
                &maxrate,
                "-bufsize",
                &bufsize,
            ]);
        }
        EncoderKind::H264Nvenc => {
            command.args([
                "-c:v",
                "h264_nvenc",
                "-preset",
                hardware_preset(profile.preset),
                "-profile:v",
                "main",
                "-pix_fmt",
                "yuv420p",
                "-g",
                &gop,
                "-b:v",
                &bitrate,
                "-maxrate",
                &maxrate,
                "-bufsize",
                &bufsize,
                "-rc",
                "cbr",
            ]);
        }
        EncoderKind::H264Qsv => {
            command.args([
                "-c:v", "h264_qsv", "-preset", "veryfast", "-pix_fmt", "nv12", "-g", &gop, "-b:v",
                &bitrate, "-maxrate", &maxrate, "-bufsize", &bufsize,
            ]);
        }
        EncoderKind::H264Vaapi => {
            command.args([
                "-vf",
                "format=nv12,hwupload",
                "-c:v",
                "h264_vaapi",
                "-g",
                &gop,
                "-b:v",
                &bitrate,
                "-maxrate",
                &maxrate,
                "-bufsize",
                &bufsize,
            ]);
        }
    }
    command
        .args([
            "-c:a",
            "aac",
            "-b:a",
            &format!("{}k", profile.audio_bitrate_kbps),
            "-ar",
            &profile.audio_sample_rate.to_string(),
            "-ac",
            &profile.audio_channels.to_string(),
            "-f",
            "flv",
            "-flvflags",
            "no_duration_filesize",
            "pipe:1",
        ])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    command
}

#[cfg(test)]
pub(crate) fn build_encoder_command_for_test(
    ffmpeg_path: &str,
    profile: &EncoderProfile,
    actual: EncoderKind,
    video_fifo: &Path,
    audio_fifo: &Path,
) -> Command {
    build_encoder_command(ffmpeg_path, profile, actual, video_fifo, audio_fifo)
}

static FIFO_COUNTER: AtomicU64 = AtomicU64::new(1);

struct FifoDir {
    dir: PathBuf,
    video: PathBuf,
    audio: PathBuf,
}

impl FifoDir {
    fn create() -> Result<Self, String> {
        let id = FIFO_COUNTER.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!(
            "broadcast-native-enc-{}-{}",
            std::process::id(),
            id
        ));
        std::fs::create_dir_all(&dir)
            .map_err(|error| format!("could not create encoder pipe directory: {error}"))?;
        #[cfg(unix)]
        unsafe {
            use std::ffi::CString;
            if let Ok(c_path) = CString::new(dir.to_string_lossy().as_bytes()) {
                libc::chmod(c_path.as_ptr(), 0o700);
            }
        }
        let video = dir.join("video.fifo");
        let audio = dir.join("audio.fifo");
        if let Err(error) = create_fifo(&video).and_then(|_| create_fifo(&audio)) {
            let _ = std::fs::remove_dir_all(&dir);
            return Err(error);
        }
        Ok(Self { dir, video, audio })
    }

    fn cleanup(self) {
        let _ = std::fs::remove_file(&self.video);
        let _ = std::fs::remove_file(&self.audio);
        let _ = std::fs::remove_dir(&self.dir);
    }
}

struct EncoderControl {
    pid: u32,
    stop: Arc<AtomicBool>,
    exit: Arc<ExitSlot>,
    joins: Vec<JoinHandle<()>>,
}

/// Owns one FFmpeg encoder process, its raw-input feeders and FLV fan-out.
pub struct SharedEncoder {
    pub profile: EncoderProfile,
    pub active_encoder: EncoderKind,
    pub fallback_note: Option<String>,
    pub fanout: Arc<EncoderFanout>,
    pub metrics: Arc<EncoderRuntimeMetrics>,
    pub session_start: Instant,
    fifo_dir: Option<FifoDir>,
    control: Option<EncoderControl>,
}

impl SharedEncoder {
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn start(
        profile: EncoderProfile,
        capabilities: &EncoderCapabilities,
        hub: Arc<ProgrammeInputHub>,
        audio_ring: Arc<PcmRing>,
        config: &BroadcastEngineConfig,
        events: Sender<ControllerMessage>,
    ) -> Result<Self, String> {
        let (actual, fallback_note) = capabilities.best_for(profile.encoder);
        let usable = capabilities
            .video_encoders
            .iter()
            .any(|capability| capability.kind == actual && capability.available);
        if !usable {
            return Err(format!(
                "No usable H.264 encoder is available in FFmpeg (requested {}: {}).",
                profile.encoder.label(),
                capabilities
                    .error
                    .clone()
                    .unwrap_or_else(|| "probe failed".into())
            ));
        }
        let fifo = FifoDir::create()?;
        let command = build_encoder_command(
            &config.ffmpeg_path,
            &profile,
            actual,
            &fifo.video,
            &fifo.audio,
        );
        let mut child = match spawn_supervised(command) {
            Ok(child) => child,
            Err(error) => {
                fifo.cleanup();
                return Err(format!("could not start FFmpeg encoder: {error}"));
            }
        };
        let pid = child.id();
        let stdout = match child.stdout.take() {
            Some(stdout) => stdout,
            None => {
                crate::broadcast_engine::supervisor::kill_process_group(pid, libc::SIGKILL);
                let _ = child.wait();
                fifo.cleanup();
                return Err("encoder stdout unavailable".into());
            }
        };
        let stderr = match child.stderr.take() {
            Some(stderr) => stderr,
            None => {
                crate::broadcast_engine::supervisor::kill_process_group(pid, libc::SIGKILL);
                let _ = child.wait();
                fifo.cleanup();
                return Err("encoder stderr unavailable".into());
            }
        };

        let initial_metrics = EncoderMetricsSnapshot {
            profile_key: profile.key_label(),
            requested_encoder: profile.encoder,
            active_encoder: actual,
            fallback_note: fallback_note.clone(),
            video_codec: "h264".into(),
            audio_codec: "aac".into(),
            resolution: format!("{}x{}", profile.width, profile.height),
            fps: profile.fps,
            target_video_bitrate_kbps: profile.video_bitrate_kbps,
            current_video_bitrate_kbps: profile.video_bitrate_kbps,
            audio_bitrate_kbps: profile.audio_bitrate_kbps,
            audio_sample_rate: profile.audio_sample_rate,
            audio_channels: profile.audio_channels,
            adaptive_bitrate_enabled: profile.adaptive_bitrate,
            active: true,
            ..EncoderMetricsSnapshot::default()
        };
        let metrics = Arc::new(EncoderRuntimeMetrics::new(initial_metrics));
        let fanout = Arc::new(EncoderFanout::new(metrics.clone(), events.clone()));
        let stop = Arc::new(AtomicBool::new(false));
        let exit = Arc::new(ExitSlot::new());
        let session_start = Instant::now();

        let mut joins = Vec::new();
        // Waiter thread reaps the child and notifies the controller.
        {
            let exit = exit.clone();
            let metrics = metrics.clone();
            let events = events.clone();
            let profile_for_event = profile.clone();
            let stop_flag = stop.clone();
            joins.push(
                thread::Builder::new()
                    .name("broadcast-encoder-waiter".into())
                    .spawn(move || {
                        let result = child.wait();
                        let exit_info = match result {
                            Ok(status) => status_to_exit(status),
                            Err(_) => ExitInfo {
                                success: false,
                                code: None,
                            },
                        };
                        if !exit_info.success && !stop_flag.load(Ordering::Acquire) {
                            let message = format!(
                                "FFmpeg encoder exited unexpectedly (code {:?})",
                                exit_info.code
                            );
                            metrics.record_error(message.clone());
                            let _ = events.send(ControllerMessage::EncoderExited {
                                profile: profile_for_event,
                                exit: exit_info,
                                error: Some(message),
                                metrics: metrics.clone(),
                            });
                        } else {
                            let _ = events.send(ControllerMessage::EncoderExited {
                                profile: profile_for_event,
                                exit: exit_info,
                                error: None,
                                metrics: metrics.clone(),
                            });
                        }
                        if let Ok(mut guard) = metrics.snapshot.lock() {
                            guard.active = false;
                        }
                        exit.set(exit_info);
                    })
                    .map_err(|error| format!("could not spawn encoder waiter: {error}"))?,
            );
        }
        // Encoder stderr log reader (bounded by metrics error deque).
        {
            let metrics = metrics.clone();
            joins.push(
                thread::Builder::new()
                    .name("broadcast-encoder-stderr".into())
                    .spawn(move || {
                        let reader = BufReader::new(stderr);
                        for line in reader.lines().map_while(Result::ok) {
                            let line = redact_secret(&line, None);
                            if !line.trim().is_empty() {
                                metrics.record_error(line);
                            }
                        }
                    })
                    .map_err(|error| format!("could not spawn encoder stderr reader: {error}"))?,
            );
        }
        // FLV parser/fan-out thread.
        {
            let fanout = fanout.clone();
            let metrics = metrics.clone();
            joins.push(
                thread::Builder::new()
                    .name("broadcast-encoder-flv".into())
                    .spawn(move || {
                        let mut parser = FlvParser::new(stdout);
                        match parser.read_header() {
                            Ok(header) => fanout.set_header(header),
                            Err(error) => {
                                let message = redact_secret(
                                    &format!("encoder FLV header failed: {error}"),
                                    None,
                                );
                                metrics.record_error(message.clone());
                                fanout.notify_failed(message);
                                return;
                            }
                        }
                        loop {
                            match parser.next_tag() {
                                Ok(Some(tag)) => fanout.process_tag(tag, session_start),
                                Ok(None) => break,
                                Err(error) => {
                                    let message = redact_secret(
                                        &format!("encoder FLV parse failed: {error}"),
                                        None,
                                    );
                                    metrics.record_error(message.clone());
                                    fanout.notify_failed(message);
                                    break;
                                }
                            }
                        }
                    })
                    .map_err(|error| format!("could not spawn encoder FLV parser: {error}"))?,
            );
        }
        // Raw video feeder.
        {
            let profile = profile.clone();
            let hub = hub.clone();
            let path = fifo.video.clone();
            let stop = stop.clone();
            let exit = exit.clone();
            let metrics = metrics.clone();
            joins.push(
                thread::Builder::new()
                    .name("broadcast-encoder-video".into())
                    .spawn(move || {
                        if let Err(error) = video_feeder(
                            &profile,
                            &hub,
                            &path,
                            &stop,
                            &exit,
                            &metrics,
                            session_start,
                        ) {
                            if !stop.load(Ordering::Acquire) && !exit.is_exited() {
                                metrics.record_error(error);
                            }
                        }
                    })
                    .map_err(|error| format!("could not spawn video feeder: {error}"))?,
            );
        }
        // Raw audio feeder.
        {
            let path = fifo.audio.clone();
            let stop = stop.clone();
            let exit = exit.clone();
            let metrics = metrics.clone();
            let audio_ring = audio_ring.clone();
            joins.push(
                thread::Builder::new()
                    .name("broadcast-encoder-audio".into())
                    .spawn(move || {
                        if let Err(error) =
                            audio_feeder(&path, &audio_ring, &stop, &exit, &metrics, session_start)
                        {
                            if !stop.load(Ordering::Acquire) && !exit.is_exited() {
                                metrics.record_error(error);
                            }
                        }
                    })
                    .map_err(|error| format!("could not spawn audio feeder: {error}"))?,
            );
        }

        let reader_ready = fanout.wait_ready(
            Duration::from_millis(config.encoder_ready_timeout_ms),
            &stop,
            &exit,
        );
        if let Err(error) = reader_ready {
            metrics.record_error(error.clone());
            stop.store(true, Ordering::Release);
            fanout.close();
            terminate_and_wait(
                pid,
                &exit,
                Duration::from_millis(800),
                Duration::from_millis(1200),
            );
            for handle in joins {
                let _ = handle.join();
            }
            fifo.cleanup();
            return Err(error);
        }

        Ok(Self {
            profile,
            active_encoder: actual,
            fallback_note,
            fanout,
            metrics,
            session_start,
            fifo_dir: Some(fifo),
            control: Some(EncoderControl {
                pid,
                stop,
                exit,
                joins,
            }),
        })
    }

    pub fn metrics_arc(&self) -> Arc<EncoderRuntimeMetrics> {
        self.metrics.clone()
    }

    pub fn stop(&mut self) {
        let Some(mut control) = self.control.take() else {
            return;
        };
        control.stop.store(true, Ordering::Release);
        self.fanout.close();
        terminate_and_wait(
            control.pid,
            &control.exit,
            Duration::from_millis(800),
            Duration::from_millis(1200),
        );
        for handle in control.joins.drain(..) {
            let _ = handle.join();
        }
        if let Some(fifo) = self.fifo_dir.take() {
            fifo.cleanup();
        }
        if let Ok(mut guard) = self.metrics.snapshot.lock() {
            guard.active = false;
        }
    }
}

impl Drop for SharedEncoder {
    fn drop(&mut self) {
        self.stop();
    }
}

fn fifo_open_guard(error: &str) -> &str {
    error
}

fn video_feeder(
    profile: &EncoderProfile,
    hub: &ProgrammeInputHub,
    path: &Path,
    stop: &AtomicBool,
    exit: &ExitSlot,
    metrics: &Arc<EncoderRuntimeMetrics>,
    session_start: Instant,
) -> Result<(), String> {
    let writer =
        FifoWriter::open(path, stop, exit).map_err(|error| fifo_open_guard(&error).to_string())?;
    let width = profile.width.max(1);
    let height = profile.height.max(1);
    let expected = width as usize * height as usize * 4;
    let black = vec![0u8; expected];
    let mut scaled = Vec::new();
    let mut last_frame: Option<Arc<ProgrammeVideoFrame>> = None;
    let mut last_sequence: Option<u64> = None;
    let mut last_scaled_sequence: Option<u64> = None;
    let mut frame_index = 0u64;
    let fps = profile.fps.max(1) as f64;
    loop {
        if stop.load(Ordering::Acquire) || exit.is_exited() {
            break;
        }
        let deadline = session_start + Duration::from_secs_f64(frame_index as f64 / fps);
        loop {
            if stop.load(Ordering::Acquire) || exit.is_exited() {
                return Ok(());
            }
            let now = Instant::now();
            if now >= deadline {
                break;
            }
            thread::sleep((deadline - now).min(Duration::from_millis(5)));
        }
        let new_frame = hub.latest_video();
        let frame = new_frame.clone().or_else(|| last_frame.clone());
        let mut duplicated = false;
        let mut source_dropped = 0u64;
        if let Some(frame) = &frame {
            match last_sequence {
                Some(previous) if frame.sequence == previous => duplicated = true,
                Some(previous) if frame.sequence > previous + 1 => {
                    source_dropped = frame.sequence - previous - 1;
                }
                _ => {}
            }
            last_sequence = Some(frame.sequence);
            last_frame = Some(frame.clone());
        } else {
            duplicated = last_frame.is_some();
        }
        if let Some(frame) = &frame {
            if frame.width == width && frame.height == height && frame.rgba.len() == expected {
                writer.write_all(&frame.rgba, stop, exit)?;
            } else {
                if last_scaled_sequence != Some(frame.sequence) || scaled.len() != expected {
                    scaled.resize(expected, 0);
                    scale_rgba_nearest(
                        &frame.rgba,
                        frame.width,
                        frame.height,
                        &mut scaled,
                        width,
                        height,
                    );
                    last_scaled_sequence = Some(frame.sequence);
                }
                writer.write_all(&scaled, stop, exit)?;
            }
        } else {
            writer.write_all(&black, stop, exit)?;
        }
        let lag_ms = Instant::now()
            .saturating_duration_since(deadline)
            .as_secs_f32()
            * 1000.0;
        {
            let mut guard = metrics
                .snapshot
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            guard.feeder_frames_written = guard.feeder_frames_written.saturating_add(1);
            if duplicated {
                guard.feeder_duplicated_frames = guard.feeder_duplicated_frames.saturating_add(1);
            }
            guard.source_dropped_frames =
                guard.source_dropped_frames.saturating_add(source_dropped);
            guard.feeder_lag_ms = guard.feeder_lag_ms * 0.8 + lag_ms * 0.2;
        }
        frame_index = frame_index.saturating_add(1);
    }
    Ok(())
}

fn audio_feeder(
    path: &Path,
    ring: &Arc<PcmRing>,
    stop: &AtomicBool,
    exit: &ExitSlot,
    metrics: &Arc<EncoderRuntimeMetrics>,
    session_start: Instant,
) -> Result<(), String> {
    let writer = FifoWriter::open(path, stop, exit)?;
    let mut float_buffer = vec![0.0f32; 2048];
    let mut byte_buffer: Vec<u8> = Vec::with_capacity(2048 * 4);
    let mut written_samples = 0u64;
    // Prefill two 10 ms blocks so the encoder never waits at startup while the
    // Phase 3 mixer's first block arrives.
    let initial_samples = 960u64;
    loop {
        if stop.load(Ordering::Acquire) || exit.is_exited() {
            break;
        }
        let elapsed_us = session_start.elapsed().as_micros() as u64;
        let target_frames = elapsed_us.saturating_mul(48_000) / 1_000_000;
        let target_samples = target_frames.saturating_mul(2) + initial_samples;
        while written_samples < target_samples {
            if stop.load(Ordering::Acquire) || exit.is_exited() {
                return Ok(());
            }
            let needed = ((target_samples - written_samples) as usize).min(float_buffer.len());
            let got = ring.pop_slice(&mut float_buffer[..needed]);
            let pad = needed.saturating_sub(got);
            if pad > 0 {
                float_buffer[got..needed].fill(0.0);
            }
            byte_buffer.clear();
            for sample in &float_buffer[..needed] {
                byte_buffer.extend_from_slice(&sample.to_le_bytes());
            }
            writer.write_all(&byte_buffer, stop, exit)?;
            written_samples = written_samples.saturating_add(needed as u64);
            if pad > 0 {
                let mut guard = metrics
                    .snapshot
                    .lock()
                    .unwrap_or_else(|poisoned| poisoned.into_inner());
                guard.audio_underruns = guard.audio_underruns.saturating_add(pad as u64 / 2);
            }
        }
        thread::sleep(Duration::from_millis(4));
    }
    Ok(())
}

fn scale_rgba_nearest(src: &[u8], src_w: u32, src_h: u32, dst: &mut [u8], dst_w: u32, dst_h: u32) {
    if src_w == 0 || src_h == 0 || dst_w == 0 || dst_h == 0 {
        return;
    }
    let sw = src_w as usize;
    let sh = src_h as usize;
    let dw = dst_w as usize;
    let dh = dst_h as usize;
    if src.len() < sw * sh * 4 || dst.len() < dw * dh * 4 {
        return;
    }
    for y in 0..dh {
        let sy = (y * sh / dh).min(sh - 1);
        for x in 0..dw {
            let sx = (x * sw / dw).min(sw - 1);
            let src_idx = (sy * sw + sx) * 4;
            let dst_idx = (y * dw + x) * 4;
            dst[dst_idx..dst_idx + 4].copy_from_slice(&src[src_idx..src_idx + 4]);
        }
    }
}

/// Fans the single Phase 3 Programme audio ring out to one bounded subscriber
/// ring per active encoder profile. One slow encoder cannot block the mixer or
/// other profiles; its own subscriber ring simply counts overruns.
pub struct AudioDistributor {
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
    subscribers: Arc<Mutex<HashMap<u64, Arc<PcmRing>>>>,
    next_id: Arc<AtomicU64>,
    sink: Arc<crate::broadcast_engine::hub::ProgrammeAudioSink>,
}

impl AudioDistributor {
    pub fn start(sink: Arc<crate::broadcast_engine::hub::ProgrammeAudioSink>) -> Self {
        sink.set_active(true);
        let stop = Arc::new(AtomicBool::new(false));
        let subscribers: Arc<Mutex<HashMap<u64, Arc<PcmRing>>>> =
            Arc::new(Mutex::new(HashMap::new()));
        let next_id = Arc::new(AtomicU64::new(1));
        let thread_stop = stop.clone();
        let thread_subscribers = subscribers.clone();
        let thread_sink = sink.clone();
        let thread = thread::Builder::new()
            .name("broadcast-audio-distributor".into())
            .spawn(move || {
                let source_ring = thread_sink.ring();
                let mut buffer = vec![0.0f32; 4096];
                while !thread_stop.load(Ordering::Acquire) {
                    let available = source_ring.used();
                    if available == 0 {
                        thread::sleep(Duration::from_millis(3));
                        continue;
                    }
                    let guard = thread_subscribers
                        .lock()
                        .unwrap_or_else(|poisoned| poisoned.into_inner());
                    if guard.is_empty() {
                        source_ring.clear();
                    } else {
                        let take = available.min(buffer.len());
                        let got = source_ring.pop_slice(&mut buffer[..take]);
                        for ring in guard.values() {
                            ring.push_slice(&buffer[..got]);
                        }
                    }
                    drop(guard);
                    thread::sleep(Duration::from_millis(2));
                }
            })
            .ok();
        Self {
            stop,
            thread,
            subscribers,
            next_id,
            sink,
        }
    }

    pub fn register(&self) -> (u64, Arc<PcmRing>) {
        let id = self.next_id.fetch_add(1, Ordering::Relaxed);
        let ring = Arc::new(PcmRing::with_duration(48_000, 2, 3_000));
        self.subscribers
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .insert(id, ring.clone());
        (id, ring)
    }

    pub fn unregister(&self, id: u64) {
        self.subscribers
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .remove(&id);
    }

    pub fn stop(&mut self) {
        self.stop.store(true, Ordering::Release);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
        self.sink.set_active(false);
    }
}

impl Drop for AudioDistributor {
    fn drop(&mut self) {
        self.stop();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::broadcast_engine::model::EncoderProfile;
    use crate::config::OutputSettings;

    #[test]
    fn encoder_profile_builds_distinct_keys_and_overrides() {
        let settings = OutputSettings::default();
        let base = EncoderProfile::from_settings(&settings).unwrap();
        let mut overrides = crate::config::DestinationOverrides::default();
        overrides.video_bitrate_kbps = Some(2500);
        let custom = EncoderProfile::for_destination(&settings, &overrides).unwrap();
        assert_ne!(base.key_label(), custom.key_label());
        assert_eq!(custom.video_bitrate_kbps, 2500);
        let high = EncoderProfile::for_recording(&settings, true).unwrap();
        assert!(!high.adaptive_bitrate);
    }

    fn tag_bytes(tag_type: u8, timestamp_ms: u32, payload: &[u8]) -> Arc<[u8]> {
        let mut raw = Vec::new();
        raw.push(tag_type);
        let len = payload.len() as u32;
        raw.extend_from_slice(&len.to_be_bytes()[1..]);
        raw.extend_from_slice(&timestamp_ms.to_be_bytes()[1..]);
        raw.push((timestamp_ms >> 24) as u8);
        raw.extend_from_slice(&[0, 0, 0]);
        raw.extend_from_slice(payload);
        raw.extend_from_slice(&((payload.len() + 11) as u32).to_be_bytes());
        Arc::from(raw.into_boxed_slice())
    }

    fn make_tag(kind: FlvTagKind, ts: u32, payload: &[u8], keyframe: bool, seq: bool) -> FlvTag {
        FlvTag {
            kind,
            timestamp_ms: ts,
            keyframe,
            sequence_header: seq,
            raw: tag_bytes(
                match kind {
                    FlvTagKind::Audio => 8,
                    FlvTagKind::Video => 9,
                    FlvTagKind::Script => 18,
                    FlvTagKind::Other(v) => v,
                },
                ts,
                payload,
            ),
            payload_len: payload.len(),
        }
    }

    #[test]
    fn fanout_drops_only_slow_consumer_and_keeps_healthy_consumer() {
        let metrics = Arc::new(EncoderRuntimeMetrics::new(EncoderMetricsSnapshot::default()));
        let (event_tx, event_rx) = mpsc::channel();
        let fanout = EncoderFanout::new(metrics, event_tx);
        let session_start = Instant::now();
        fanout.set_header(Arc::from(vec![b'F'; 13].into_boxed_slice()));
        fanout.process_tag(
            make_tag(FlvTagKind::Script, 0, &[2, 0, 0], false, false),
            session_start,
        );
        fanout.process_tag(
            make_tag(FlvTagKind::Video, 0, &[0x17, 0x00, 0x00], false, true),
            session_start,
        );
        fanout.process_tag(
            make_tag(FlvTagKind::Audio, 0, &[0xaf, 0x00, 0x00], false, true),
            session_start,
        );
        let slow = fanout
            .register_consumer(ConsumerOwner::Destination("slow".into()), 1)
            .unwrap();
        let healthy = fanout
            .register_consumer(ConsumerOwner::Destination("healthy".into()), 16)
            .unwrap();
        let keyframe = make_tag(FlvTagKind::Video, 0, &[0x17, 0x01, 0x00], true, false);
        let keyframe_len = keyframe.raw.len();
        let inter = make_tag(FlvTagKind::Video, 33, &[0x27, 0x01, 0x00], false, false);
        let inter2 = make_tag(FlvTagKind::Video, 66, &[0x27, 0x01, 0x00], false, false);
        let inter3 = make_tag(FlvTagKind::Video, 100, &[0x27, 0x01, 0x00], false, false);
        fanout.process_tag(keyframe, session_start);
        fanout.process_tag(inter, session_start);
        fanout.process_tag(inter2, session_start);
        fanout.process_tag(inter3, session_start);
        // Healthy consumer receives all four tags in order.
        let mut healthy_tags = Vec::new();
        while let Ok(tag) = healthy.receiver.try_recv() {
            healthy_tags.push(tag);
        }
        assert_eq!(healthy_tags.len(), 4);
        assert_eq!(healthy_tags[0].len(), keyframe_len);
        // Slow consumer queue capacity 1 overflowed; fanout removed it and
        // emitted a backpressure event for the controller.
        let mut saw_backpressure = false;
        while let Ok(event) = event_rx.try_recv() {
            if let ControllerMessage::ConsumerBackpressure { owner, .. } = event {
                saw_backpressure = true;
                assert_eq!(owner, ConsumerOwner::Destination("slow".into()));
            }
        }
        assert!(saw_backpressure);
        assert!(slow.stop.load(Ordering::Relaxed));
        assert_eq!(fast_consumer_count(&fanout), 1);
    }

    fn fast_consumer_count(fanout: &EncoderFanout) -> usize {
        fanout.consumer_count()
    }

    #[test]
    fn scale_rgba_nearest_handles_resolution_change() {
        let src = vec![
            255, 0, 0, 255, 0, 255, 0, 255, // 2x1 red, green
        ];
        let mut dst = vec![0u8; 4 * 2 * 4];
        scale_rgba_nearest(&src, 2, 1, &mut dst, 4, 2);
        assert_eq!(&dst[0..4], &[255, 0, 0, 255]);
        assert_eq!(&dst[8..12], &[0, 255, 0, 255]);
        assert_eq!(&dst[16..20], &[255, 0, 0, 255]);
        assert_eq!(&dst[24..28], &[0, 255, 0, 255]);
    }
}
