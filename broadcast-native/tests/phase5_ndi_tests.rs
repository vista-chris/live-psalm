use broadcast_core::audio::AudioChannelKind;
use broadcast_core::media::{
    AudioChannelRequirement, AudioChannelSource, AudioEngineSettings, MediaEngine,
    MediaRequirements, NativePlatform, VideoSourceKind, VideoSourceRequirement,
};
use std::ffi::{CString, c_char, c_int, c_void};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

#[repr(C)]
struct SendCreate {
    name: *const c_char,
    groups: *const c_char,
    clock_video: bool,
    clock_audio: bool,
}
#[repr(C)]
#[derive(Default)]
struct VideoFrame {
    xres: c_int,
    yres: c_int,
    fourcc: u32,
    fr_n: c_int,
    fr_d: c_int,
    aspect: f32,
    fmt: c_int,
    timecode: i64,
    data: *mut u8,
    stride: c_int,
    metadata: *const c_char,
    timestamp: i64,
}
#[repr(C)]
#[derive(Default)]
struct AudioFrame {
    sample_rate: c_int,
    no_channels: c_int,
    no_samples: c_int,
    timecode: i64,
    fourcc: u32,
    data: *mut u8,
    stride: c_int,
    metadata: *const c_char,
    timestamp: i64,
}
type InitFn = unsafe extern "C" fn() -> bool;
type SendCreateFn = unsafe extern "C" fn(*const SendCreate) -> *mut c_void;
type SendDestroyFn = unsafe extern "C" fn(*mut c_void);
type SendVideoFn = unsafe extern "C" fn(*mut c_void, *const VideoFrame);
type SendAudioFn = unsafe extern "C" fn(*mut c_void, *const AudioFrame);

unsafe fn sym<T: Copy>(h: *mut c_void, n: &str) -> T {
    let c = CString::new(n).unwrap();
    let p = unsafe { libc::dlsym(h, c.as_ptr()) };
    assert!(!p.is_null(), "missing symbol {n}");
    unsafe { std::mem::transmute_copy::<*mut c_void, T>(&p) }
}

fn fourcc(s: &[u8; 4]) -> u32 {
    u32::from_le_bytes(*s)
}
const FLTP: u32 = u32::from_le_bytes(*b"FLTp");

#[test]
fn ndi_real_video_and_audio_reception() {
    let home = std::env::var("HOME").unwrap_or_default();
    let path = std::env::var("NDI_RUNTIME_DIR")
        .ok()
        .map(|d| format!("{}/libndi.so.6", d.trim_end_matches('/')))
        .filter(|p| std::path::Path::new(p).exists())
        .unwrap_or_else(|| format!("{home}/.local/opt/ndi-sdk/lib/libndi.so.6"));
    if !std::path::Path::new(&path).exists() {
        eprintln!("NDI runtime unavailable; skipping live NDI test");
        return;
    }
    unsafe {
        std::env::set_var(
            "NDI_RUNTIME_DIR",
            std::path::Path::new(&path).parent().unwrap(),
        );
    }
    let cpath = CString::new(path.clone()).unwrap();
    let lib = unsafe { libc::dlopen(cpath.as_ptr(), libc::RTLD_NOW | libc::RTLD_LOCAL) };
    assert!(!lib.is_null(), "dlopen NDI runtime");
    let init: InitFn = unsafe { sym(lib, "NDIlib_initialize") };
    assert!(unsafe { init() });
    let send_create: SendCreateFn = unsafe { sym(lib, "NDIlib_send_create") };
    let send_destroy: SendDestroyFn = unsafe { sym(lib, "NDIlib_send_destroy") };
    let send_video: SendVideoFn = unsafe { sym(lib, "NDIlib_send_send_video_v2") };
    let send_audio: SendAudioFn = unsafe { sym(lib, "NDIlib_send_send_audio_v3") };
    let name = CString::new("Live Psalm NDI Test").unwrap();
    let settings = SendCreate {
        name: name.as_ptr(),
        groups: std::ptr::null(),
        clock_video: true,
        clock_audio: false,
    };
    let sender = unsafe { send_create(&settings) };
    assert!(!sender.is_null(), "create NDI sender");
    let sender_addr = sender as usize;
    let stop = Arc::new(AtomicBool::new(false));
    let thread_stop = stop.clone();
    let sender_thread = std::thread::spawn(move || {
        let sender = sender_addr as *mut c_void;
        // 320x180 RGBA moving-ish test image
        let w = 320usize;
        let h = 180usize;
        let mut rgba = vec![255u8; w * h * 4];
        let mut audio = vec![0.0f32; 960];
        let mut seq = 0i64;
        while !thread_stop.load(Ordering::Relaxed) {
            let frame_start = Instant::now();
            for y in 0..h {
                for x in 0..w {
                    let i = (y * w + x) * 4;
                    rgba[i] = ((x as f32 / w as f32) * 255.0) as u8;
                    rgba[i + 1] = ((y as f32 / h as f32) * 255.0) as u8;
                    rgba[i + 2] = ((seq as usize * 7 + x) % 255) as u8;
                    rgba[i + 3] = 255;
                }
            }
            let vf = VideoFrame {
                xres: w as c_int,
                yres: h as c_int,
                fourcc: fourcc(b"RGBA"),
                fr_n: 30,
                fr_d: 1,
                aspect: 16.0 / 9.0,
                fmt: 1,
                timecode: i64::MAX,
                data: rgba.as_mut_ptr(),
                stride: (w * 4) as c_int,
                metadata: std::ptr::null(),
                timestamp: 0,
            };
            unsafe {
                send_video(sender, &vf);
            }
            // audio 480 frames, 440 Hz stereo planar FLTP
            for k in 0..480 {
                let t = (seq as f32 / 30.0) + k as f32 / 48000.0;
                let v = (t * 2.0 * std::f32::consts::PI * 440.0).sin() * 0.25;
                audio[k] = v;
                audio[480 + k] = v;
            }
            let af = AudioFrame {
                sample_rate: 48000,
                no_channels: 2,
                no_samples: 480,
                timecode: i64::MAX,
                fourcc: FLTP,
                data: audio.as_mut_ptr() as *mut u8,
                stride: 480 * 4,
                metadata: std::ptr::null(),
                timestamp: 0,
            };
            unsafe {
                send_audio(sender, &af);
            }
            seq += 1;
            let elapsed = frame_start.elapsed();
            if elapsed < Duration::from_millis(33) {
                std::thread::sleep(Duration::from_millis(33) - elapsed);
            }
        }
        unsafe {
            send_destroy(sender);
        }
    });
    std::thread::sleep(Duration::from_millis(1200));
    let mut engine = MediaEngine::new(Box::new(NativePlatform::new()));
    engine.start(1);
    engine.refresh_catalog(2);
    let cat = engine.catalog().clone();
    println!(
        "NDI runtime={:?} error={:?} sources={:?}",
        cat.ndi_runtime, cat.ndi_error, cat.ndi_sources
    );
    let Some(source) = cat
        .ndi_sources
        .iter()
        .find(|s| s.name.to_ascii_lowercase().contains("live psalm ndi test"))
        .cloned()
    else {
        stop.store(true, Ordering::Relaxed);
        let _ = sender_thread.join();
        panic!(
            "NDI test sender not discovered: {:?} ({:?})",
            cat.ndi_sources, cat.ndi_error
        );
    };
    let key = format!("browser:ndi-test:ndi://{}", source.name.replace(' ', "%20"));
    let video_req = VideoSourceRequirement {
        key: key.clone(),
        label: "NDI Test".into(),
        kind: VideoSourceKind::Ndi,
        device_id: source.name.clone(),
        element_id: "ndi-test".into(),
        src: String::new(),
        requested_width: 0,
        requested_height: 0,
        requested_fps: 30,
        loop_playback: false,
        audio_enabled: true,
        volume: 1.0,
        playback_rate: 1.0,
    };
    let audio_req = AudioChannelRequirement {
        key: "ndi:ndi-test".into(),
        label: "NDI Test audio".into(),
        kind: AudioChannelKind::Ndi,
        source: AudioChannelSource::Ndi {
            source_key: key.clone(),
        },
        gain: 1.0,
        muted: false,
        on_air: true,
    };
    let req = MediaRequirements {
        video_sources: vec![video_req],
        audio_channels: vec![audio_req],
        audio: AudioEngineSettings {
            mode: broadcast_core::audio::AudioSourceSetting::Program,
            ..AudioEngineSettings::default()
        },
        ndi: Default::default(),
        timestamp_ms: 0,
    };
    let start = Instant::now();
    let mut saw_video = false;
    let mut saw_audio = false;
    let mut last_diag = None;
    while start.elapsed() < Duration::from_secs(8) {
        engine.sync(&req, start.elapsed().as_millis() as u64 + 10);
        std::thread::sleep(Duration::from_millis(120));
        let diag = engine.diagnostics();
        if let Some(v) = diag
            .video
            .sources
            .iter()
            .find(|s| s.kind == VideoSourceKind::Ndi)
        {
            if v.frames_received > 0 {
                saw_video = true;
            }
            if diag.audio.scene_left > 0.01 || diag.audio.scene_right > 0.01 {
                saw_audio = true;
            }
            if saw_video && saw_audio {
                last_diag = Some((v.clone(), diag.audio.clone()));
                break;
            }
        }
    }
    let diag = engine.diagnostics();
    println!(
        "FINAL video={:?}",
        diag.video
            .sources
            .iter()
            .filter(|s| s.kind == VideoSourceKind::Ndi)
            .collect::<Vec<_>>()
    );
    println!(
        "FINAL audio scene_left={} scene_right={} errors={:?}",
        diag.audio.scene_left, diag.audio.scene_right, diag.audio.last_error
    );
    if let Some((v, a)) = &last_diag {
        println!(
            "SUCCESS NDI video {}x{} {} frames {:.1}fps; audio L={} R={}",
            v.width, v.height, v.frames_received, v.fps, a.scene_left, a.scene_right
        );
    }
    stop.store(true, Ordering::Relaxed);
    let _ = sender_thread.join();
    engine.stop();
    unsafe {
        libc::dlclose(lib);
    }
    assert!(saw_video, "NDI video frames not received");
    assert!(saw_audio, "NDI audio not mixed into Programme scene bus");
}
