use broadcast_core::media::{
    MediaEngine, MediaRequirements, NativePlatform, VideoSourceKind, VideoSourceRequirement,
};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

#[test]
fn capture_display_window_browser_real() {
    let display = ":97";
    let mut xvfb = Command::new("Xvfb")
        .args([display, "-screen", "0", "640x480x24"])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .expect("Xvfb");
    std::thread::sleep(Duration::from_millis(700));
    unsafe {
        std::env::set_var("DISPLAY", display);
    }
    let mut xmessage = Command::new("xmessage")
        .args([
            "-geometry",
            "240x140+20+30",
            "-bg",
            "#cc3344",
            "-fg",
            "white",
            "Window Capture Test",
        ])
        .env("DISPLAY", display)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .expect("xmessage");
    std::thread::sleep(Duration::from_millis(700));
    let mut engine = MediaEngine::new(Box::new(NativePlatform::new()));
    engine.start(1);
    let cat = engine.catalog().clone();
    println!(
        "DISPLAYS {:?}\nWINDOWS {:?}\nNDI {:?}/{:?}",
        cat.desktop_displays, cat.desktop_windows, cat.ndi_runtime, cat.ndi_error
    );
    assert!(!cat.desktop_displays.is_empty(), "display enumeration");
    let window = cat
        .desktop_windows
        .iter()
        .find(|w| w.title.to_ascii_lowercase().contains("xmessage"))
        .cloned();
    println!("PICKED WINDOW {:?}", window);
    let mut reqs = vec![
        VideoSourceRequirement {
            key: format!("desktop:{display}"), label: "Display".into(), kind: VideoSourceKind::Display, device_id: display.into(), element_id: "e1".into(), src: String::new(), requested_width: 0, requested_height: 0, requested_fps: 5, loop_playback: false, audio_enabled: false, volume: 0.0, playback_rate: 1.0,
        },
        VideoSourceRequirement {
            key: "browser:test:data".into(), label: "Browser".into(), kind: VideoSourceKind::Browser, device_id: String::new(), element_id: "e3".into(), src: "data:text/html,<html><body style='margin:0;background:rgb(20,140,220)'><h1 style='color:white'>Hello</h1></body></html>".into(), requested_width: 320, requested_height: 180, requested_fps: 5, loop_playback: false, audio_enabled: false, volume: 0.0, playback_rate: 1.0,
        },
    ];
    if let Some(w) = window {
        reqs.push(VideoSourceRequirement {
            key: format!("desktop:{}", w.id),
            label: "Window".into(),
            kind: VideoSourceKind::Window,
            device_id: w.id.clone(),
            element_id: "e2".into(),
            src: String::new(),
            requested_width: 0,
            requested_height: 0,
            requested_fps: 5,
            loop_playback: false,
            audio_enabled: false,
            volume: 0.0,
            playback_rate: 1.0,
        });
    }
    let req = MediaRequirements {
        video_sources: reqs,
        ..MediaRequirements::default()
    };
    let start = Instant::now();
    let mut ok = false;
    while start.elapsed() < Duration::from_secs(12) {
        let now = start.elapsed().as_millis() as u64 + 100;
        engine.sync(&req, now);
        std::thread::sleep(Duration::from_millis(120));
        let diag = engine.diagnostics();
        let active = diag
            .video
            .sources
            .iter()
            .filter(|s| s.frames_received > 0)
            .count();
        if active >= req.video_sources.len() {
            ok = true;
            break;
        }
    }
    let diag = engine.diagnostics();
    for s in &diag.video.sources {
        println!(
            "SOURCE {} kind={:?} phase={:?} frames={} {}x{} fps={:.1} msg={:?}",
            s.key, s.kind, s.phase, s.frames_received, s.width, s.height, s.fps, s.message
        );
    }
    let store = engine.frames();
    for key in ["desktop::97", "browser:test:data"] {
        if let Some(f) = store.latest(key) {
            let (w, h) = (f.width, f.height);
            let mid = ((h / 2) as usize * w as usize + (w / 2) as usize) * 4;
            println!(
                "FRAME {} {}x{} center={:?}",
                key,
                w,
                h,
                &f.rgba[mid..mid + 4]
            );
        }
    }
    engine.stop();
    let _ = xmessage.kill();
    let _ = xmessage.wait();
    let _ = xvfb.kill();
    let _ = xvfb.wait();
    assert!(ok, "all captures received frames: {:?}", diag.video.sources);
}
