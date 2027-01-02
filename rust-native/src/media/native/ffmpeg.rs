//! Local video/audio file decoding through the system `ffprobe`/`ffmpeg`
//! binaries.
//!
//! Phase 3 deliberately keeps this a local file decoder, not a streaming
//! supervision layer: two child processes decode raw RGBA video and 48 kHz
//! stereo PCM audio into bounded rings/frame slots. Both read at native rate
//! with `-re`, preserve media PTS alongside monotonic session timestamps, and
//! support play/pause/stop/seek/loop through [`MediaPlaybackControl`].

use std::io::Read;
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use serde_json::Value;

use crate::media::engine::{
    MediaFileRequest, MediaHandle, MediaPlaybackControl, MediaThreadStatus, MediaTimebase,
    PlaybackState,
};
use crate::media::mixer::{ENGINE_CHANNELS, ENGINE_SAMPLE_RATE, PcmRing};
use crate::media::video::{MediaFrameStore, VideoFrame};

#[derive(Clone, Debug, PartialEq)]
pub struct MediaFileInfo {
    pub path: String,
    pub width: u32,
    pub height: u32,
    pub fps: f64,
    pub duration_ms: u64,
    pub has_video: bool,
    pub has_audio: bool,
    pub sample_rate: u32,
    pub channels: u16,
}

fn parse_rate(value: &str) -> Option<f64> {
    let value = value.trim();
    if value.is_empty() || value == "0/0" {
        return None;
    }
    if let Some((num, den)) = value.split_once('/') {
        let num: f64 = num.parse().ok()?;
        let den: f64 = den.parse().ok()?;
        if den > 0.0 && num > 0.0 {
            Some(num / den)
        } else {
            None
        }
    } else {
        value.parse::<f64>().ok().filter(|rate| *rate > 0.0)
    }
}

/// Probe a local media file with ffprobe and return its video/audio metadata.
pub fn probe_file(path: &str) -> Result<MediaFileInfo, String> {
    let output = Command::new("ffprobe")
        .args([
            "-v",
            "error",
            "-print_format",
            "json",
            "-show_format",
            "-show_streams",
            path,
        ])
        .stdin(Stdio::null())
        .output()
        .map_err(|error| format!("ffprobe is unavailable: {error}"))?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        return Err(format!(
            "ffprobe could not read '{path}': {}",
            stderr.trim().lines().last().unwrap_or("invalid media file")
        ));
    }
    let json: Value = serde_json::from_slice(&output.stdout)
        .map_err(|error| format!("ffprobe returned invalid JSON: {error}"))?;
    let streams = json
        .get("streams")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let mut info = MediaFileInfo {
        path: path.to_string(),
        width: 0,
        height: 0,
        fps: 30.0,
        duration_ms: json
            .get("format")
            .and_then(|format| format.get("duration"))
            .and_then(Value::as_str)
            .and_then(|value| value.parse::<f64>().ok())
            .map(|seconds| (seconds.max(0.0) * 1000.0).round() as u64)
            .unwrap_or(0),
        has_video: false,
        has_audio: false,
        sample_rate: ENGINE_SAMPLE_RATE,
        channels: ENGINE_CHANNELS,
    };
    for stream in streams {
        let codec_type = stream
            .get("codec_type")
            .and_then(Value::as_str)
            .unwrap_or("");
        match codec_type {
            "video" if !info.has_video => {
                let width = stream.get("width").and_then(Value::as_u64).unwrap_or(0) as u32;
                let height = stream.get("height").and_then(Value::as_u64).unwrap_or(0) as u32;
                if width == 0 || height == 0 {
                    continue;
                }
                let fps = stream
                    .get("avg_frame_rate")
                    .and_then(Value::as_str)
                    .and_then(parse_rate)
                    .or_else(|| {
                        stream
                            .get("r_frame_rate")
                            .and_then(Value::as_str)
                            .and_then(parse_rate)
                    })
                    .unwrap_or(30.0);
                info.width = width;
                info.height = height;
                info.fps = fps.clamp(1.0, 240.0);
                info.has_video = true;
                if info.duration_ms == 0 {
                    info.duration_ms = stream
                        .get("duration")
                        .and_then(Value::as_str)
                        .and_then(|value| value.parse::<f64>().ok())
                        .map(|seconds| (seconds.max(0.0) * 1000.0).round() as u64)
                        .unwrap_or(0);
                }
            }
            "audio" if !info.has_audio => {
                info.has_audio = true;
                info.sample_rate = stream
                    .get("sample_rate")
                    .and_then(Value::as_str)
                    .and_then(|value| value.parse::<u32>().ok())
                    .unwrap_or(ENGINE_SAMPLE_RATE);
                info.channels = stream.get("channels").and_then(Value::as_u64).unwrap_or(2) as u16;
            }
            _ => {}
        }
    }
    if !info.has_video && !info.has_audio {
        return Err(format!("'{path}' has no playable video or audio streams."));
    }
    Ok(info)
}

struct PidSet {
    pids: Mutex<Vec<u32>>,
}

impl PidSet {
    fn new() -> Self {
        Self {
            pids: Mutex::new(Vec::new()),
        }
    }

    fn register(&self, pid: u32) {
        self.pids
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .push(pid);
    }

    fn unregister(&self, pid: u32) {
        let mut guard = self
            .pids
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        guard.retain(|existing| *existing != pid);
    }

    fn kill_all(&self) {
        let guard = self
            .pids
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        for pid in guard.iter().copied() {
            #[cfg(unix)]
            unsafe {
                libc::kill(pid as i32, libc::SIGKILL);
            }
            #[cfg(not(unix))]
            let _ = pid;
        }
    }
}

struct ThreadJoin {
    stop: Arc<AtomicBool>,
    pids: Arc<PidSet>,
    threads: Vec<JoinHandle<()>>,
}

impl MediaHandle for ThreadJoin {
    fn stop(&mut self) {
        self.stop.store(true, Ordering::Release);
        self.pids.kill_all();
        for thread in self.threads.drain(..) {
            let _ = thread.join();
        }
    }
}

impl Drop for ThreadJoin {
    fn drop(&mut self) {
        self.stop();
    }
}

fn kill_child(child: &mut Child) {
    let _ = child.kill();
    let _ = child.wait();
}

fn spawn_video_child(path: &str, start_ms: u64, rate: f32) -> Result<Child, String> {
    let mut command = Command::new("ffmpeg");
    command.args(["-hide_banner", "-loglevel", "error", "-nostdin", "-readrate"]);
    command.arg(format!("{:.3}", rate.clamp(0.25, 4.0)));
    if start_ms > 0 {
        command
            .arg("-ss")
            .arg(format!("{:.3}", start_ms as f64 / 1000.0));
    }
    command
        .args([
            "-i", path, "-an", "-sn", "-dn", "-f", "rawvideo", "-pix_fmt", "rgba", "pipe:1",
        ])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    command
        .spawn()
        .map_err(|error| format!("ffmpeg could not start: {error}"))
}

fn spawn_audio_child(path: &str, start_ms: u64, rate: f32) -> Result<Child, String> {
    let mut command = Command::new("ffmpeg");
    command.args(["-hide_banner", "-loglevel", "error", "-nostdin", "-readrate"]);
    command.arg(format!("{:.3}", rate.clamp(0.25, 4.0)));
    if start_ms > 0 {
        command
            .arg("-ss")
            .arg(format!("{:.3}", start_ms as f64 / 1000.0));
    }
    command
        .args([
            "-i",
            path,
            "-vn",
            "-sn",
            "-dn",
            "-f",
            "s16le",
            "-acodec",
            "pcm_s16le",
            "-ac",
            "2",
            "-ar",
            "48000",
            "pipe:1",
        ])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    command
        .spawn()
        .map_err(|error| format!("ffmpeg audio decoder could not start: {error}"))
}

/// Start local-file decoder workers for a media session. Returns before the
/// first frame; frames appear in the shared store and audio in `audio_ring`.
pub fn start_media_workers(request: MediaFileRequest) -> Result<Box<dyn MediaHandle>, String> {
    let key = request.key.clone();
    let info = probe_file(&request.path)?;
    request.control.set_duration_ms(info.duration_ms);
    request.control.set_loop_playback(request.loop_playback);
    let stop = Arc::new(AtomicBool::new(false));
    let pids = Arc::new(PidSet::new());
    let mut threads = Vec::new();
    if info.has_video {
        let stop = stop.clone();
        let pids = pids.clone();
        let control = request.control.clone();
        let store = request.store.clone();
        let status = request.status.clone();
        let timebase = request.timebase;
        let path = request.path.clone();
        let info_clone = info.clone();
        let key_clone = key.clone();
        threads.push(
            thread::Builder::new()
                .name("broadcast-media-video".into())
                .spawn(move || {
                    video_worker(
                        key_clone, path, info_clone, control, store, status, timebase, stop, pids,
                    );
                })
                .map_err(|error| format!("could not spawn video decoder thread: {error}"))?,
        );
    }
    if info.has_audio {
        if let Some(ring) = request.audio_ring.clone() {
            let stop = stop.clone();
            let pids = pids.clone();
            let control = request.control.clone();
            let status = request.status.clone();
            let timebase = request.timebase;
            let path = request.path.clone();
            let has_video = info.has_video;
            threads.push(
                thread::Builder::new()
                    .name("broadcast-media-audio".into())
                    .spawn(move || {
                        audio_worker(path, control, ring, status, timebase, has_video, stop, pids);
                    })
                    .map_err(|error| format!("could not spawn audio decoder thread: {error}"))?,
            );
        }
    }
    if threads.is_empty() {
        request
            .status
            .fail("media file has neither decodable video nor an audio consumer");
        return Err("media file has no decodable tracks".into());
    }
    Ok(Box::new(ThreadJoin {
        stop,
        pids,
        threads,
    }))
}

#[allow(clippy::too_many_arguments)]
fn video_worker(
    key: String,
    path: String,
    info: MediaFileInfo,
    control: Arc<MediaPlaybackControl>,
    store: Arc<MediaFrameStore>,
    status: Arc<MediaThreadStatus>,
    timebase: MediaTimebase,
    stop: Arc<AtomicBool>,
    pids: Arc<PidSet>,
) {
    let frame_bytes = (info.width as usize)
        .saturating_mul(info.height as usize)
        .saturating_mul(4);
    if frame_bytes == 0 {
        status.fail("media file has zero video dimensions");
        return;
    }
    let mut buffer = vec![0u8; frame_bytes];
    while !stop.load(Ordering::Acquire) {
        let snapshot = control.snapshot();
        if snapshot.state != PlaybackState::Playing {
            thread::sleep(Duration::from_millis(10));
            continue;
        }
        let segment = snapshot.segment;
        let start_ms = snapshot.position_ms;
        let playback_rate = snapshot.playback_rate;
        let mut child = match spawn_video_child(&path, start_ms, playback_rate) {
            Ok(child) => child,
            Err(error) => {
                status.fail(error);
                break;
            }
        };
        let pid = child.id();
        pids.register(pid);
        let mut stdout = match child.stdout.take() {
            Some(stdout) => stdout,
            None => {
                status.fail("ffmpeg video pipe unavailable");
                pids.unregister(pid);
                kill_child(&mut child);
                break;
            }
        };
        let mut frame_index = 0u64;
        let mut ended = false;
        loop {
            if stop.load(Ordering::Acquire)
                || control.segment() != segment
                || !control.is_playing()
                || (control.snapshot().playback_rate - playback_rate).abs() > 0.001
            {
                break;
            }
            match stdout.read_exact(&mut buffer) {
                Ok(()) => {}
                Err(_) => {
                    ended = true;
                    break;
                }
            }
            let media_pts_ms =
                start_ms.saturating_add((frame_index as f64 * 1000.0 / info.fps).round() as u64);
            let media_pts_us = media_pts_ms.saturating_mul(1000);
            let frame = VideoFrame {
                width: info.width,
                height: info.height,
                rgba: Arc::from(buffer.clone().into_boxed_slice()),
                timestamp_us: timebase.now_us(),
                media_pts_us: Some(media_pts_us),
                sequence: 0,
            };
            store.publish(&key, frame, 0.0);
            control.update_position_ms(media_pts_ms);
            frame_index += 1;
        }
        pids.unregister(pid);
        if child.try_wait().ok().flatten().is_none() {
            kill_child(&mut child);
        }
        if stop.load(Ordering::Acquire) {
            break;
        }
        if ended && control.segment() == segment && control.is_playing() {
            if control.snapshot().loop_playback {
                control.restart_segment();
            } else {
                control.mark_ended();
            }
        }
    }
    status.finish();
}

#[allow(clippy::too_many_arguments)]
fn audio_worker(
    path: String,
    control: Arc<MediaPlaybackControl>,
    ring: Arc<PcmRing>,
    status: Arc<MediaThreadStatus>,
    _timebase: MediaTimebase,
    has_video: bool,
    stop: Arc<AtomicBool>,
    pids: Arc<PidSet>,
) {
    let mut raw = vec![0u8; 960 * 2 * 2];
    let mut samples = vec![0.0f32; 960 * 2];
    while !stop.load(Ordering::Acquire) {
        let snapshot = control.snapshot();
        if snapshot.state != PlaybackState::Playing {
            thread::sleep(Duration::from_millis(10));
            continue;
        }
        let segment = snapshot.segment;
        let start_ms = snapshot.position_ms;
        let playback_rate = snapshot.playback_rate;
        let mut child = match spawn_audio_child(&path, start_ms, playback_rate) {
            Ok(child) => child,
            Err(error) => {
                status.fail(error);
                break;
            }
        };
        let pid = child.id();
        pids.register(pid);
        let mut stdout = match child.stdout.take() {
            Some(stdout) => stdout,
            None => {
                status.fail("ffmpeg audio pipe unavailable");
                pids.unregister(pid);
                kill_child(&mut child);
                break;
            }
        };
        let mut position_ms = start_ms;
        let mut ended = false;
        loop {
            if stop.load(Ordering::Acquire)
                || control.segment() != segment
                || !control.is_playing()
                || (control.snapshot().playback_rate - playback_rate).abs() > 0.001
            {
                break;
            }
            let mut read = 0usize;
            while read < raw.len() {
                match stdout.read(&mut raw[read..]) {
                    Ok(0) => {
                        ended = true;
                        break;
                    }
                    Ok(count) => read += count,
                    Err(_) => {
                        ended = true;
                        break;
                    }
                }
            }
            if ended {
                break;
            }
            let count = read / 4 * 4;
            let sample_count = count / 2;
            let volume = control.snapshot().volume.clamp(0.0, 1.0);
            for index in 0..sample_count {
                let byte = index * 2;
                let value = i16::from_le_bytes([raw[byte], raw[byte + 1]]) as f32 / 32768.0;
                samples[index] = value * volume;
            }
            ring.push_slice(&samples[..sample_count]);
            let frames = sample_count / 2;
            position_ms = position_ms
                .saturating_add((frames as u64 * 1000) / (ENGINE_SAMPLE_RATE as u64).max(1));
            control.update_position_ms(position_ms);
        }
        pids.unregister(pid);
        if child.try_wait().ok().flatten().is_none() {
            kill_child(&mut child);
        }
        if stop.load(Ordering::Acquire) {
            break;
        }
        if ended && control.segment() == segment && control.is_playing() {
            if control.snapshot().loop_playback {
                if has_video {
                    let ended_segment = segment;
                    let deadline = std::time::Instant::now() + Duration::from_secs(1);
                    while !stop.load(Ordering::Acquire)
                        && control.segment() == ended_segment
                        && control.is_playing()
                        && std::time::Instant::now() < deadline
                    {
                        thread::sleep(Duration::from_millis(5));
                    }
                } else {
                    control.restart_segment();
                }
            } else {
                control.mark_ended();
            }
        }
    }
    status.finish();
}
