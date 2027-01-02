//! Linux X11 display/window capture via system `ffmpeg` x11grab.
//!
//! Displays and windows are enumerated with `xwininfo`; a capture worker
//! spawns one ffmpeg process reading raw RGBA frames into the shared media
//! frame store. Wayland-only sessions report an explicit error because x11grab
//! requires an X11 display (XWayland works).

use std::io::Read;
use std::process::{Command, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use crate::media::engine::{MediaHandle, ScreenCaptureRequest};
use crate::media::video::{DesktopDisplayInfo, DesktopWindowInfo, VideoFrame};

struct ScreenHandle {
    stop: Arc<AtomicBool>,
    pid: Arc<AtomicU32>,
    thread: Option<JoinHandle<()>>,
}

impl MediaHandle for ScreenHandle {
    fn stop(&mut self) {
        self.stop.store(true, Ordering::Release);
        let pid = self.pid.load(Ordering::Acquire);
        if pid > 0 {
            unsafe {
                libc::kill(pid as i32, libc::SIGKILL);
            }
        }
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

impl Drop for ScreenHandle {
    fn drop(&mut self) {
        self.stop();
    }
}

fn display_name() -> String {
    std::env::var("DISPLAY")
        .ok()
        .filter(|value| !value.trim().is_empty())
        .unwrap_or_else(|| ":0".into())
}

fn xwininfo(args: &[&str]) -> Result<String, String> {
    let output = Command::new("xwininfo")
        .args(args)
        .stdin(Stdio::null())
        .output()
        .map_err(|error| format!("xwininfo unavailable: {error}"))?;
    if !output.status.success() {
        return Err(format!(
            "xwininfo failed: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        ));
    }
    Ok(String::from_utf8_lossy(&output.stdout).into_owned())
}

fn parse_field_i32(text: &str, key: &str) -> Option<i32> {
    for line in text.lines() {
        let trimmed = line.trim();
        if let Some(rest) = trimmed.strip_prefix(key) {
            return rest.trim().parse::<i32>().ok();
        }
    }
    None
}

fn query_geometry(target: Option<&str>, display: &str) -> Result<(u32, u32, i32, i32), String> {
    let text = if let Some(id) = target {
        xwininfo(&["-id", id, "-display", display])?
    } else {
        xwininfo(&["-root", "-display", display])?
    };
    let width = parse_field_i32(&text, "Width:").unwrap_or(0).max(0) as u32;
    let height = parse_field_i32(&text, "Height:").unwrap_or(0).max(0) as u32;
    let x = parse_field_i32(&text, "Absolute upper-left X:").unwrap_or(0);
    let y = parse_field_i32(&text, "Absolute upper-left Y:").unwrap_or(0);
    if width < 16 || height < 16 {
        return Err("display/window geometry is unavailable (is an X11 display running?)".into());
    }
    Ok((width, height, x, y))
}

pub fn list_displays() -> Result<Vec<DesktopDisplayInfo>, String> {
    let display = display_name();
    let (width, height, x, y) = query_geometry(None, &display)?;
    Ok(vec![DesktopDisplayInfo {
        id: display.clone(),
        name: format!("Display {display} ({width}×{height})"),
        width,
        height,
        x,
        y,
        primary: true,
    }])
}

pub fn list_windows() -> Result<Vec<DesktopWindowInfo>, String> {
    let display = display_name();
    let text = xwininfo(&["-root", "-tree", "-display", &display])?;
    let mut windows = Vec::new();
    for line in text.lines() {
        let trimmed = line.trim();
        if !trimmed.starts_with("0x") {
            continue;
        }
        let id = trimmed.split_whitespace().next().unwrap_or("");
        if id.len() < 3 {
            continue;
        }
        let title = trimmed
            .find('"')
            .and_then(|start| {
                trimmed[start + 1..]
                    .find('"')
                    .map(|end| trimmed[start + 1..start + 1 + end].to_string())
            })
            .unwrap_or_default();
        // Geometry token looks like WxH+X+Y and appears after the class field.
        let geometry = trimmed.split_whitespace().find(|token| {
            let Some((w, rest)) = token.split_once('x') else {
                return false;
            };
            w.chars().all(|c| c.is_ascii_digit())
                && !w.is_empty()
                && rest.contains('+')
                && rest
                    .split('+')
                    .next()
                    .is_some_and(|h| !h.is_empty() && h.chars().all(|c| c.is_ascii_digit()))
        });
        let Some(geometry) = geometry else {
            continue;
        };
        let mut parts = geometry.split('+');
        let wh = parts.next().unwrap_or("");
        let (w, h) = wh.split_once('x').unwrap_or(("0", "0"));
        let width: u32 = w.parse().unwrap_or(0);
        let height: u32 = h.parse().unwrap_or(0);
        let x: i32 = parts.next().and_then(|v| v.parse().ok()).unwrap_or(0);
        let y: i32 = parts.next().and_then(|v| v.parse().ok()).unwrap_or(0);
        if width < 32 || height < 32 {
            continue;
        }
        windows.push(DesktopWindowInfo {
            id: id.to_string(),
            title: if title.is_empty() {
                format!("Window {id}")
            } else {
                title
            },
            width,
            height,
            x,
            y,
        });
    }
    Ok(windows)
}

pub fn start_capture(request: ScreenCaptureRequest) -> Result<Box<dyn MediaHandle>, String> {
    let display = display_name();
    let (source_w, source_h, offset_x, offset_y) = if request.is_window {
        if request.source_id.trim().is_empty() {
            return Err("Select a window to capture.".into());
        }
        query_geometry(Some(request.source_id.trim()), &display)?
    } else {
        query_geometry(None, &display)?
    };
    let fps = if request.requested_fps == 0 {
        30
    } else {
        request.requested_fps.clamp(1, 60)
    };
    let input = if request.is_window {
        format!("{display}+{offset_x},{offset_y}")
    } else {
        display.clone()
    };
    let width = source_w.max(2) & !1;
    let height = source_h.max(2) & !1;
    let mut command = Command::new("ffmpeg");
    command.args([
        "-hide_banner",
        "-loglevel",
        "error",
        "-nostdin",
        "-f",
        "x11grab",
        "-framerate",
        &fps.to_string(),
        "-video_size",
        &format!("{width}x{height}"),
        "-i",
        &input,
        "-an",
        "-sn",
        "-dn",
        "-f",
        "rawvideo",
        "-pix_fmt",
        "rgba",
        "pipe:1",
    ]);
    command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = command
        .spawn()
        .map_err(|error| format!("ffmpeg x11grab could not start: {error}"))?;
    let pid = child.id();
    let stdout = child
        .stdout
        .take()
        .ok_or_else(|| "ffmpeg x11grab stdout unavailable".to_string())?;
    let mut stderr = child.stderr.take();
    let stop = Arc::new(AtomicBool::new(false));
    let pid_slot = Arc::new(AtomicU32::new(pid));
    let thread_stop = stop.clone();
    let thread_pid = pid_slot.clone();
    let store = request.store;
    let status = request.status;
    let timebase = request.timebase;
    let key = request.key;
    let thread = thread::Builder::new()
        .name("broadcast-screen-capture".into())
        .spawn(move || {
            let mut reader = stdout;
            let frame_bytes = width as usize * height as usize * 4;
            let mut buffer = vec![0u8; frame_bytes];
            let mut sequence = 0u64;
            let stdout_open = true;
            let interval = Duration::from_secs_f64(1.0 / fps.max(1) as f64);
            let mut next_frame = Instant::now();
            while !thread_stop.load(Ordering::Acquire) {
                if stdout_open {
                    if let Err(error) = reader.read_exact(&mut buffer) {
                        if !thread_stop.load(Ordering::Acquire) {
                            let detail = stderr
                                .as_mut()
                                .and_then(|pipe| {
                                    let mut text = String::new();
                                    let _ = std::io::Read::read_to_string(pipe, &mut text);
                                    Some(text.trim().to_string())
                                })
                                .filter(|text| !text.is_empty())
                                .unwrap_or_else(|| error.to_string());
                            status.fail(format!("screen capture stopped: {detail}"));
                        }
                        break;
                    }
                    let frame = VideoFrame {
                        width,
                        height,
                        rgba: Arc::from(buffer.clone().into_boxed_slice()),
                        timestamp_us: timebase.now_us(),
                        media_pts_us: None,
                        sequence,
                    };
                    store.publish(&key, frame, 0.0);
                    sequence += 1;
                    next_frame += interval;
                    let now = Instant::now();
                    if now < next_frame {
                        thread::sleep((next_frame - now).min(Duration::from_millis(50)));
                    } else if next_frame + interval < now {
                        next_frame = now;
                    }
                } else {
                    break;
                }
            }
            let _ = thread_pid.swap(0, Ordering::AcqRel);
            let _ = child.kill();
            let _ = child.wait();
            status.finish();
        })
        .map_err(|error| format!("could not spawn screen capture thread: {error}"))?;
    Ok(Box::new(ScreenHandle {
        stop,
        pid: pid_slot,
        thread: Some(thread),
    }))
}
