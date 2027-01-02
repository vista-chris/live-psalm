//! Native NDI 6 SDK integration loaded dynamically at runtime (no link-time
//! dependency). The NDI SDK/runtime is optional: when `libndi.so.6` is not
//! installed, discovery and capture return an explicit diagnostic instead of a
//! fake source.
//!
//! Runtime resolution order: `NDI_RUNTIME_DIR`/`NDI_RUNTIME_DIR_V6`, common
//! per-user and system library locations, the flatpak DistroAV runtime path
//! when present, then the normal dynamic loader (`libndi.so.6`).

use std::ffi::{CStr, CString, c_char, c_int, c_void};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, OnceLock};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use crate::media::engine::{MediaHandle, NdiCaptureRequest};
use crate::media::mixer::{ENGINE_CHANNELS, ENGINE_SAMPLE_RATE};
use crate::media::video::{NdiSourceInfo, VideoFrame};

const NDI_FRAME_NONE: c_int = 0;
const NDI_FRAME_VIDEO: c_int = 1;
const NDI_FRAME_AUDIO: c_int = 2;
const NDI_FRAME_ERROR: c_int = 4;

const FOURCC_RGBA: u32 = u32::from_le_bytes(*b"RGBA");
const FOURCC_RGBX: u32 = u32::from_le_bytes(*b"RGBX");
const FOURCC_BGRA: u32 = u32::from_le_bytes(*b"BGRA");
const FOURCC_BGRX: u32 = u32::from_le_bytes(*b"BGRX");
const FOURCC_UYVY: u32 = u32::from_le_bytes(*b"UYVY");
const FOURCC_FLTP: u32 = u32::from_le_bytes(*b"FLTp");

#[repr(C)]
#[derive(Clone, Copy)]
struct NdiSource {
    p_ndi_name: *const c_char,
    p_url_address: *const c_char,
}

#[repr(C)]
struct NdiFindCreate {
    show_local_sources: bool,
    p_groups: *const c_char,
    p_extra_ips: *const c_char,
}

#[repr(C)]
struct NdiRecvCreateV3 {
    source_to_connect_to: NdiSource,
    color_format: c_int,
    bandwidth: c_int,
    allow_video_fields: bool,
    p_ndi_recv_name: *const c_char,
}

#[repr(C)]
#[derive(Default)]
struct NdiVideoFrameV2 {
    xres: c_int,
    yres: c_int,
    fourcc: u32,
    frame_rate_n: c_int,
    frame_rate_d: c_int,
    picture_aspect_ratio: f32,
    frame_format_type: c_int,
    timecode: i64,
    p_data: *mut u8,
    line_stride_in_bytes: c_int,
    p_metadata: *const c_char,
    timestamp: i64,
}

#[repr(C)]
#[derive(Default)]
struct NdiAudioFrameV3 {
    sample_rate: c_int,
    no_channels: c_int,
    no_samples: c_int,
    timecode: i64,
    fourcc: u32,
    p_data: *mut u8,
    channel_stride_in_bytes: c_int,
    p_metadata: *const c_char,
    timestamp: i64,
}

type InitializeFn = unsafe extern "C" fn() -> bool;
type VersionFn = unsafe extern "C" fn() -> *const c_char;
type FindCreateFn = unsafe extern "C" fn(*const NdiFindCreate) -> *mut c_void;
type FindDestroyFn = unsafe extern "C" fn(*mut c_void);
type FindWaitFn = unsafe extern "C" fn(*mut c_void, u32) -> bool;
type FindSourcesFn = unsafe extern "C" fn(*mut c_void, *mut u32) -> *const NdiSource;
type RecvCreateFn = unsafe extern "C" fn(*const NdiRecvCreateV3) -> *mut c_void;
type RecvDestroyFn = unsafe extern "C" fn(*mut c_void);
type RecvCaptureFn = unsafe extern "C" fn(
    *mut c_void,
    *mut NdiVideoFrameV2,
    *mut NdiAudioFrameV3,
    *mut c_void,
    u32,
) -> c_int;
type RecvFreeVideoFn = unsafe extern "C" fn(*mut c_void, *const NdiVideoFrameV2);
type RecvFreeAudioFn = unsafe extern "C" fn(*mut c_void, *const NdiAudioFrameV3);

struct NdiApi {
    _handle: *mut c_void,
    runtime_path: String,
    version: String,
    find_create: FindCreateFn,
    find_destroy: FindDestroyFn,
    find_wait: FindWaitFn,
    find_sources: FindSourcesFn,
    recv_create: RecvCreateFn,
    recv_destroy: RecvDestroyFn,
    recv_capture: RecvCaptureFn,
    recv_free_video: RecvFreeVideoFn,
    recv_free_audio: RecvFreeAudioFn,
}

// The NDI function table and runtime handle are process-global and safe to
// call from the discovery/capture worker threads.
unsafe impl Send for NdiApi {}
unsafe impl Sync for NdiApi {}

unsafe fn load_symbol<T: Copy>(handle: *mut c_void, name: &str) -> Result<T, String> {
    let c_name = CString::new(name).map_err(|_| "invalid NDI symbol".to_string())?;
    let ptr = unsafe { libc::dlsym(handle, c_name.as_ptr()) };
    if ptr.is_null() {
        return Err(format!("NDI runtime is missing symbol {name}"));
    }
    Ok(unsafe { std::mem::transmute_copy::<*mut c_void, T>(&ptr) })
}

fn candidate_paths() -> Vec<String> {
    let mut paths = Vec::new();
    for env_name in ["NDI_RUNTIME_DIR", "NDI_RUNTIME_DIR_V6"] {
        if let Ok(dir) = std::env::var(env_name) {
            let dir = dir.trim();
            if !dir.is_empty() {
                let path = std::path::Path::new(dir);
                if path.is_file() {
                    paths.push(dir.to_string());
                } else {
                    paths.push(format!("{}/libndi.so.6", dir.trim_end_matches('/')));
                    paths.push(format!("{}/libndi.so", dir.trim_end_matches('/')));
                }
            }
        }
    }
    if let Ok(home) = std::env::var("HOME") {
        for rel in [
            ".local/lib/ndi/libndi.so.6",
            ".local/lib/ndi/libndi.so",
            ".local/opt/ndi-sdk/lib/libndi.so.6",
            "NDI SDK for Linux/lib/x86_64-linux-gnu/libndi.so.6",
        ] {
            paths.push(format!("{home}/{rel}"));
        }
    }
    paths.push("/usr/lib/x86_64-linux-gnu/libndi.so.6".into());
    paths.push("/usr/local/lib/libndi.so.6".into());
    // Flatpak OBS DistroAV bundles the NDI runtime; use it when the user has
    // granted access and no system runtime is installed.
    let base = "/var/lib/flatpak/runtime/com.obsproject.Studio.Plugin.DistroAV";
    if let Ok(archs) = std::fs::read_dir(base) {
        for arch in archs.flatten() {
            let stable = arch.path().join("stable");
            if let Ok(commits) = std::fs::read_dir(stable) {
                for commit in commits.flatten() {
                    let path = commit.path().join("files/extra/lib/libndi.so.6");
                    if path.exists() {
                        paths.push(path.to_string_lossy().into_owned());
                    }
                }
            }
        }
    }
    paths.push("libndi.so.6".into());
    paths.push("libndi.so".into());
    paths
}

fn load_ndi() -> Result<&'static NdiApi, String> {
    static API: OnceLock<Result<NdiApi, String>> = OnceLock::new();
    match API.get_or_init(load_ndi_once) {
        Ok(api) => Ok(api),
        Err(error) => Err(error.clone()),
    }
}

fn load_ndi_once() -> Result<NdiApi, String> {
    use std::ffi::{CString, c_void};
    let mut last_error = String::new();
    for path in candidate_paths() {
        let c_path = match CString::new(path.clone()) {
            Ok(value) => value,
            Err(_) => continue,
        };
        let handle = unsafe { libc::dlopen(c_path.as_ptr(), libc::RTLD_NOW | libc::RTLD_LOCAL) };
        if handle.is_null() {
            let err = unsafe {
                let ptr = libc::dlerror();
                if ptr.is_null() {
                    String::new()
                } else {
                    CStr::from_ptr(ptr).to_string_lossy().into_owned()
                }
            };
            if !err.is_empty() {
                last_error = err;
            }
            continue;
        }
        let loaded = (|| -> Result<NdiApi, String> {
            let initialize: InitializeFn = unsafe { load_symbol(handle, "NDIlib_initialize")? };
            let version_fn: VersionFn = unsafe { load_symbol(handle, "NDIlib_version")? };
            if !unsafe { initialize() } {
                return Err("NDI runtime could not initialize (CPU may lack SSE4.2).".into());
            }
            let version_ptr = unsafe { version_fn() };
            let version = if version_ptr.is_null() {
                "unknown".into()
            } else {
                unsafe { CStr::from_ptr(version_ptr) }
                    .to_string_lossy()
                    .into_owned()
            };
            Ok(NdiApi {
                _handle: handle as *mut c_void,
                runtime_path: path.clone(),
                version,
                find_create: unsafe { load_symbol(handle, "NDIlib_find_create_v2")? },
                find_destroy: unsafe { load_symbol(handle, "NDIlib_find_destroy")? },
                find_wait: unsafe { load_symbol(handle, "NDIlib_find_wait_for_sources")? },
                find_sources: unsafe { load_symbol(handle, "NDIlib_find_get_current_sources")? },
                recv_create: unsafe { load_symbol(handle, "NDIlib_recv_create_v3")? },
                recv_destroy: unsafe { load_symbol(handle, "NDIlib_recv_destroy")? },
                recv_capture: unsafe { load_symbol(handle, "NDIlib_recv_capture_v3")? },
                recv_free_video: unsafe { load_symbol(handle, "NDIlib_recv_free_video_v2")? },
                recv_free_audio: unsafe { load_symbol(handle, "NDIlib_recv_free_audio_v3")? },
            })
        })();
        match loaded {
            Ok(api) => return Ok(api),
            Err(error) => {
                unsafe {
                    libc::dlclose(handle);
                }
                last_error = error;
            }
        }
    }
    Err(format!(
        "NDI runtime not found (install NDI 6 Tools/SDK or set NDI_RUNTIME_DIR){}",
        if last_error.is_empty() {
            String::new()
        } else {
            format!(": {last_error}")
        }
    ))
}

pub fn runtime_info() -> Result<(String, String), String> {
    let api = load_ndi()?;
    Ok((api.runtime_path.clone(), api.version.clone()))
}

pub fn list_sources(timeout_ms: u64) -> Result<Vec<NdiSourceInfo>, String> {
    let api = load_ndi()?;
    let settings = NdiFindCreate {
        show_local_sources: true,
        p_groups: std::ptr::null(),
        p_extra_ips: std::ptr::null(),
    };
    let finder = unsafe { (api.find_create)(&settings) };
    if finder.is_null() {
        return Err("Could not create the NDI finder.".into());
    }
    let deadline = Instant::now() + Duration::from_millis(timeout_ms.max(50));
    let mut sources: Vec<NdiSourceInfo> = Vec::new();
    loop {
        let mut count = 0u32;
        let ptr = unsafe { (api.find_sources)(finder, &mut count) };
        if !ptr.is_null() && count > 0 {
            sources.clear();
            for index in 0..count as usize {
                let source = unsafe { *ptr.add(index) };
                let name = if source.p_ndi_name.is_null() {
                    String::new()
                } else {
                    unsafe { CStr::from_ptr(source.p_ndi_name) }
                        .to_string_lossy()
                        .into_owned()
                };
                let url = if source.p_url_address.is_null() {
                    String::new()
                } else {
                    unsafe { CStr::from_ptr(source.p_url_address) }
                        .to_string_lossy()
                        .into_owned()
                };
                if !name.is_empty() {
                    sources.push(NdiSourceInfo { name, url });
                }
            }
        }
        let now = Instant::now();
        if now >= deadline {
            break;
        }
        let slice = (deadline - now).min(Duration::from_millis(100)).as_millis() as u32;
        unsafe {
            (api.find_wait)(finder, slice.max(1));
        }
    }
    unsafe {
        (api.find_destroy)(finder);
    }
    sources.sort_by(|left, right| left.name.cmp(&right.name));
    Ok(sources)
}

struct NdiHandle {
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

impl MediaHandle for NdiHandle {
    fn stop(&mut self) {
        self.stop.store(true, Ordering::Release);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

impl Drop for NdiHandle {
    fn drop(&mut self) {
        self.stop();
    }
}

fn find_source(api: &NdiApi, wanted: &str, timeout_ms: u64) -> Result<NdiSourceInfo, String> {
    let deadline = Instant::now() + Duration::from_millis(timeout_ms.max(500));
    loop {
        let sources = list_sources(100).unwrap_or_default();
        if let Some(source) = sources.into_iter().find(|source| source.name == wanted) {
            return Ok(source);
        }
        if Instant::now() >= deadline {
            return Err(format!("NDI source not found: {wanted}"));
        }
        let _ = api;
        thread::sleep(Duration::from_millis(200));
    }
}

fn uyvy_to_rgba(y: u8, u: u8, v: u8) -> [u8; 4] {
    let c = (y as i32 - 16).max(0);
    let d = u as i32 - 128;
    let e = v as i32 - 128;
    let r = ((298 * c + 409 * e + 128) >> 8).clamp(0, 255) as u8;
    let g = ((298 * c - 100 * d - 208 * e + 128) >> 8).clamp(0, 255) as u8;
    let b = ((298 * c + 516 * d + 128) >> 8).clamp(0, 255) as u8;
    [r, g, b, 255]
}

fn video_to_rgba(frame: &NdiVideoFrameV2) -> Option<(u32, u32, Vec<u8>)> {
    let width = frame.xres.max(0) as u32;
    let height = frame.yres.max(0) as u32;
    if width == 0 || height == 0 || frame.p_data.is_null() {
        return None;
    }
    let mut rgba = vec![0u8; width as usize * height as usize * 4];
    let ptr = frame.p_data as *const u8;
    match frame.fourcc {
        FOURCC_RGBA | FOURCC_RGBX | FOURCC_BGRA | FOURCC_BGRX => {
            let stride = if frame.line_stride_in_bytes > 0 {
                frame.line_stride_in_bytes as usize
            } else {
                width as usize * 4
            };
            for y in 0..height as usize {
                let row =
                    unsafe { std::slice::from_raw_parts(ptr.add(y * stride), width as usize * 4) };
                let out = &mut rgba[y * width as usize * 4..(y + 1) * width as usize * 4];
                for (x, px) in row.chunks_exact(4).enumerate() {
                    let dst = &mut out[x * 4..x * 4 + 4];
                    match frame.fourcc {
                        FOURCC_RGBA | FOURCC_RGBX => {
                            dst[0] = px[0];
                            dst[1] = px[1];
                            dst[2] = px[2];
                            dst[3] = if frame.fourcc == FOURCC_RGBA {
                                px[3]
                            } else {
                                255
                            };
                        }
                        _ => {
                            dst[0] = px[2];
                            dst[1] = px[1];
                            dst[2] = px[0];
                            dst[3] = if frame.fourcc == FOURCC_BGRA {
                                px[3]
                            } else {
                                255
                            };
                        }
                    }
                }
            }
        }
        FOURCC_UYVY => {
            let stride = if frame.line_stride_in_bytes > 0 {
                frame.line_stride_in_bytes as usize
            } else {
                width as usize * 2
            };
            for y in 0..height as usize {
                let row =
                    unsafe { std::slice::from_raw_parts(ptr.add(y * stride), width as usize * 2) };
                let out = &mut rgba[y * width as usize * 4..(y + 1) * width as usize * 4];
                for x in (0..width as usize).step_by(2) {
                    let base = x * 2;
                    if base + 3 >= row.len() {
                        break;
                    }
                    let u = row[base + 1];
                    let v = row[base + 3];
                    let px0 = uyvy_to_rgba(row[base], u, v);
                    out[x * 4..x * 4 + 4].copy_from_slice(&px0);
                    if x + 1 < width as usize {
                        let px1 = uyvy_to_rgba(row[base + 2], u, v);
                        out[(x + 1) * 4..(x + 1) * 4 + 4].copy_from_slice(&px1);
                    }
                }
            }
        }
        _ => return None,
    }
    Some((width, height, rgba))
}

fn audio_to_interleaved(frame: &NdiAudioFrameV3) -> (u32, Vec<f32>) {
    let rate = frame.sample_rate.max(1) as u32;
    let channels = frame.no_channels.max(1) as usize;
    let samples = frame.no_samples.max(0) as usize;
    if samples == 0 || frame.p_data.is_null() || frame.fourcc != FOURCC_FLTP {
        return (rate, Vec::new());
    }
    let stride = if frame.channel_stride_in_bytes > 0 {
        frame.channel_stride_in_bytes as usize
    } else {
        samples * 4
    };
    let base = frame.p_data as *const u8;
    let mut interleaved = vec![0.0f32; samples * 2];
    let read_plane = |channel: usize, index: usize| -> f32 {
        let offset = channel.min(channels - 1) * stride + index * 4;
        let ptr = unsafe { base.add(offset) } as *const f32;
        unsafe { *ptr }
    };
    for index in 0..samples {
        let left = read_plane(0, index);
        let right = if channels > 1 {
            read_plane(1, index)
        } else {
            left
        };
        interleaved[index * 2] = left;
        interleaved[index * 2 + 1] = right;
    }
    (rate, interleaved)
}

fn resample_to_48k(samples: &[f32], from_rate: u32) -> Vec<f32> {
    if from_rate == ENGINE_SAMPLE_RATE || from_rate == 0 {
        return samples.to_vec();
    }
    let input_frames = samples.len() / ENGINE_CHANNELS as usize;
    if input_frames == 0 {
        return Vec::new();
    }
    let ratio = from_rate as f64 / ENGINE_SAMPLE_RATE as f64;
    let out_frames = ((input_frames as f64) / ratio).round().max(1.0) as usize;
    let mut out = vec![0.0f32; out_frames * ENGINE_CHANNELS as usize];
    for out_index in 0..out_frames {
        let pos = out_index as f64 * ratio;
        let idx = pos.floor() as usize;
        let frac = (pos - idx as f64) as f32;
        let next = (idx + 1).min(input_frames - 1);
        for channel in 0..ENGINE_CHANNELS as usize {
            let a = samples[idx * ENGINE_CHANNELS as usize + channel];
            let b = samples[next * ENGINE_CHANNELS as usize + channel];
            out[out_index * ENGINE_CHANNELS as usize + channel] = a + (b - a) * frac;
        }
    }
    out
}

pub fn start_capture(request: NdiCaptureRequest) -> Result<Box<dyn MediaHandle>, String> {
    let api = load_ndi()?;
    let wanted = request.source_name.trim().to_string();
    if wanted.is_empty() {
        return Err("No NDI source selected.".into());
    }
    let source = find_source(api, &wanted, 10_000)?;
    let name_c =
        CString::new(source.name.clone()).map_err(|_| "invalid NDI source name".to_string())?;
    let url_c = if source.url.is_empty() {
        None
    } else {
        Some(CString::new(source.url.clone()).map_err(|_| "invalid NDI source URL".to_string())?)
    };
    let recv_name = CString::new("Live Psalm Native NDI Input").unwrap();
    let settings = NdiRecvCreateV3 {
        source_to_connect_to: NdiSource {
            p_ndi_name: name_c.as_ptr(),
            p_url_address: url_c
                .as_ref()
                .map_or(std::ptr::null(), |value| value.as_ptr()),
        },
        // Configured via the persisted NDI settings (defaults: RGBX/RGBA,
        // highest bandwidth).
        color_format: request.config.color_format.code(),
        bandwidth: request.config.bandwidth.code(),
        allow_video_fields: false,
        p_ndi_recv_name: recv_name.as_ptr(),
    };
    let receiver = unsafe { (api.recv_create)(&settings) };
    if receiver.is_null() {
        return Err("Could not create the NDI receiver.".into());
    }
    let stop = Arc::new(AtomicBool::new(false));
    let thread_stop = stop.clone();
    let store = request.store;
    let audio_ring = request.audio_ring;
    let status = request.status;
    let timebase = request.timebase;
    let key = request.key;
    let receiver_addr = receiver as usize;
    let thread = thread::Builder::new()
        .name("broadcast-ndi-capture".into())
        .spawn(move || {
            let receiver = receiver_addr as *mut c_void;
            let mut sequence = 0u64;
            let mut errors_in_row = 0u32;
            while !thread_stop.load(Ordering::Acquire) {
                let mut video = NdiVideoFrameV2::default();
                let mut audio = NdiAudioFrameV3::default();
                let frame_type = unsafe {
                    (api.recv_capture)(receiver, &mut video, &mut audio, std::ptr::null_mut(), 100)
                };
                match frame_type {
                    NDI_FRAME_VIDEO => {
                        if let Some((width, height, bytes)) = video_to_rgba(&video) {
                            let frame = VideoFrame {
                                width,
                                height,
                                rgba: Arc::from(bytes.into_boxed_slice()),
                                timestamp_us: timebase.now_us(),
                                media_pts_us: None,
                                sequence,
                            };
                            store.publish(&key, frame, 0.0);
                            sequence += 1;
                            errors_in_row = 0;
                        }
                        unsafe {
                            (api.recv_free_video)(receiver, &video);
                        }
                    }
                    NDI_FRAME_AUDIO => {
                        if let Some(ring) = &audio_ring {
                            let (rate, samples) = audio_to_interleaved(&audio);
                            if !samples.is_empty() {
                                let resampled = resample_to_48k(&samples, rate);
                                ring.push_slice(&resampled);
                            }
                        }
                        unsafe {
                            (api.recv_free_audio)(receiver, &audio);
                        }
                    }
                    NDI_FRAME_ERROR => {
                        errors_in_row += 1;
                        if errors_in_row >= 5 {
                            status.fail("NDI source connection lost or unavailable.");
                            break;
                        }
                        thread::sleep(Duration::from_millis(100));
                    }
                    NDI_FRAME_NONE | _ => {}
                }
            }
            unsafe {
                (api.recv_destroy)(receiver);
            }
            status.finish();
        })
        .map_err(|error| format!("could not spawn NDI capture thread: {error}"))?;
    Ok(Box::new(NdiHandle {
        stop,
        thread: Some(thread),
    }))
}
