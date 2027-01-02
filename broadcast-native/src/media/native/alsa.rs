//! Minimal ALSA capture/playback backend loaded dynamically from
//! `libasound.so.2` with `dlopen`.
//!
//! The workspace has no ALSA development headers/symlinks, so direct FFI is
//! used instead of a build-time link dependency. If libasound is absent the
//! backend reports an explicit error (no fake devices). All hardware I/O runs
//! in dedicated blocking threads; real-time mixing never calls ALSA directly.

use std::ffi::{CStr, CString};
use std::os::raw::{c_char, c_int, c_long, c_uint, c_ulong, c_void};
use std::ptr;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, OnceLock};
use std::thread::{self, JoinHandle};

use crate::media::clock::{AudioFormat, CaptureConverter};
use crate::media::engine::{
    AudioCaptureRequest, AudioMonitorRequest, MediaHandle, MediaThreadStatus, MediaTimebase,
};
use crate::media::mixer::{ENGINE_CHANNELS, ENGINE_SAMPLE_RATE, PcmRing};
use crate::media::video::{AudioDeviceInfo, VideoDirection};

const SND_PCM_STREAM_PLAYBACK: c_int = 0;
const SND_PCM_STREAM_CAPTURE: c_int = 1;
const SND_PCM_FORMAT_S16_LE: c_int = 2;
const SND_PCM_ACCESS_RW_INTERLEAVED: c_int = 3;

type SndPcmOpen = unsafe extern "C" fn(*mut *mut c_void, *const c_char, c_int, c_int) -> c_int;
type SndPcmClose = unsafe extern "C" fn(*mut c_void) -> c_int;
type SndPcmSetParams =
    unsafe extern "C" fn(*mut c_void, c_int, c_int, c_uint, c_uint, c_int, c_uint) -> c_int;
type SndPcmReadWrite = unsafe extern "C" fn(*mut c_void, *mut c_void, c_ulong) -> c_long;
type SndPcmWrite = unsafe extern "C" fn(*mut c_void, *const c_void, c_ulong) -> c_long;
type SndPcmRecover = unsafe extern "C" fn(*mut c_void, c_int, c_int) -> c_int;
type SndPcmPrepare = unsafe extern "C" fn(*mut c_void) -> c_int;
type SndPcmDrop = unsafe extern "C" fn(*mut c_void) -> c_int;
type SndPcmGetParams = unsafe extern "C" fn(*mut c_void, *mut c_ulong, *mut c_ulong) -> c_int;
type SndStrError = unsafe extern "C" fn(c_int) -> *const c_char;
type SndDeviceNameHint = unsafe extern "C" fn(c_int, *const c_char, *mut *mut *mut c_void) -> c_int;
type SndDeviceNameGetHint = unsafe extern "C" fn(*const c_void, *const c_char) -> *mut c_char;
type SndDeviceNameFreeHint = unsafe extern "C" fn(*mut *mut c_void) -> c_int;

struct AlsaApi {
    _handle: *mut c_void,
    open: SndPcmOpen,
    close: SndPcmClose,
    set_params: SndPcmSetParams,
    readi: SndPcmReadWrite,
    writei: SndPcmWrite,
    recover: SndPcmRecover,
    prepare: SndPcmPrepare,
    drop_pcm: SndPcmDrop,
    get_params: SndPcmGetParams,
    strerror: SndStrError,
    device_name_hint: SndDeviceNameHint,
    device_name_get_hint: SndDeviceNameGetHint,
    device_name_free_hint: SndDeviceNameFreeHint,
}

unsafe impl Send for AlsaApi {}
unsafe impl Sync for AlsaApi {}

static API: OnceLock<Option<Arc<AlsaApi>>> = OnceLock::new();

fn load_symbol(handle: *mut c_void, name: &[u8]) -> Option<*mut c_void> {
    let pointer = unsafe { libc::dlsym(handle, name.as_ptr() as *const c_char) };
    if pointer.is_null() {
        None
    } else {
        Some(pointer)
    }
}

fn api() -> Option<Arc<AlsaApi>> {
    API.get_or_init(|| unsafe {
        let handle = libc::dlopen(
            b"libasound.so.2\0".as_ptr() as *const c_char,
            libc::RTLD_NOW | libc::RTLD_LOCAL,
        );
        if handle.is_null() {
            return None;
        }
        macro_rules! sym {
            ($name:literal, $ty:ty) => {{
                let value = load_symbol(handle, concat!($name, "\0").as_bytes())?;
                std::mem::transmute::<*mut c_void, $ty>(value)
            }};
        }
        let api = AlsaApi {
            _handle: handle,
            open: sym!("snd_pcm_open", SndPcmOpen),
            close: sym!("snd_pcm_close", SndPcmClose),
            set_params: sym!("snd_pcm_set_params", SndPcmSetParams),
            readi: sym!("snd_pcm_readi", SndPcmReadWrite),
            writei: sym!("snd_pcm_writei", SndPcmWrite),
            recover: sym!("snd_pcm_recover", SndPcmRecover),
            prepare: sym!("snd_pcm_prepare", SndPcmPrepare),
            drop_pcm: sym!("snd_pcm_drop", SndPcmDrop),
            get_params: sym!("snd_pcm_get_params", SndPcmGetParams),
            strerror: sym!("snd_strerror", SndStrError),
            device_name_hint: sym!("snd_device_name_hint", SndDeviceNameHint),
            device_name_get_hint: sym!("snd_device_name_get_hint", SndDeviceNameGetHint),
            device_name_free_hint: sym!("snd_device_name_free_hint", SndDeviceNameFreeHint),
        };
        Some(Arc::new(api))
    })
    .clone()
}

fn error_string(api: &AlsaApi, code: c_int) -> String {
    unsafe {
        let ptr = (api.strerror)(code);
        if ptr.is_null() {
            format!("ALSA error {code}")
        } else {
            CStr::from_ptr(ptr).to_string_lossy().into_owned()
        }
    }
}

struct AlsaPcm {
    api: Arc<AlsaApi>,
    pcm: *mut c_void,
    format: AudioFormat,
    period_frames: u32,
}

unsafe impl Send for AlsaPcm {}

impl Drop for AlsaPcm {
    fn drop(&mut self) {
        unsafe {
            (self.api.drop_pcm)(self.pcm);
            (self.api.close)(self.pcm);
        }
    }
}

impl AlsaPcm {
    fn open(
        api: &Arc<AlsaApi>,
        device: &str,
        capture: bool,
        requested: AudioFormat,
    ) -> Result<Self, String> {
        let c_name = CString::new(device).map_err(|_| "invalid ALSA device name".to_string())?;
        let mut channel_candidates = Vec::new();
        for candidate in [requested.channels.max(1), 2, 1] {
            if !channel_candidates.contains(&candidate) {
                channel_candidates.push(candidate);
            }
        }
        let mut rate_candidates = Vec::new();
        for candidate in [
            requested.sample_rate.max(8_000),
            48_000,
            44_100,
            32_000,
            16_000,
        ] {
            if !rate_candidates.contains(&candidate) {
                rate_candidates.push(candidate);
            }
        }
        let stream = if capture {
            SND_PCM_STREAM_CAPTURE
        } else {
            SND_PCM_STREAM_PLAYBACK
        };
        let mut last_error = format!("could not open ALSA device '{device}'");
        for channels in channel_candidates {
            for rate in &rate_candidates {
                let mut pcm: *mut c_void = ptr::null_mut();
                let open = unsafe { (api.open)(&mut pcm, c_name.as_ptr(), stream, 0) };
                if open < 0 {
                    last_error = format!(
                        "could not open ALSA device '{device}': {}",
                        error_string(api, open)
                    );
                    continue;
                }
                // 20 ms requested latency; ALSA picks a supported period.
                let set = unsafe {
                    (api.set_params)(
                        pcm,
                        SND_PCM_FORMAT_S16_LE,
                        SND_PCM_ACCESS_RW_INTERLEAVED,
                        channels as c_uint,
                        *rate,
                        1,
                        20_000,
                    )
                };
                if set < 0 {
                    last_error = format!(
                        "ALSA device '{device}' rejected {rate} Hz/{channels} ch: {}",
                        error_string(api, set)
                    );
                    unsafe {
                        (api.close)(pcm);
                    }
                    continue;
                }
                unsafe {
                    (api.prepare)(pcm);
                }
                let mut buffer_frames: c_ulong = 0;
                let mut period_frames: c_ulong = 0;
                let _query =
                    unsafe { (api.get_params)(pcm, &mut buffer_frames, &mut period_frames) };
                let format = AudioFormat {
                    sample_rate: *rate,
                    channels: channels as u16,
                };
                let pcm = Self {
                    api: api.clone(),
                    pcm,
                    format,
                    period_frames: period_frames.min(u32::MAX as c_ulong) as u32,
                };
                return Ok(pcm);
            }
        }
        Err(last_error)
    }

    fn read_i16(&self, buffer: &mut [i16]) -> Result<usize, String> {
        let frames = buffer.len() / self.format.channels.max(1) as usize;
        if frames == 0 {
            return Ok(0);
        }
        let read = unsafe {
            (self.api.readi)(
                self.pcm,
                buffer.as_mut_ptr() as *mut c_void,
                frames as c_ulong,
            )
        };
        if read < 0 {
            let error = read as c_int;
            let recovered = unsafe { (self.api.recover)(self.pcm, error, 1) };
            if recovered < 0 {
                return Err(format!(
                    "ALSA capture error: {}",
                    error_string(&self.api, recovered)
                ));
            }
            return Ok(0);
        }
        Ok(read as usize)
    }

    fn write_i16(&self, buffer: &[i16]) -> Result<usize, String> {
        let channels = self.format.channels.max(1) as usize;
        let frames = buffer.len() / channels;
        if frames == 0 {
            return Ok(0);
        }
        let written = unsafe {
            (self.api.writei)(
                self.pcm,
                buffer.as_ptr() as *const c_void,
                frames as c_ulong,
            )
        };
        if written < 0 {
            let error = written as c_int;
            let recovered = unsafe { (self.api.recover)(self.pcm, error, 1) };
            if recovered < 0 {
                return Err(format!(
                    "ALSA playback error: {}",
                    error_string(&self.api, recovered)
                ));
            }
            return Ok(0);
        }
        Ok(written as usize)
    }
}

fn hint_string(api: &AlsaApi, hint: *const c_void, id: &str) -> Option<String> {
    let c_id = CString::new(id).ok()?;
    unsafe {
        let ptr = (api.device_name_get_hint)(hint, c_id.as_ptr());
        if ptr.is_null() {
            return None;
        }
        let value = CStr::from_ptr(ptr).to_string_lossy().into_owned();
        libc::free(ptr as *mut c_void);
        Some(value)
    }
}

/// Enumerate ALSA PCM names through `snd_device_name_hint`. This reflects the
/// real ALSA/PipeWire/Pulse plugin configuration; devices that are absent are
/// simply not listed.
fn enumerate_devices(api: &Arc<AlsaApi>, input: bool) -> Result<Vec<AudioDeviceInfo>, String> {
    let iface = CString::new("pcm").map_err(|_| "invalid ALSA iface".to_string())?;
    let mut hints: *mut *mut c_void = ptr::null_mut();
    let result = unsafe { (api.device_name_hint)(-1, iface.as_ptr(), &mut hints as *mut _) };
    if result < 0 {
        return Err(error_string(api, result));
    }
    let mut devices = Vec::new();
    let mut seen = std::collections::HashSet::new();
    unsafe {
        let mut cursor = hints;
        while !cursor.is_null() && !(*cursor).is_null() {
            let hint = *cursor as *const c_void;
            let name = hint_string(api, hint, "NAME").unwrap_or_default();
            let desc = hint_string(api, hint, "DESC").unwrap_or_default();
            let ioid = hint_string(api, hint, "IOID");
            let direction_ok = match ioid.as_deref() {
                Some("Input") => input,
                Some("Output") => !input,
                _ => true,
            };
            let meaningful = name == "default"
                || name == "pulse"
                || name == "pipewire"
                || name.starts_with("sysdefault")
                || name.starts_with("hw:")
                || name.starts_with("plughw:")
                || name.starts_with("front:")
                || name.starts_with("dsnoop")
                || name.starts_with("dmix")
                || name.starts_with("jack");
            if direction_ok && meaningful && !name.is_empty() && seen.insert(name.clone()) {
                let friendly = if desc.is_empty() {
                    name.clone()
                } else {
                    let first = desc.lines().next().unwrap_or(&name);
                    if first == name {
                        name.clone()
                    } else {
                        format!("{name} · {first}")
                    }
                };
                devices.push(AudioDeviceInfo {
                    id: name.clone(),
                    name: friendly,
                    direction: if input {
                        VideoDirection::Input
                    } else {
                        VideoDirection::Output
                    },
                    is_default: name == "default",
                    sample_rates: vec![48_000, 44_100, 32_000, 16_000],
                    channels: 2,
                });
            }
            cursor = cursor.add(1);
        }
        if !hints.is_null() {
            (api.device_name_free_hint)(hints);
        }
    }
    devices.sort_by(|a, b| {
        b.is_default
            .cmp(&a.is_default)
            .then_with(|| a.id.cmp(&b.id))
    });
    Ok(devices)
}

pub fn list_audio_inputs() -> Result<Vec<AudioDeviceInfo>, String> {
    let Some(api) = api() else {
        return Err("libasound.so.2 is not available".into());
    };
    enumerate_devices(&api, true)
}

pub fn list_audio_outputs() -> Result<Vec<AudioDeviceInfo>, String> {
    let Some(api) = api() else {
        return Err("libasound.so.2 is not available".into());
    };
    enumerate_devices(&api, false)
}

struct ThreadedHandle {
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

impl MediaHandle for ThreadedHandle {
    fn stop(&mut self) {
        self.stop.store(true, Ordering::Release);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

impl Drop for ThreadedHandle {
    fn drop(&mut self) {
        self.stop();
    }
}

/// Start a blocking ALSA capture worker that converts the negotiated device
/// format to the engine's 48 kHz stereo float ring.
pub fn start_capture(request: AudioCaptureRequest) -> Result<Box<dyn MediaHandle>, String> {
    let Some(api) = api() else {
        return Err("libasound.so.2 is not available".into());
    };
    let pcm = AlsaPcm::open(&api, &request.device_id, true, request.format)?;
    let negotiated = pcm.format;
    request.status.set_negotiated_format(negotiated);
    let stop = Arc::new(AtomicBool::new(false));
    let thread_stop = stop.clone();
    let status = request.status.clone();
    let ring = request.ring.clone();
    let _ = request.timebase;
    let thread = thread::Builder::new()
        .name("broadcast-alsa-capture".into())
        .spawn(move || {
            let output_format = AudioFormat {
                sample_rate: ENGINE_SAMPLE_RATE,
                channels: ENGINE_CHANNELS,
            };
            let mut converter = CaptureConverter::new(negotiated, output_format);
            let frames = pcm.period_frames.clamp(64, 1024) as usize;
            let mut input = vec![0i16; frames * negotiated.channels.max(1) as usize];
            let mut output = Vec::with_capacity(frames * 2 + 64);
            while !thread_stop.load(Ordering::Acquire) {
                match pcm.read_i16(&mut input) {
                    Ok(0) => continue,
                    Ok(read_frames) => {
                        let samples = read_frames * negotiated.channels.max(1) as usize;
                        converter.convert_i16(&input[..samples], &mut output);
                        ring.push_slice(&output);
                    }
                    Err(error) => {
                        if !thread_stop.load(Ordering::Acquire) {
                            status.fail(error);
                        }
                        return;
                    }
                }
            }
            status.finish();
        })
        .map_err(|error| format!("could not spawn ALSA capture thread: {error}"))?;
    Ok(Box::new(ThreadedHandle {
        stop,
        thread: Some(thread),
    }))
}

/// Start a blocking ALSA playback worker for confidence monitoring. The
/// monitor ring is a one-way sink: its samples are never routed back into
/// capture or the programme mixer.
pub fn start_monitor(request: AudioMonitorRequest) -> Result<Box<dyn MediaHandle>, String> {
    let Some(api) = api() else {
        return Err("libasound.so.2 is not available".into());
    };
    let pcm = AlsaPcm::open(&api, &request.device_id, false, request.format)?;
    request.status.set_negotiated_format(pcm.format);
    let stop = Arc::new(AtomicBool::new(false));
    let thread_stop = stop.clone();
    let status = request.status.clone();
    let ring: Arc<PcmRing> = request.ring.clone();
    let _ = request.timebase;
    let thread = thread::Builder::new()
        .name("broadcast-alsa-monitor".into())
        .spawn(move || {
            let frames = pcm.period_frames.clamp(64, 1024) as usize;
            let mut float_buf = vec![0.0f32; frames * 2];
            let mut int_buf = vec![0i16; frames * 2];
            while !thread_stop.load(Ordering::Acquire) {
                let got = ring.pop_slice(&mut float_buf);
                let sample_len = got;
                for (index, value) in float_buf[..sample_len].iter().enumerate() {
                    int_buf[index] = (value.clamp(-1.0, 1.0) * 32767.0) as i16;
                }
                if sample_len < int_buf.len() {
                    int_buf[sample_len..].fill(0);
                }
                if let Err(error) = pcm.write_i16(&int_buf) {
                    if !thread_stop.load(Ordering::Acquire) {
                        status.fail(error);
                    }
                    return;
                }
            }
            status.finish();
        })
        .map_err(|error| format!("could not spawn ALSA monitor thread: {error}"))?;
    Ok(Box::new(ThreadedHandle {
        stop,
        thread: Some(thread),
    }))
}

#[allow(dead_code)]
fn _keep_types(_: MediaTimebase, _: &MediaThreadStatus) {}
