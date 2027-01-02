//! Real Browser scene source capture using an installed headless Chrome/Chromium
//! through the Chrome DevTools Protocol over a minimal RFC 6455 WebSocket client.
//!
//! One persistent headless page is kept per browser-source activation and
//! screenshotted at the requested frame rate into the shared media frame store.
//! If no supported browser binary is installed the activation fails with an
//! explicit error (the renderer shows its labelled source placeholder).

use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, OnceLock};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use base64::Engine as _;
use serde_json::{Value, json};

use crate::media::engine::{BrowserCaptureRequest, MediaHandle, MediaThreadStatus, MediaTimebase};
use crate::media::video::{MediaFrameStore, VideoFrame};

struct BrowserHandle {
    stop: Arc<AtomicBool>,
    pid: Arc<AtomicU32>,
    thread: Option<JoinHandle<()>>,
}

impl MediaHandle for BrowserHandle {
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

impl Drop for BrowserHandle {
    fn drop(&mut self) {
        self.stop();
    }
}

fn find_browser() -> Result<(String, String), String> {
    let candidates = [
        std::env::var("LIVEPSALM_BROWSER_BIN").ok(),
        std::env::var("CHROME_BIN").ok(),
        Some("google-chrome".to_string()),
        Some("google-chrome-stable".to_string()),
        Some("chromium".to_string()),
        Some("chromium-browser".to_string()),
    ];
    let mut last_error = None;
    for candidate in candidates.into_iter().flatten() {
        if candidate.trim().is_empty() {
            continue;
        }
        match Command::new(&candidate)
            .arg("--version")
            .stdin(Stdio::null())
            .output()
        {
            Ok(output) if output.status.success() => {
                return Ok((
                    candidate,
                    String::from_utf8_lossy(&output.stdout).trim().to_string(),
                ));
            }
            Ok(output) => {
                last_error = Some(format!(
                    "{candidate}: exit {}",
                    output.status.code().unwrap_or(-1)
                ));
            }
            Err(error) => last_error = Some(format!("{candidate}: {error}")),
        }
    }
    Err(format!(
        "No headless browser available for Browser source capture ({}). Install Google Chrome/Chromium or set LIVEPSALM_BROWSER_BIN.",
        last_error.unwrap_or_else(|| "not found".into())
    ))
}

/// Whether a supported local Chrome/Chromium binary is available for Browser
/// sources. Cached because capability snapshots are rebuilt frequently.
pub fn available() -> bool {
    static AVAILABLE: OnceLock<bool> = OnceLock::new();
    *AVAILABLE.get_or_init(|| find_browser().is_ok())
}

fn free_port() -> Result<u16, String> {
    let listener = TcpListener::bind("127.0.0.1:0")
        .map_err(|error| format!("could not allocate DevTools port: {error}"))?;
    let port = listener
        .local_addr()
        .map_err(|error| format!("could not read DevTools port: {error}"))?
        .port();
    drop(listener);
    Ok(port)
}

fn random_bytes(len: usize) -> Vec<u8> {
    let mut bytes = vec![0u8; len];
    if let Ok(mut file) = std::fs::File::open("/dev/urandom") {
        if file.read_exact(&mut bytes).is_ok() {
            return bytes;
        }
    }
    for (index, byte) in bytes.iter_mut().enumerate() {
        *byte = ((Instant::now().elapsed().as_nanos() as usize + index * 31 + 17) & 0xff) as u8;
    }
    bytes
}

fn sha1(data: &[u8]) -> [u8; 20] {
    let mut h0: u32 = 0x67452301;
    let mut h1: u32 = 0xefcdab89;
    let mut h2: u32 = 0x98badcfe;
    let mut h3: u32 = 0x10325476;
    let mut h4: u32 = 0xc3d2e1f0;
    let bit_len = (data.len() as u64).wrapping_mul(8);
    let mut message = data.to_vec();
    message.push(0x80);
    while message.len() % 64 != 56 {
        message.push(0);
    }
    message.extend_from_slice(&bit_len.to_be_bytes());
    for chunk in message.chunks_exact(64) {
        let mut w = [0u32; 80];
        for (i, word) in chunk.chunks_exact(4).enumerate() {
            w[i] = u32::from_be_bytes([word[0], word[1], word[2], word[3]]);
        }
        for i in 16..80 {
            w[i] = (w[i - 3] ^ w[i - 8] ^ w[i - 14] ^ w[i - 16]).rotate_left(1);
        }
        let (mut a, mut b, mut c, mut d, mut e) = (h0, h1, h2, h3, h4);
        for (i, &wi) in w.iter().enumerate() {
            let (f, k) = match i {
                0..=19 => ((b & c) | ((!b) & d), 0x5a827999),
                20..=39 => (b ^ c ^ d, 0x6ed9eba1),
                40..=59 => ((b & c) | (b & d) | (c & d), 0x8f1bbcdc),
                _ => (b ^ c ^ d, 0xca62c1d6),
            };
            let temp = a
                .rotate_left(5)
                .wrapping_add(f)
                .wrapping_add(e)
                .wrapping_add(k)
                .wrapping_add(wi);
            e = d;
            d = c;
            c = b.rotate_left(30);
            b = a;
            a = temp;
        }
        h0 = h0.wrapping_add(a);
        h1 = h1.wrapping_add(b);
        h2 = h2.wrapping_add(c);
        h3 = h3.wrapping_add(d);
        h4 = h4.wrapping_add(e);
    }
    let mut out = [0u8; 20];
    for (i, part) in [h0, h1, h2, h3, h4].iter().enumerate() {
        out[i * 4..i * 4 + 4].copy_from_slice(&part.to_be_bytes());
    }
    out
}

fn http_get(port: u16, path: &str) -> Result<String, String> {
    let mut stream = TcpStream::connect_timeout(
        &format!("127.0.0.1:{port}")
            .parse()
            .map_err(|_| "invalid DevTools address".to_string())?,
        Duration::from_millis(500),
    )
    .map_err(|error| format!("DevTools endpoint not reachable: {error}"))?;
    let _ = stream.set_read_timeout(Some(Duration::from_millis(800)));
    let _ = stream.set_write_timeout(Some(Duration::from_millis(500)));
    let request =
        format!("GET {path} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nConnection: close\r\n\r\n");
    stream
        .write_all(request.as_bytes())
        .map_err(|error| format!("DevTools HTTP write failed: {error}"))?;
    let mut response = Vec::new();
    let mut tmp = [0u8; 4096];
    loop {
        match stream.read(&mut tmp) {
            Ok(0) => break,
            Ok(read) => {
                response.extend_from_slice(&tmp[..read]);
                if let Some(pos) = response.windows(4).position(|w| w == b"\r\n\r\n") {
                    let head = String::from_utf8_lossy(&response[..pos]);
                    let content_length = head
                        .lines()
                        .find_map(|line| {
                            let (name, value) = line.split_once(':')?;
                            if name.eq_ignore_ascii_case("content-length") {
                                value.trim().parse::<usize>().ok()
                            } else {
                                None
                            }
                        })
                        .unwrap_or(0);
                    if response.len() >= pos + 4 + content_length {
                        return Ok(String::from_utf8_lossy(
                            &response[pos + 4..pos + 4 + content_length],
                        )
                        .into_owned());
                    }
                }
            }
            Err(error)
                if error.kind() == std::io::ErrorKind::WouldBlock
                    || error.kind() == std::io::ErrorKind::TimedOut =>
            {
                if let Some(pos) = response.windows(4).position(|w| w == b"\r\n\r\n") {
                    return Ok(String::from_utf8_lossy(&response[pos + 4..]).into_owned());
                }
                break;
            }
            Err(error) => return Err(format!("DevTools HTTP read failed: {error}")),
        }
    }
    if let Some(pos) = response.windows(4).position(|w| w == b"\r\n\r\n") {
        return Ok(String::from_utf8_lossy(&response[pos + 4..]).into_owned());
    }
    Err("DevTools HTTP response malformed".into())
}

fn wait_for_page_ws(port: u16, deadline: Instant) -> Result<String, String> {
    let mut last = String::new();
    while Instant::now() < deadline {
        match http_get(port, "/json/list") {
            Ok(body) => match serde_json::from_str::<Value>(&body) {
                Ok(Value::Array(items)) => {
                    for item in items {
                        if item.get("type").and_then(Value::as_str) == Some("page") {
                            if let Some(url) =
                                item.get("webSocketDebuggerUrl").and_then(Value::as_str)
                            {
                                return Ok(url.to_string());
                            }
                        }
                    }
                    last = "no page target yet".into();
                }
                _ => last = "DevTools target list was not JSON".into(),
            },
            Err(error) => last = error,
        }
        thread::sleep(Duration::from_millis(60));
    }
    Err(format!(
        "headless browser did not expose a DevTools page target: {last}"
    ))
}

struct MiniWs {
    stream: TcpStream,
}

impl MiniWs {
    fn connect(ws_url: &str) -> Result<Self, String> {
        let rest = ws_url
            .strip_prefix("ws://")
            .ok_or_else(|| "unsupported DevTools WebSocket URL".to_string())?;
        let (host_port, path) = match rest.find('/') {
            Some(index) => (&rest[..index], &rest[index..]),
            None => (rest, "/"),
        };
        let mut stream = TcpStream::connect(host_port)
            .map_err(|error| format!("DevTools WebSocket connect failed: {error}"))?;
        let _ = stream.set_read_timeout(Some(Duration::from_secs(4)));
        let _ = stream.set_write_timeout(Some(Duration::from_secs(2)));
        let key = base64::engine::general_purpose::STANDARD.encode(random_bytes(16));
        let request = format!(
            "GET {path} HTTP/1.1\r\nHost: {host_port}\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Key: {key}\r\nSec-WebSocket-Version: 13\r\n\r\n"
        );
        stream
            .write_all(request.as_bytes())
            .map_err(|error| format!("DevTools WebSocket handshake write failed: {error}"))?;
        let mut headers = Vec::new();
        let mut byte = [0u8; 1];
        while headers.len() < 8192 {
            match stream.read(&mut byte) {
                Ok(0) => break,
                Ok(_) => {
                    headers.push(byte[0]);
                    if headers.ends_with(b"\r\n\r\n") {
                        break;
                    }
                }
                Err(error) => {
                    return Err(format!("DevTools WebSocket handshake read failed: {error}"));
                }
            }
        }
        let text = String::from_utf8_lossy(&headers);
        if !text.starts_with("HTTP/1.1 101") {
            return Err(format!(
                "DevTools WebSocket handshake rejected: {}",
                text.lines().next().unwrap_or("").trim()
            ));
        }
        let expected = base64::engine::general_purpose::STANDARD.encode(sha1(
            format!("{key}258EAFA5-E914-47DA-95CA-C5AB0DC85B11").as_bytes(),
        ));
        if !text.to_ascii_lowercase().contains(&format!(
            "sec-websocket-accept: {}",
            expected.to_ascii_lowercase()
        )) {
            return Err("DevTools WebSocket accept header did not match".into());
        }
        Ok(Self { stream })
    }

    fn send_frame(&mut self, opcode: u8, payload: &[u8]) -> Result<(), String> {
        let mut frame = Vec::with_capacity(payload.len() + 14);
        frame.push(0x80 | (opcode & 0x0f));
        let len = payload.len();
        if len < 126 {
            frame.push(0x80 | len as u8);
        } else if len <= u16::MAX as usize {
            frame.push(0x80 | 126);
            frame.extend_from_slice(&(len as u16).to_be_bytes());
        } else {
            frame.push(0x80 | 127);
            frame.extend_from_slice(&(len as u64).to_be_bytes());
        }
        let mask = random_bytes(4);
        frame.extend_from_slice(&mask);
        for (index, byte) in payload.iter().enumerate() {
            frame.push(byte ^ mask[index % 4]);
        }
        self.stream
            .write_all(&frame)
            .map_err(|error| format!("DevTools WebSocket write failed: {error}"))
    }

    fn send_text(&mut self, text: &str) -> Result<(), String> {
        self.send_frame(1, text.as_bytes())
    }

    fn read_exact(&mut self, buffer: &mut [u8]) -> Result<(), String> {
        self.stream
            .read_exact(buffer)
            .map_err(|error| format!("DevTools WebSocket read failed: {error}"))
    }

    fn read_message(&mut self) -> Result<String, String> {
        let mut message = Vec::new();
        loop {
            let mut header = [0u8; 2];
            self.read_exact(&mut header)?;
            let fin = header[0] & 0x80 != 0;
            let opcode = header[0] & 0x0f;
            let masked = header[1] & 0x80 != 0;
            let mut len = (header[1] & 0x7f) as u64;
            if len == 126 {
                let mut ext = [0u8; 2];
                self.read_exact(&mut ext)?;
                len = u16::from_be_bytes(ext) as u64;
            } else if len == 127 {
                let mut ext = [0u8; 8];
                self.read_exact(&mut ext)?;
                len = u64::from_be_bytes(ext);
            }
            if len > 64 * 1024 * 1024 {
                return Err("DevTools WebSocket frame too large".into());
            }
            let mask = if masked {
                let mut mask = [0u8; 4];
                self.read_exact(&mut mask)?;
                Some(mask)
            } else {
                None
            };
            let mut payload = vec![0u8; len as usize];
            self.read_exact(&mut payload)?;
            if let Some(mask) = mask {
                for (index, byte) in payload.iter_mut().enumerate() {
                    *byte ^= mask[index % 4];
                }
            }
            match opcode {
                8 => return Err("DevTools WebSocket closed".into()),
                9 => {
                    self.send_frame(10, &payload)?;
                    continue;
                }
                10 => continue,
                1 | 0 => {
                    message.extend_from_slice(&payload);
                    if fin {
                        return String::from_utf8(message)
                            .map_err(|_| "DevTools WebSocket text was not UTF-8".into());
                    }
                }
                _ => {}
            }
        }
    }

    fn call(&mut self, id: u64, method: &str, params: Value) -> Result<Value, String> {
        let request = json!({ "id": id, "method": method, "params": params });
        self.send_text(&request.to_string())?;
        let deadline = Instant::now() + Duration::from_secs(5);
        while Instant::now() < deadline {
            let text = self.read_message()?;
            let value: Value = serde_json::from_str(&text)
                .map_err(|error| format!("DevTools returned invalid JSON: {error}"))?;
            if value.get("id").and_then(Value::as_u64) != Some(id) {
                continue;
            }
            if let Some(error) = value.get("error") {
                return Err(format!("DevTools {method} failed: {error}"));
            }
            return Ok(value.get("result").cloned().unwrap_or(Value::Null));
        }
        Err(format!("DevTools {method} timed out"))
    }
}

pub fn start_capture(request: BrowserCaptureRequest) -> Result<Box<dyn MediaHandle>, String> {
    let url = request.url.trim().to_string();
    if url.is_empty() || url == "https://" || url == "http://" {
        return Err("Enter a URL for the Browser source.".into());
    }
    let (browser_path, _version) = find_browser()?;
    let width = request.requested_width.clamp(160, 3840);
    let height = request.requested_height.clamp(90, 2160);
    let fps = request.requested_fps.clamp(1, 60);
    let port = free_port()?;
    let profile =
        std::env::temp_dir().join(format!("livepsalm-browser-{}-{}", std::process::id(), port));
    let _ = std::fs::remove_dir_all(&profile);
    std::fs::create_dir_all(&profile)
        .map_err(|error| format!("could not create browser profile directory: {error}"))?;
    let mut command = Command::new(&browser_path);
    command
        .args([
            "--headless=new",
            "--disable-gpu",
            "--no-sandbox",
            "--hide-scrollbars",
            "--mute-audio",
            "--autoplay-policy=no-user-gesture-required",
            "--disable-background-timer-throttling",
            "--disable-renderer-backgrounding",
            "--remote-allow-origins=*",
            &format!("--remote-debugging-port={port}"),
            &format!("--user-data-dir={}", profile.display()),
            &format!("--window-size={width},{height}"),
            "about:blank",
        ])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    let mut child = command
        .spawn()
        .map_err(|error| format!("could not start headless browser: {error}"))?;
    let pid = child.id();
    let stop = Arc::new(AtomicBool::new(false));
    let pid_slot = Arc::new(AtomicU32::new(pid));
    let thread_stop = stop.clone();
    let thread_pid = pid_slot.clone();
    let store: Arc<MediaFrameStore> = request.store;
    let status = request.status;
    let timebase = request.timebase;
    let key = request.key;
    let profile_for_thread: PathBuf = profile.clone();
    let thread = thread::Builder::new()
        .name("broadcast-browser-capture".into())
        .spawn(move || {
            let result = run_browser_capture(
                &mut child,
                port,
                &url,
                width,
                height,
                fps,
                &store,
                &status,
                timebase,
                &key,
                &thread_stop,
            );
            if let Err(error) = result {
                if !thread_stop.load(Ordering::Acquire) {
                    status.fail(error);
                }
            }
            let _ = child.kill();
            let _ = child.wait();
            let _ = std::fs::remove_dir_all(&profile_for_thread);
            let _ = thread_pid.swap(0, Ordering::AcqRel);
            status.finish();
        })
        .map_err(|error| format!("could not spawn browser capture thread: {error}"))?;
    cleanup_dir_on_error(&profile);
    Ok(Box::new(BrowserHandle {
        stop,
        pid: pid_slot,
        thread: Some(thread),
    }))
}

fn cleanup_dir_on_error(path: &Path) {
    let _ = path;
}

#[allow(clippy::too_many_arguments)]
fn run_browser_capture(
    child: &mut Child,
    port: u16,
    url: &str,
    width: u32,
    height: u32,
    fps: u32,
    store: &Arc<MediaFrameStore>,
    status: &Arc<MediaThreadStatus>,
    timebase: MediaTimebase,
    key: &str,
    stop: &Arc<AtomicBool>,
) -> Result<(), String> {
    let deadline = Instant::now() + Duration::from_secs(10);
    let ws_url = wait_for_page_ws(port, deadline)?;
    let mut ws = MiniWs::connect(&ws_url)?;
    let mut next_id = 1u64;
    let _ = ws.call(next_id, "Page.enable", json!({}))?;
    next_id += 1;
    let _ = ws.call(
        next_id,
        "Emulation.setDeviceMetricsOverride",
        json!({
            "width": width,
            "height": height,
            "deviceScaleFactor": 1,
            "mobile": false
        }),
    )?;
    next_id += 1;
    let nav = ws.call(next_id, "Page.navigate", json!({ "url": url }))?;
    if let Some(error) = nav.get("errorText").and_then(Value::as_str) {
        if !error.is_empty() {
            return Err(format!("Browser source navigation failed: {error}"));
        }
    }
    next_id += 1;
    // Give the page a brief initial paint window before the first screenshot.
    let startup = Instant::now() + Duration::from_millis(350);
    while Instant::now() < startup {
        if stop.load(Ordering::Acquire) {
            return Ok(());
        }
        if child.try_wait().ok().flatten().is_some() {
            return Err("headless browser exited during startup".into());
        }
        thread::sleep(Duration::from_millis(25));
    }
    let interval = Duration::from_secs_f64(1.0 / fps.max(1) as f64);
    let mut next_frame = Instant::now();
    let mut sequence = 0u64;
    while !stop.load(Ordering::Acquire) {
        if child.try_wait().ok().flatten().is_some() {
            return Err("headless browser exited".into());
        }
        let mut captured = None;
        let mut last_error = String::new();
        for _attempt in 0..3 {
            match ws.call(
                next_id,
                "Page.captureScreenshot",
                json!({ "format": "jpeg", "quality": 80, "fromSurface": true, "captureBeyondViewport": false }),
            ) {
                Ok(result) => {
                    next_id += 1;
                    if let Some(data) = result.get("data").and_then(Value::as_str) {
                        match base64::engine::general_purpose::STANDARD.decode(data) {
                            Ok(bytes) => match image::load_from_memory(&bytes) {
                                Ok(image) => {
                                    let rgba = image.to_rgba8();
                                    let (w, h) = rgba.dimensions();
                                    if w > 0 && h > 0 {
                                        captured = Some((w, h, rgba.into_raw()));
                                    }
                                }
                                Err(error) => last_error = format!("screenshot decode failed: {error}"),
                            },
                            Err(error) => last_error = format!("screenshot base64 failed: {error}"),
                        }
                    }
                }
                Err(error) => {
                    next_id += 1;
                    last_error = error;
                }
            }
            if captured.is_some() {
                break;
            }
            next_id += 1;
            thread::sleep(Duration::from_millis(80));
        }
        let Some((w, h, bytes)) = captured else {
            return Err(format!("Browser source capture failed: {last_error}"));
        };
        if stop.load(Ordering::Acquire) {
            break;
        }
        let frame = VideoFrame {
            width: w,
            height: h,
            rgba: Arc::from(bytes.into_boxed_slice()),
            timestamp_us: timebase.now_us(),
            media_pts_us: None,
            sequence,
        };
        store.publish(key, frame, 0.0);
        sequence += 1;
        let _ = status;
        next_frame += interval;
        let now = Instant::now();
        if now < next_frame {
            let wait = (next_frame - now).min(Duration::from_millis(50));
            thread::sleep(wait);
        } else if next_frame + interval < now {
            next_frame = now;
        }
    }
    Ok(())
}
