//! Subprocess supervision for FFmpeg encoders and muxers.
//!
//! Every child is placed in its own process group, receives parent-death
//! cleanup, has stdout/stderr drained on dedicated threads, is terminated with
//! SIGTERM followed by a bounded SIGKILL timeout, and is always reaped. Progress
//! and error text are bounded and sanitized so stream keys never reach logs or
//! diagnostics.

use std::collections::VecDeque;
use std::io::{BufRead, BufReader, Write};
use std::process::{Child, Command, ExitStatus, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU8, AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError};
use std::sync::{Arc, Condvar, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

#[cfg(unix)]
use std::os::unix::process::CommandExt;

pub const CONSUMER_MODE_RUNNING: u8 = 0;
pub const CONSUMER_MODE_GRACEFUL: u8 = 1;
pub const CONSUMER_MODE_ABORT: u8 = 2;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct ExitInfo {
    pub success: bool,
    pub code: Option<i32>,
}

#[derive(Default)]
pub struct ExitSlot {
    state: Mutex<Option<ExitInfo>>,
    changed: Condvar,
}

impl ExitSlot {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn set(&self, info: ExitInfo) {
        let mut guard = self
            .state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        *guard = Some(info);
        self.changed.notify_all();
    }

    pub fn is_exited(&self) -> bool {
        self.state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .is_some()
    }

    pub fn get(&self) -> Option<ExitInfo> {
        *self
            .state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    pub fn wait(&self, timeout: Duration) -> Option<ExitInfo> {
        let deadline = Instant::now() + timeout;
        let mut guard = self
            .state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        loop {
            if let Some(info) = *guard {
                return Some(info);
            }
            let now = Instant::now();
            if now >= deadline {
                return None;
            }
            let (next, _) = self
                .changed
                .wait_timeout(guard, deadline - now)
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            guard = next;
        }
    }
}

/// Configure child process group + parent-death cleanup and spawn it.
pub fn spawn_supervised(mut command: Command) -> std::io::Result<Child> {
    #[cfg(unix)]
    unsafe {
        command.pre_exec(|| {
            libc::setpgid(0, 0);
            #[cfg(target_os = "linux")]
            {
                libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGTERM);
            }
            Ok(())
        });
    }
    command.spawn()
}

pub fn kill_process_group(pid: u32, signal: i32) {
    if pid == 0 {
        return;
    }
    #[cfg(unix)]
    unsafe {
        // Negative pid targets the dedicated process group created above.
        if libc::kill(-(pid as i32), signal) != 0 {
            libc::kill(pid as i32, signal);
        }
    }
    #[cfg(not(unix))]
    {
        let _ = (pid, signal);
    }
}

/// Terminate a supervised process: SIGTERM, bounded wait, then SIGKILL.
pub fn terminate_and_wait(pid: u32, exit: &ExitSlot, grace: Duration, kill_wait: Duration) {
    if exit.is_exited() {
        return;
    }
    kill_process_group(pid, libc::SIGTERM);
    if exit.wait(grace).is_none() {
        kill_process_group(pid, libc::SIGKILL);
        let _ = exit.wait(kill_wait);
    }
}

pub fn status_to_exit(status: ExitStatus) -> ExitInfo {
    ExitInfo {
        success: status.success(),
        code: status.code(),
    }
}

pub fn redact_secret(text: &str, secret: Option<&str>) -> String {
    let mut out = text.to_string();
    if let Some(secret) = secret {
        let secret = secret.trim();
        if secret.len() >= 3 {
            out = out.replace(secret, "[redacted]");
        }
    }
    // Mask userinfo in URLs and any long stream token in ffmpeg error lines.
    let mut result = String::with_capacity(out.len());
    for (index, token) in out.split_whitespace().enumerate() {
        if index > 0 {
            result.push(' ');
        }
        let lower = token.to_ascii_lowercase();
        if (lower.starts_with("rtmp://")
            || lower.starts_with("rtmps://")
            || lower.starts_with("srt://"))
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

#[derive(Clone, Debug, Default, PartialEq)]
pub struct MuxerProgress {
    pub frame: u64,
    pub fps: f32,
    pub bitrate_kbps: f32,
    pub total_size: u64,
    pub out_time_us: u64,
    pub speed: f32,
    pub progress_events: u64,
}

fn parse_progress_value(value: &str) -> Option<f64> {
    let value = value.trim();
    if value.is_empty() || value.eq_ignore_ascii_case("N/A") {
        return None;
    }
    let (number, multiplier) = if let Some(stripped) = value.strip_suffix("kbits/s") {
        (stripped.trim(), 1.0)
    } else if let Some(stripped) = value.strip_suffix("Mbits/s") {
        (stripped.trim(), 1000.0)
    } else if let Some(stripped) = value.strip_suffix('x') {
        (stripped.trim(), 1.0)
    } else {
        (value, 1.0)
    };
    number.parse::<f64>().ok().map(|number| number * multiplier)
}

pub fn parse_progress_line(progress: &mut MuxerProgress, line: &str) {
    let Some((key, value)) = line.split_once('=') else {
        return;
    };
    match key.trim() {
        "frame" => {
            if let Ok(frame) = value.trim().parse::<u64>() {
                progress.frame = frame;
            }
        }
        "fps" => {
            if let Some(fps) = parse_progress_value(value) {
                progress.fps = fps as f32;
            }
        }
        "bitrate" => {
            if let Some(bitrate) = parse_progress_value(value) {
                progress.bitrate_kbps = bitrate as f32;
            }
        }
        "total_size" => {
            if let Ok(size) = value.trim().parse::<u64>() {
                progress.total_size = size;
            }
        }
        "out_time_us" => {
            if let Ok(time) = value.trim().parse::<u64>() {
                progress.out_time_us = time;
            }
        }
        "speed" => {
            if let Some(speed) = parse_progress_value(value) {
                progress.speed = speed as f32;
            }
        }
        "progress" => {
            progress.progress_events = progress.progress_events.saturating_add(1);
        }
        _ => {}
    }
}

#[derive(Debug)]
pub struct ConsumerQueueStats {
    pub capacity_tags: usize,
    depth: AtomicU64,
    high_water: AtomicU64,
    pub dropped_tags: AtomicU64,
}

impl ConsumerQueueStats {
    pub fn new(capacity_tags: usize) -> Self {
        Self {
            capacity_tags: capacity_tags.max(1),
            depth: AtomicU64::new(0),
            high_water: AtomicU64::new(0),
            dropped_tags: AtomicU64::new(0),
        }
    }

    pub fn on_enqueue(&self) {
        let depth = self.depth.fetch_add(1, Ordering::Relaxed) + 1;
        let mut current = self.high_water.load(Ordering::Relaxed);
        while depth > current {
            match self.high_water.compare_exchange_weak(
                current,
                depth,
                Ordering::Relaxed,
                Ordering::Relaxed,
            ) {
                Ok(_) => break,
                Err(observed) => current = observed,
            }
        }
    }

    pub fn on_dequeue(&self) {
        let _ = self
            .depth
            .try_update(Ordering::Relaxed, Ordering::Relaxed, |value| {
                Some(value.saturating_sub(1))
            });
    }

    pub fn depth(&self) -> u64 {
        self.depth.load(Ordering::Relaxed)
    }

    pub fn high_water(&self) -> u64 {
        self.high_water.load(Ordering::Relaxed)
    }

    pub fn pressure(&self) -> f32 {
        (self.depth() as f32 / self.capacity_tags.max(1) as f32).clamp(0.0, 1.0)
    }
}

pub struct ConsumerShared {
    pub progress: Mutex<MuxerProgress>,
    pub stderr: Mutex<VecDeque<String>>,
    pub exit: ExitSlot,
    pub mode: AtomicU8,
    pub bytes_written: AtomicU64,
    pub tags_written: AtomicU64,
    pub writer_error: Mutex<Option<String>>,
}

impl ConsumerShared {
    pub fn new() -> Self {
        Self {
            progress: Mutex::new(MuxerProgress::default()),
            stderr: Mutex::new(VecDeque::new()),
            exit: ExitSlot::new(),
            mode: AtomicU8::new(CONSUMER_MODE_RUNNING),
            bytes_written: AtomicU64::new(0),
            tags_written: AtomicU64::new(0),
            writer_error: Mutex::new(None),
        }
    }

    pub fn set_mode(&self, mode: u8) {
        self.mode.store(mode, Ordering::Release);
    }

    pub fn mode(&self) -> u8 {
        self.mode.load(Ordering::Acquire)
    }

    pub fn last_error(&self) -> Option<String> {
        if let Some(error) = self
            .writer_error
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clone()
        {
            return Some(error);
        }
        let guard = self
            .stderr
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        guard.back().cloned()
    }
}

impl Default for ConsumerShared {
    fn default() -> Self {
        Self::new()
    }
}

/// Running muxer FFmpeg child and its I/O threads.
pub struct MuxerHandle {
    pub pid: u32,
    pub shared: Arc<ConsumerShared>,
    writer: Option<JoinHandle<()>>,
    progress: Option<JoinHandle<()>>,
    stderr: Option<JoinHandle<()>>,
    waiter: Option<JoinHandle<()>>,
    joined: bool,
}

impl MuxerHandle {
    /// Spawn a muxer process reading FLV from stdin. `on_exit` is invoked by the
    /// waiter thread with the exit info.
    pub fn spawn(
        mut command: Command,
        bootstrap: Vec<Arc<[u8]>>,
        receiver: Receiver<Arc<[u8]>>,
        queue: Arc<ConsumerQueueStats>,
        secret_key: Option<String>,
        on_exit: impl FnOnce(ExitInfo) + Send + 'static,
    ) -> Result<Self, String> {
        command
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        let mut child =
            spawn_supervised(command).map_err(|error| format!("could not start muxer: {error}"))?;
        let pid = child.id();
        let shared = Arc::new(ConsumerShared::new());
        let mut stdin = child
            .stdin
            .take()
            .ok_or_else(|| "muxer stdin unavailable".to_string())?;
        let stdout = child
            .stdout
            .take()
            .ok_or_else(|| "muxer stdout unavailable".to_string())?;
        let stderr = child
            .stderr
            .take()
            .ok_or_else(|| "muxer stderr unavailable".to_string())?;

        let writer_shared = shared.clone();
        let writer_secret = secret_key.clone();
        let writer = thread::Builder::new()
            .name("broadcast-muxer-writer".into())
            .spawn(move || {
                let write_result = (|| -> Result<(), std::io::Error> {
                    for chunk in bootstrap {
                        if writer_shared.mode() == CONSUMER_MODE_ABORT {
                            return Ok(());
                        }
                        stdin.write_all(&chunk)?;
                        writer_shared
                            .bytes_written
                            .fetch_add(chunk.len() as u64, Ordering::Relaxed);
                    }
                    loop {
                        if writer_shared.mode() == CONSUMER_MODE_ABORT {
                            break;
                        }
                        match receiver.recv_timeout(Duration::from_millis(20)) {
                            Ok(tag) => {
                                queue.on_dequeue();
                                stdin.write_all(&tag)?;
                                writer_shared
                                    .bytes_written
                                    .fetch_add(tag.len() as u64, Ordering::Relaxed);
                                writer_shared.tags_written.fetch_add(1, Ordering::Relaxed);
                            }
                            Err(RecvTimeoutError::Timeout) => continue,
                            Err(RecvTimeoutError::Disconnected) => break,
                        }
                    }
                    Ok(())
                })();
                if let Err(error) = write_result {
                    let message = redact_secret(
                        &format!("muxer input failed: {error}"),
                        writer_secret.as_deref(),
                    );
                    *writer_shared
                        .writer_error
                        .lock()
                        .unwrap_or_else(|poisoned| poisoned.into_inner()) = Some(message);
                }
                // Dropping stdin sends EOF, letting FFmpeg finalize the container.
            })
            .map_err(|error| format!("could not spawn muxer writer: {error}"))?;

        let progress_shared = shared.clone();
        let progress = thread::Builder::new()
            .name("broadcast-muxer-progress".into())
            .spawn(move || {
                let reader = BufReader::new(stdout);
                for line in reader.lines().map_while(Result::ok) {
                    let mut guard = progress_shared
                        .progress
                        .lock()
                        .unwrap_or_else(|poisoned| poisoned.into_inner());
                    parse_progress_line(&mut guard, &line);
                }
            })
            .map_err(|error| format!("could not spawn muxer progress reader: {error}"))?;

        let stderr_shared = shared.clone();
        let stderr_secret = secret_key.clone();
        let stderr = thread::Builder::new()
            .name("broadcast-muxer-stderr".into())
            .spawn(move || {
                let reader = BufReader::new(stderr);
                for line in reader.lines().map_while(Result::ok) {
                    let line = redact_secret(&line, stderr_secret.as_deref());
                    if line.trim().is_empty() {
                        continue;
                    }
                    let mut guard = stderr_shared
                        .stderr
                        .lock()
                        .unwrap_or_else(|poisoned| poisoned.into_inner());
                    guard.push_back(line);
                    while guard.len() > 24 {
                        guard.pop_front();
                    }
                }
            })
            .map_err(|error| format!("could not spawn muxer stderr reader: {error}"))?;

        let waiter_shared = shared.clone();
        let waiter = thread::Builder::new()
            .name("broadcast-muxer-waiter".into())
            .spawn(move || {
                let status = child.wait();
                let exit = match status {
                    Ok(status) => status_to_exit(status),
                    Err(_) => ExitInfo {
                        success: false,
                        code: None,
                    },
                };
                waiter_shared.exit.set(exit);
                on_exit(exit);
            })
            .map_err(|error| format!("could not spawn muxer waiter: {error}"))?;

        Ok(Self {
            pid,
            shared,
            writer: Some(writer),
            progress: Some(progress),
            stderr: Some(stderr),
            waiter: Some(waiter),
            joined: false,
        })
    }

    pub fn progress(&self) -> MuxerProgress {
        self.shared
            .progress
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clone()
    }

    pub fn abort(&mut self) {
        self.shared.set_mode(CONSUMER_MODE_ABORT);
        terminate_and_wait(
            self.pid,
            &self.shared.exit,
            Duration::from_millis(800),
            Duration::from_millis(1200),
        );
        self.join_threads();
    }

    /// Ask FFmpeg to finish gracefully (close stdin/EOF) and wait for the
    /// container finalization, killing only if the timeout expires.
    pub fn finish_gracefully(&mut self, timeout: Duration) -> ExitInfo {
        self.shared.set_mode(CONSUMER_MODE_GRACEFUL);
        // Give the writer thread time to observe the mode and close stdin; the
        // waiter thread reaps the muxer once it finalizes.
        let exit = self.shared.exit.wait(timeout).unwrap_or_else(|| {
            terminate_and_wait(
                self.pid,
                &self.shared.exit,
                Duration::from_millis(500),
                Duration::from_millis(1500),
            );
            self.shared.exit.get().unwrap_or(ExitInfo {
                success: false,
                code: None,
            })
        });
        self.join_threads();
        exit
    }

    fn join_threads(&mut self) {
        if self.joined {
            return;
        }
        self.joined = true;
        if let Some(handle) = self.writer.take() {
            let _ = handle.join();
        }
        if let Some(handle) = self.progress.take() {
            let _ = handle.join();
        }
        if let Some(handle) = self.stderr.take() {
            let _ = handle.join();
        }
        if let Some(handle) = self.waiter.take() {
            let _ = handle.join();
        }
    }
}

impl Drop for MuxerHandle {
    fn drop(&mut self) {
        if !self.joined {
            self.abort();
        }
    }
}

/// Create a named pipe (FIFO) with restrictive permissions.
pub fn create_fifo(path: &std::path::Path) -> Result<(), String> {
    #[cfg(unix)]
    {
        use std::ffi::CString;
        let c_path = CString::new(path.to_string_lossy().as_bytes())
            .map_err(|_| "invalid FIFO path".to_string())?;
        let result = unsafe { libc::mkfifo(c_path.as_ptr(), 0o600) };
        if result != 0 {
            return Err(format!(
                "could not create media pipe: {}",
                std::io::Error::last_os_error()
            ));
        }
        Ok(())
    }
    #[cfg(not(unix))]
    {
        let _ = path;
        Err("named media pipes are only supported on Unix in Phase 4".into())
    }
}

/// Non-blocking FIFO writer used by encoder feeder threads so they can observe
/// stop/exit promptly and never hold up UI or Programme threads.
pub struct FifoWriter {
    fd: i32,
}

impl FifoWriter {
    #[cfg(unix)]
    pub fn open(
        path: &std::path::Path,
        stop: &AtomicBool,
        exit: &ExitSlot,
    ) -> Result<Self, String> {
        use std::ffi::CString;
        let c_path = CString::new(path.to_string_lossy().as_bytes())
            .map_err(|_| "invalid FIFO path".to_string())?;
        loop {
            if stop.load(Ordering::Acquire) {
                return Err("encoder stopped".into());
            }
            if exit.is_exited() {
                return Err("encoder exited before opening input pipe".into());
            }
            let fd = unsafe {
                libc::open(
                    c_path.as_ptr(),
                    libc::O_WRONLY | libc::O_NONBLOCK | libc::O_CLOEXEC,
                )
            };
            if fd >= 0 {
                return Ok(Self { fd });
            }
            let error = std::io::Error::last_os_error();
            if error.raw_os_error() == Some(libc::ENXIO)
                || error.raw_os_error() == Some(libc::ENOENT)
            {
                thread::sleep(Duration::from_millis(5));
                continue;
            }
            return Err(format!("could not open encoder input pipe: {error}"));
        }
    }

    #[cfg(not(unix))]
    pub fn open(
        _path: &std::path::Path,
        _stop: &AtomicBool,
        _exit: &ExitSlot,
    ) -> Result<Self, String> {
        Err("named media pipes are only supported on Unix in Phase 4".into())
    }

    #[cfg(unix)]
    pub fn write_all(
        &self,
        mut data: &[u8],
        stop: &AtomicBool,
        exit: &ExitSlot,
    ) -> Result<(), String> {
        while !data.is_empty() {
            if stop.load(Ordering::Acquire) {
                return Err("encoder stopped".into());
            }
            if exit.is_exited() {
                return Err("encoder process exited".into());
            }
            let written =
                unsafe { libc::write(self.fd, data.as_ptr() as *const libc::c_void, data.len()) };
            if written > 0 {
                data = &data[written as usize..];
                continue;
            }
            let error = std::io::Error::last_os_error();
            match error.raw_os_error() {
                Some(libc::EINTR) => continue,
                Some(libc::EAGAIN) => {
                    let mut poll_fd = libc::pollfd {
                        fd: self.fd,
                        events: libc::POLLOUT,
                        revents: 0,
                    };
                    unsafe {
                        libc::poll(&mut poll_fd, 1, 20);
                    }
                    continue;
                }
                Some(libc::EPIPE) | Some(libc::EBADF) => {
                    return Err("encoder input pipe closed".into());
                }
                _ => return Err(format!("encoder input write failed: {error}")),
            }
        }
        Ok(())
    }

    #[cfg(not(unix))]
    pub fn write_all(
        &self,
        _data: &[u8],
        _stop: &AtomicBool,
        _exit: &ExitSlot,
    ) -> Result<(), String> {
        Err("named media pipes are only supported on Unix in Phase 4".into())
    }
}

impl Drop for FifoWriter {
    fn drop(&mut self) {
        #[cfg(unix)]
        unsafe {
            libc::close(self.fd);
        }
    }
}

/// Probe an encoder via a short synthetic FFmpeg run with timeout. Used for
/// real capability detection rather than trusting `-encoders` alone.
pub fn probe_encoder(
    ffmpeg: &str,
    encoder: &str,
    extra_input_args: &[String],
    extra_output_args: &[String],
    timeout: Duration,
) -> Result<(), String> {
    let mut command = Command::new(ffmpeg);
    command.args(["-hide_banner", "-loglevel", "error", "-nostdin"]);
    command.args(extra_input_args);
    command.args([
        "-f",
        "lavfi",
        "-i",
        "testsrc=size=64x64:rate=5",
        "-f",
        "lavfi",
        "-i",
        "sine=frequency=440:sample_rate=48000",
        "-t",
        "0.25",
        "-c:v",
        encoder,
    ]);
    command.args(extra_output_args);
    command.args(["-c:a", "aac", "-f", "null", "-"]);
    command
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped());
    let mut child =
        spawn_supervised(command).map_err(|error| format!("ffmpeg unavailable: {error}"))?;
    let deadline = Instant::now() + timeout;
    loop {
        match child.try_wait() {
            Ok(Some(status)) => {
                if status.success() {
                    return Ok(());
                }
                return Err(format!(
                    "encoder probe exited with code {}",
                    status.code().unwrap_or(-1)
                ));
            }
            Ok(None) if Instant::now() >= deadline => {
                let pid = child.id();
                kill_process_group(pid, libc::SIGKILL);
                let _ = child.wait();
                return Err("encoder probe timed out".into());
            }
            Ok(None) => thread::sleep(Duration::from_millis(20)),
            Err(error) => return Err(format!("encoder probe failed: {error}")),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn progress_parser_handles_ffmpeg_progress_keys() {
        let mut progress = MuxerProgress::default();
        parse_progress_line(&mut progress, "frame=120");
        parse_progress_line(&mut progress, "fps=30.0");
        parse_progress_line(&mut progress, "bitrate=6123.4kbits/s");
        parse_progress_line(&mut progress, "total_size=123456");
        parse_progress_line(&mut progress, "out_time_us=4000000");
        parse_progress_line(&mut progress, "speed=1.02x");
        parse_progress_line(&mut progress, "progress=continue");
        assert_eq!(progress.frame, 120);
        assert!((progress.fps - 30.0).abs() < 0.01);
        assert!((progress.bitrate_kbps - 6123.4).abs() < 0.1);
        assert_eq!(progress.total_size, 123_456);
        assert_eq!(progress.out_time_us, 4_000_000);
        assert_eq!(progress.progress_events, 1);
        parse_progress_line(&mut progress, "bitrate=N/A");
        assert!((progress.bitrate_kbps - 6123.4).abs() < 0.1);
    }

    #[test]
    fn redaction_removes_stream_keys_and_url_credentials() {
        let redacted = redact_secret(
            "rtmp://user:secret@example.com/live/SUPER_SECRET_KEY failed for SUPER_SECRET_KEY",
            Some("SUPER_SECRET_KEY"),
        );
        assert!(!redacted.contains("SUPER_SECRET_KEY"));
        assert!(!redacted.contains("secret@"));
        assert!(redacted.contains("rtmp://***@example.com"));
        assert!(redacted.contains("[redacted]"));
    }
}
