use std::sync::Arc;
use std::time::{Duration, Instant};

use broadcast_core::broadcast_engine::{
    BroadcastEngine, BroadcastRecordingStatus, BroadcastSessionPhase, ProgrammeInputHub,
    ProgrammeVideoFrame,
};
use broadcast_core::config::{OutputSettings, RecordingFormat, RecordingQuality};

fn feed_loop(
    hub: &Arc<ProgrammeInputHub>,
    duration: Duration,
    frame: &Arc<[u8]>,
    stop: &std::sync::atomic::AtomicBool,
    text: bool,
) {
    let start = Instant::now();
    let mut next_video = Duration::ZERO;
    let mut next_audio = Duration::ZERO;
    let mut sequence = 1u64;
    while !stop.load(std::sync::atomic::Ordering::Relaxed) {
        let elapsed = start.elapsed();
        if elapsed >= next_video {
            hub.publish_video(ProgrammeVideoFrame {
                width: 320,
                height: 180,
                rgba: frame.clone(),
                timestamp_ms: elapsed.as_millis() as u64,
                sequence,
            });
            sequence += 1;
            next_video += Duration::from_millis(66);
        }
        if elapsed >= next_audio {
            let mut samples = vec![0.0f32; 960];
            for frame_idx in 0..480 {
                let t = (start.elapsed().as_secs_f32() + frame_idx as f32 / 48000.0)
                    * 2.0
                    * std::f32::consts::PI
                    * 440.0;
                let v = t.sin() * 0.2;
                samples[frame_idx * 2] = v;
                samples[frame_idx * 2 + 1] = v;
            }
            hub.audio_sink().ring().push_slice(&samples);
            next_audio += Duration::from_millis(10);
        }
        let _ = text;
        if elapsed >= duration {
            break;
        }
        std::thread::sleep(Duration::from_millis(2));
    }
}

#[test]
fn recording_engine_records_valid_mp4_or_reports_error() {
    let hub = Arc::new(ProgrammeInputHub::new());
    let mut engine = BroadcastEngine::new(hub.clone());
    // wait for capability detection snapshot
    let deadline = Instant::now() + Duration::from_secs(8);
    while Instant::now() < deadline && engine.snapshot().capabilities.is_none() {
        std::thread::sleep(Duration::from_millis(20));
    }
    let mut settings = OutputSettings::default();
    settings.resolution = "320x180".into();
    settings.fps = 15;
    settings.bitrate_kbps = 400;
    settings.audio_bitrate_kbps = 64;
    settings.audio_sample_rate = 48_000;
    settings.audio_channels = 2;
    settings.keyframe_interval_sec = 1;
    settings.recording_format = RecordingFormat::Mp4;
    settings.recording_quality = RecordingQuality::Stream;
    settings.adaptive_bitrate = false;
    let path = format!("/tmp/broadcast_native_p4_rec_{}.mp4", std::process::id());
    let _ = std::fs::remove_file(&path);
    let frame: Arc<[u8]> = {
        let mut pixels = vec![0u8; 320 * 180 * 4];
        for (i, px) in pixels.chunks_exact_mut(4).enumerate() {
            let x = i % 320;
            px[0] = (x * 255 / 319) as u8;
            px[1] = 40;
            px[2] = 180;
            px[3] = 255;
        }
        Arc::from(pixels.into_boxed_slice())
    };
    let t0 = Instant::now();
    engine
        .start_recording(settings.clone(), path.clone(), 1_700_000_000_000)
        .unwrap();
    println!("START CALLED at {:?}", t0.elapsed());
    let stop = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let feed_hub = hub.clone();
    let feed_stop = stop.clone();
    let feed_frame = frame.clone();
    let feeder = std::thread::spawn(move || {
        feed_loop(
            &feed_hub,
            Duration::from_secs(3),
            &feed_frame,
            &feed_stop,
            false,
        );
    });
    let deadline = Instant::now() + Duration::from_secs(8);
    let mut recording_seen = false;
    while Instant::now() < deadline {
        let snap = engine.snapshot();
        if snap.recording.status == BroadcastRecordingStatus::Recording && !recording_seen {
            recording_seen = true;
            println!("RECORDING SEEN at {:?}", t0.elapsed());
            break;
        }
        if snap.recording.status == BroadcastRecordingStatus::Failed {
            break;
        }
        std::thread::sleep(Duration::from_millis(25));
    }
    println!("AFTER START: {:#?}", engine.snapshot());
    assert!(recording_seen, "recording should start");
    std::thread::sleep(Duration::from_millis(1400));
    let before_stop = engine.snapshot();
    println!(
        "BEFORE STOP: status={:?} bytes={} frames={}",
        before_stop.recording.status,
        before_stop.recording.bytes_written,
        before_stop.recording.progress_frames
    );
    engine.stop_recording(1_700_000_002_000).unwrap();
    let final_snap = {
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            let snap = engine.snapshot();
            if matches!(
                snap.recording.status,
                BroadcastRecordingStatus::Finalized | BroadcastRecordingStatus::Failed
            ) {
                break snap;
            }
            if Instant::now() >= deadline {
                break snap;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
    };
    stop.store(true, std::sync::atomic::Ordering::Relaxed);
    let _ = feeder.join();
    println!("FINAL: {:#?}", final_snap.recording);
    println!("ERRORS: {:#?}", final_snap.errors);
    assert_eq!(final_snap.phase, BroadcastSessionPhase::Stopped);
    assert_eq!(
        final_snap.recording.status,
        BroadcastRecordingStatus::Finalized,
        "recording should finalize: {:?}",
        final_snap.recording.error
    );
    assert_eq!(final_snap.recording.finalized_valid, Some(true));
    let meta = std::fs::metadata(&path).unwrap();
    assert!(meta.len() > 1000);
}

#[test]
fn encoder_capability_detection_finds_x264_and_aac() {
    let caps = broadcast_core::broadcast_engine::detect_capabilities("ffmpeg", 1);
    println!("CAPS {:#?}", caps);
    assert!(caps.error.is_none());
    assert!(
        caps.video_encoders
            .iter()
            .any(|c| c.kind == broadcast_core::config::EncoderKind::LibX264 && c.available)
    );
    assert!(caps.audio_encoders.iter().any(|a| a == "aac"));
}

use std::process::{Command, Stdio};

fn make_test_frame() -> Arc<[u8]> {
    let mut pixels = vec![0u8; 320 * 180 * 4];
    for (i, px) in pixels.chunks_exact_mut(4).enumerate() {
        let x = i % 320;
        px[0] = (x * 255 / 319) as u8;
        px[1] = 40;
        px[2] = 180;
        px[3] = 255;
    }
    Arc::from(pixels.into_boxed_slice())
}

fn spawn_rtmp_listener(port: u16, path: &str) -> std::process::Child {
    Command::new("ffmpeg")
        .args([
            "-hide_banner",
            "-loglevel",
            "error",
            "-listen",
            "1",
            "-f",
            "flv",
            "-i",
            &format!("rtmp://127.0.0.1:{port}/live/test"),
            "-c",
            "copy",
            "-y",
            path,
        ])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .expect("spawn local RTMP listener")
}

fn wait_for_streaming(engine: &mut BroadcastEngine, timeout: Duration, name: &str) -> bool {
    let deadline = Instant::now() + timeout;
    while Instant::now() < deadline {
        let snap = engine.snapshot();
        if snap.destinations.iter().any(|dest| {
            dest.name == name
                && dest.status
                    == broadcast_core::broadcast_engine::BroadcastDestinationStatus::Streaming
        }) {
            return true;
        }
        std::thread::sleep(Duration::from_millis(40));
    }
    false
}

#[test]
fn rtmp_streaming_and_recording_are_independent_and_produce_valid_media() {
    let hub = Arc::new(ProgrammeInputHub::new());
    let mut config = broadcast_core::broadcast_engine::BroadcastEngineConfig::default();
    config.retry.max_attempts = 3;
    config.retry.base_delay_ms = 300;
    let mut engine = BroadcastEngine::with_config(hub.clone(), config);
    let deadline = Instant::now() + Duration::from_secs(8);
    while Instant::now() < deadline && engine.snapshot().capabilities.is_none() {
        std::thread::sleep(Duration::from_millis(20));
    }
    let port = 19450 + (std::process::id() % 200) as u16;
    let flv_path = format!("/tmp/broadcast_native_p4_rtmp_{}.flv", std::process::id());
    let mp4_path = format!("/tmp/broadcast_native_p4_simrec_{}.mp4", std::process::id());
    let _ = std::fs::remove_file(&flv_path);
    let _ = std::fs::remove_file(&mp4_path);
    let listener = spawn_rtmp_listener(port, &flv_path);
    std::thread::sleep(Duration::from_millis(300));
    let mut settings = OutputSettings::default();
    settings.resolution = "320x180".into();
    settings.fps = 15;
    settings.bitrate_kbps = 400;
    settings.audio_bitrate_kbps = 64;
    settings.keyframe_interval_sec = 1;
    settings.recording_format = RecordingFormat::Mp4;
    settings.recording_quality = RecordingQuality::Stream;
    settings.adaptive_bitrate = false;
    let destination = broadcast_core::config::Destination::new(
        "Local RTMP test",
        broadcast_core::config::DestinationPlatform::Custom,
        broadcast_core::config::StreamProtocol::Rtmp,
        format!("rtmp://127.0.0.1:{port}/live"),
        "test",
    );
    engine
        .start_streaming(
            vec![destination.clone()],
            settings.clone(),
            1_700_000_000_000,
        )
        .unwrap();
    let stop = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let feed_hub = hub.clone();
    let feed_stop = stop.clone();
    let frame = make_test_frame();
    let feeder = std::thread::spawn(move || {
        feed_loop(&feed_hub, Duration::from_secs(8), &frame, &feed_stop, false);
    });
    assert!(
        wait_for_streaming(&mut engine, Duration::from_secs(12), "Local RTMP test"),
        "RTMP destination did not reach Streaming: {:#?}",
        engine.snapshot()
    );
    let snap = engine.snapshot();
    assert_eq!(snap.encoders.len(), 1, "streaming uses one shared encoder");
    assert!(snap.encoders[0].encoded_frames > 0);
    // Start recording while streaming. With adaptive bitrate disabled and
    // Match-stream quality, recording shares the same encoder profile.
    engine
        .start_recording(settings.clone(), mp4_path.clone(), 1_700_000_001_000)
        .unwrap();
    let deadline = Instant::now() + Duration::from_secs(10);
    let mut recording_started = false;
    while Instant::now() < deadline {
        let snap = engine.snapshot();
        if snap.recording.status == BroadcastRecordingStatus::Recording {
            recording_started = true;
            break;
        }
        if snap.recording.status == BroadcastRecordingStatus::Failed {
            break;
        }
        std::thread::sleep(Duration::from_millis(40));
    }
    assert!(
        recording_started,
        "recording while streaming should start: {:#?}",
        engine.snapshot()
    );
    let snap = engine.snapshot();
    assert_eq!(
        snap.encoders.len(),
        1,
        "Match-stream recording shares the streaming encoder"
    );
    std::thread::sleep(Duration::from_millis(1200));
    // Stop recording only: streaming must continue.
    engine.stop_recording(1_700_000_002_000).unwrap();
    let deadline = Instant::now() + Duration::from_secs(10);
    let mut final_snap = engine.snapshot();
    while Instant::now() < deadline {
        final_snap = engine.snapshot();
        if matches!(
            final_snap.recording.status,
            BroadcastRecordingStatus::Finalized | BroadcastRecordingStatus::Failed
        ) {
            break;
        }
        std::thread::sleep(Duration::from_millis(40));
    }
    assert_eq!(
        final_snap.recording.status,
        BroadcastRecordingStatus::Finalized,
        "{:?}",
        final_snap.recording.error
    );
    assert_eq!(final_snap.recording.finalized_valid, Some(true));
    // Streaming still healthy after recording stop.
    std::thread::sleep(Duration::from_millis(400));
    let snap = engine.snapshot();
    assert!(
        snap.destinations
            .iter()
            .any(|d| d.status
                == broadcast_core::broadcast_engine::BroadcastDestinationStatus::Streaming),
        "stream should remain active: {:#?}",
        snap.destinations
    );
    assert!(snap.recording.status == BroadcastRecordingStatus::Finalized);
    engine.stop_streaming(1_700_000_003_000).unwrap();
    let deadline = Instant::now() + Duration::from_secs(8);
    while Instant::now() < deadline {
        let snap = engine.snapshot();
        if snap.phase == BroadcastSessionPhase::Stopped
            || snap.phase == BroadcastSessionPhase::Failed
        {
            break;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    stop.store(true, std::sync::atomic::Ordering::Relaxed);
    let _ = feeder.join();
    engine.shutdown();
    let deadline = Instant::now() + Duration::from_secs(8);
    let mut listener = listener;
    loop {
        match listener.try_wait() {
            Ok(Some(_)) => break,
            _ if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(50)),
            _ => {
                let _ = listener.kill();
                let _ = listener.wait();
                break;
            }
        }
    }
    let probe = Command::new("ffprobe")
        .args([
            "-v",
            "error",
            "-print_format",
            "json",
            "-show_format",
            "-show_streams",
            &flv_path,
        ])
        .output()
        .unwrap();
    assert!(
        probe.status.success(),
        "ffprobe FLV failed: {}",
        String::from_utf8_lossy(&probe.stderr)
    );
    let text = String::from_utf8_lossy(&probe.stdout);
    assert!(
        text.contains("h264") && text.contains("aac"),
        "RTMP FLV stream codecs: {text}"
    );
    let probe2 = Command::new("ffprobe")
        .args([
            "-v",
            "error",
            "-print_format",
            "json",
            "-show_format",
            "-show_streams",
            &mp4_path,
        ])
        .output()
        .unwrap();
    assert!(probe2.status.success());
    let text2 = String::from_utf8_lossy(&probe2.stdout);
    assert!(text2.contains("h264") && text2.contains("aac") && text2.contains("mp4"));
    let _ = std::fs::remove_file(&flv_path);
    let _ = std::fs::remove_file(&mp4_path);
}

static NEXT_PORT: std::sync::atomic::AtomicU16 = std::sync::atomic::AtomicU16::new(22000);

fn free_port() -> u16 {
    NEXT_PORT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
}

fn minimal_settings() -> OutputSettings {
    let mut settings = OutputSettings::default();
    settings.resolution = "320x180".into();
    settings.fps = 15;
    settings.bitrate_kbps = 400;
    settings.audio_bitrate_kbps = 64;
    settings.keyframe_interval_sec = 1;
    settings.adaptive_bitrate = false;
    settings
}

fn fresh_engine(
    hub: &Arc<ProgrammeInputHub>,
    config: broadcast_core::broadcast_engine::BroadcastEngineConfig,
) -> BroadcastEngine {
    let engine = BroadcastEngine::with_config(hub.clone(), config);
    let deadline = Instant::now() + Duration::from_secs(8);
    while Instant::now() < deadline && engine.snapshot().capabilities.is_none() {
        std::thread::sleep(Duration::from_millis(20));
    }
    engine
}

#[test]
fn rtmps_streaming_works_through_local_tls_test_endpoint() {
    // Local TLS proxy requires Python3 ssl and openssl; skip cleanly if absent.
    let tools_ok = Command::new("python3")
        .arg("--version")
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .is_ok()
        && Command::new("openssl")
            .arg("version")
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .is_ok();
    if !tools_ok {
        return;
    }
    let id = std::process::id();
    let cert = format!("/tmp/broadcast_native_p4_cert_{id}.pem");
    let key = format!("/tmp/broadcast_native_p4_key_{id}.pem");
    let proxy_script = format!("/tmp/broadcast_native_p4_tlsproxy_{id}.py");
    let flv_path = format!("/tmp/broadcast_native_p4_rtmps_{id}.flv");
    let _ = std::fs::remove_file(&flv_path);
    assert!(
        Command::new("openssl")
            .args([
                "req",
                "-x509",
                "-newkey",
                "rsa:2048",
                "-keyout",
                &key,
                "-out",
                &cert,
                "-days",
                "1",
                "-nodes",
                "-subj",
                "/CN=127.0.0.1",
            ])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .unwrap()
            .success()
    );
    let rtmp_port = free_port();
    let tls_port = free_port();
    // Ensure ports differ.
    let tls_port = if tls_port == rtmp_port {
        rtmp_port + 1
    } else {
        tls_port
    };
    let listener = spawn_rtmp_listener(rtmp_port, &flv_path);
    std::fs::write(
        &proxy_script,
        format!(
            "import socket, ssl, threading\nctx=ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)\nctx.load_cert_chain({cert:?}, {key:?})\nsrv=socket.socket(); srv.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1); srv.bind(('127.0.0.1', {tls_port})); srv.listen(1)\nc,_=srv.accept()\ntry:\n s=ctx.wrap_socket(c, server_side=True)\n up=socket.create_connection(('127.0.0.1', {rtmp_port}))\n def pipe(a,b):\n  try:\n   while True:\n    d=a.recv(65536)\n    if not d: break\n    b.sendall(d)\n  except Exception: pass\n  try: b.shutdown(socket.SHUT_WR)\n  except Exception: pass\n t1=threading.Thread(target=pipe,args=(s,up),daemon=True); t2=threading.Thread(target=pipe,args=(up,s),daemon=True)\n t1.start(); t2.start(); t1.join(); t2.join()\n try: s.close()\n except Exception: pass\n try: up.close()\n except Exception: pass\nexcept Exception as e:\n print('proxy error', e)\n"
        ),
    )
    .unwrap();
    let proxy = Command::new("python3")
        .arg(&proxy_script)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .expect("spawn TLS proxy");
    std::thread::sleep(Duration::from_millis(350));
    let hub = Arc::new(ProgrammeInputHub::new());
    let mut engine = fresh_engine(
        &hub,
        broadcast_core::broadcast_engine::BroadcastEngineConfig::default(),
    );
    let settings = minimal_settings();
    let mut destination = broadcast_core::config::Destination::new(
        "Local RTMPS test",
        broadcast_core::config::DestinationPlatform::Custom,
        broadcast_core::config::StreamProtocol::Rtmps,
        format!("rtmps://127.0.0.1:{tls_port}/live"),
        "test",
    );
    destination.tls_verify = false; // self-signed local test certificate only
    engine
        .start_streaming(vec![destination], settings, 1_700_000_000_000)
        .unwrap();
    let stop = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let feed_hub = hub.clone();
    let feed_stop = stop.clone();
    let frame = make_test_frame();
    let feeder = std::thread::spawn(move || {
        feed_loop(&feed_hub, Duration::from_secs(7), &frame, &feed_stop, false);
    });
    let streaming = wait_for_streaming(&mut engine, Duration::from_secs(12), "Local RTMPS test");
    if !streaming {
        let snap = engine.snapshot();
        stop.store(true, std::sync::atomic::Ordering::Relaxed);
        let _ = feeder.join();
        let mut proxy = proxy;
        let _ = proxy.kill();
        let _ = proxy.wait();
        let mut listener = listener;
        let _ = listener.kill();
        let _ = listener.wait();
        panic!("RTMPS destination did not reach Streaming: {:#?}", snap);
    }
    std::thread::sleep(Duration::from_millis(900));
    engine.stop_streaming(1_700_000_002_000).unwrap();
    let deadline = Instant::now() + Duration::from_secs(8);
    while Instant::now() < deadline && engine.snapshot().phase != BroadcastSessionPhase::Stopped {
        std::thread::sleep(Duration::from_millis(50));
    }
    stop.store(true, std::sync::atomic::Ordering::Relaxed);
    let _ = feeder.join();
    engine.shutdown();
    let mut proxy = proxy;
    let deadline = Instant::now() + Duration::from_secs(5);
    while Instant::now() < deadline {
        if proxy.try_wait().ok().flatten().is_some() {
            break;
        }
        std::thread::sleep(Duration::from_millis(40));
    }
    let _ = proxy.kill();
    let _ = proxy.wait();
    let mut listener = listener;
    let deadline = Instant::now() + Duration::from_secs(5);
    while Instant::now() < deadline {
        if listener.try_wait().ok().flatten().is_some() {
            break;
        }
        std::thread::sleep(Duration::from_millis(40));
    }
    let _ = listener.kill();
    let _ = listener.wait();
    let probe = Command::new("ffprobe")
        .args([
            "-v",
            "error",
            "-print_format",
            "json",
            "-show_format",
            "-show_streams",
            &flv_path,
        ])
        .output()
        .unwrap();
    let text = String::from_utf8_lossy(&probe.stdout).into_owned();
    assert!(
        probe.status.success() && text.contains("h264") && text.contains("aac"),
        "RTMPS FLV invalid: {text}"
    );
    let _ = std::fs::remove_file(&flv_path);
    let _ = std::fs::remove_file(&cert);
    let _ = std::fs::remove_file(&key);
    let _ = std::fs::remove_file(&proxy_script);
}

#[test]
fn destination_isolation_reconnect_and_duplicate_stop_semantics() {
    let id = std::process::id();
    let healthy_port = free_port();
    let dead_port = free_port();
    let healthy_path = format!("/tmp/broadcast_native_p4_healthy_{id}.flv");
    let second_path = format!("/tmp/broadcast_native_p4_reconnect_{id}.flv");
    let _ = std::fs::remove_file(&healthy_path);
    let _ = std::fs::remove_file(&second_path);
    let listener = spawn_rtmp_listener(healthy_port, &healthy_path);
    std::thread::sleep(Duration::from_millis(300));
    let hub = Arc::new(ProgrammeInputHub::new());
    let mut config = broadcast_core::broadcast_engine::BroadcastEngineConfig::default();
    config.retry.max_attempts = 4;
    config.retry.base_delay_ms = 250;
    config.retry.max_delay_ms = 500;
    let mut engine = fresh_engine(&hub, config);
    let settings = minimal_settings();
    let healthy = broadcast_core::config::Destination::new(
        "Healthy local",
        broadcast_core::config::DestinationPlatform::Custom,
        broadcast_core::config::StreamProtocol::Rtmp,
        format!("rtmp://127.0.0.1:{healthy_port}/live"),
        "test",
    );
    let dead = broadcast_core::config::Destination::new(
        "Dead local",
        broadcast_core::config::DestinationPlatform::Custom,
        broadcast_core::config::StreamProtocol::Rtmp,
        format!("rtmp://127.0.0.1:{dead_port}/live"),
        "test",
    );
    engine
        .start_streaming(vec![healthy, dead], settings.clone(), 1_700_000_000_000)
        .unwrap();
    // Duplicate start must be rejected safely.
    assert!(
        engine
            .start_streaming(vec![], settings.clone(), 1_700_000_001_000)
            .is_err()
    );
    let stop = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let feed_hub = hub.clone();
    let feed_stop = stop.clone();
    let frame = make_test_frame();
    let feeder = std::thread::spawn(move || {
        feed_loop(
            &feed_hub,
            Duration::from_secs(10),
            &frame,
            &feed_stop,
            false,
        );
    });
    assert!(
        wait_for_streaming(&mut engine, Duration::from_secs(12), "Healthy local"),
        "healthy destination should stream while dead destination fails: {:#?}",
        engine.snapshot()
    );
    let deadline = Instant::now() + Duration::from_secs(4);
    let mut bad_failed_or_retrying = false;
    while Instant::now() < deadline {
        let snap = engine.snapshot();
        let bad = snap.destinations.iter().find(|d| d.name == "Dead local");
        if let Some(bad) = bad {
            if matches!(
                bad.status,
                broadcast_core::broadcast_engine::BroadcastDestinationStatus::Reconnecting
                    | broadcast_core::broadcast_engine::BroadcastDestinationStatus::Failed
            ) {
                bad_failed_or_retrying = true;
                break;
            }
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    assert!(
        bad_failed_or_retrying,
        "dead destination should report a failure/retry state"
    );
    let snap = engine.snapshot();
    assert!(
        snap.destinations.iter().any(|d| d.name == "Healthy local"
            && d.status == broadcast_core::broadcast_engine::BroadcastDestinationStatus::Streaming),
        "healthy destination must remain streaming: {:#?}",
        snap.destinations
    );
    assert_eq!(
        snap.encoders.len(),
        1,
        "same-profile destinations share the encoder"
    );
    // Simulate a network loss on the healthy destination: stop listener 1
    // and start a fresh listener on the same port for the automatic retry.
    let mut listener = listener;
    let _ = listener.kill();
    let _ = listener.wait();
    let deadline = Instant::now() + Duration::from_secs(6);
    let mut saw_reconnect = false;
    while Instant::now() < deadline {
        let snap = engine.snapshot();
        if let Some(dest) = snap.destinations.iter().find(|d| d.name == "Healthy local") {
            if matches!(
                dest.status,
                broadcast_core::broadcast_engine::BroadcastDestinationStatus::Reconnecting
                    | broadcast_core::broadcast_engine::BroadcastDestinationStatus::Connecting
                    | broadcast_core::broadcast_engine::BroadcastDestinationStatus::Failed
            ) {
                saw_reconnect = true;
                break;
            }
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    assert!(
        saw_reconnect,
        "healthy destination should detect the dropped listener"
    );
    let listener2 = spawn_rtmp_listener(healthy_port, &second_path);
    let deadline = Instant::now() + Duration::from_secs(12);
    let mut reconnected = false;
    while Instant::now() < deadline {
        let snap = engine.snapshot();
        if let Some(dest) = snap.destinations.iter().find(|d| d.name == "Healthy local") {
            if dest.status
                == broadcast_core::broadcast_engine::BroadcastDestinationStatus::Streaming
                && dest.reconnects >= 1
            {
                reconnected = true;
                break;
            }
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    let snap = engine.snapshot();
    assert!(
        reconnected,
        "destination should reconnect after temporary network failure: {:#?}",
        snap
    );
    std::thread::sleep(Duration::from_millis(500));
    // Repeated stops are idempotent.
    engine.stop_streaming(1_700_000_004_000).unwrap();
    engine.stop_streaming(1_700_000_004_100).unwrap();
    let deadline = Instant::now() + Duration::from_secs(8);
    while Instant::now() < deadline && engine.snapshot().phase != BroadcastSessionPhase::Stopped {
        std::thread::sleep(Duration::from_millis(40));
    }
    engine.stop_streaming(1_700_000_004_200).unwrap();
    stop.store(true, std::sync::atomic::Ordering::Relaxed);
    let _ = feeder.join();
    engine.shutdown();
    let mut listener2 = listener2;
    let deadline = Instant::now() + Duration::from_secs(5);
    while Instant::now() < deadline {
        if listener2.try_wait().ok().flatten().is_some() {
            break;
        }
        std::thread::sleep(Duration::from_millis(40));
    }
    let _ = listener2.kill();
    let _ = listener2.wait();
    let probe = Command::new("ffprobe")
        .args([
            "-v",
            "error",
            "-show_entries",
            "stream=codec_name",
            "-of",
            "csv=p=0",
            &second_path,
        ])
        .output()
        .unwrap();
    assert!(String::from_utf8_lossy(&probe.stdout).contains("h264"));
    let _ = std::fs::remove_file(&healthy_path);
    let _ = std::fs::remove_file(&second_path);
}

#[test]
fn recording_storage_failure_fallback_and_duplicate_session_handling() {
    let hub = Arc::new(ProgrammeInputHub::new());
    let mut engine = fresh_engine(
        &hub,
        broadcast_core::broadcast_engine::BroadcastEngineConfig::default(),
    );
    let mut settings = minimal_settings();
    // Request an unavailable hardware encoder: capability detection must fall
    // back to libx264 and report the fallback in metrics.
    settings.encoder = broadcast_core::config::EncoderKind::H264Nvenc;
    // Storage failure path: parent is not a directory.
    engine
        .start_recording(
            settings.clone(),
            "/dev/null/impossible/rec.mp4".into(),
            1_700_000_000_000,
        )
        .unwrap();
    let deadline = Instant::now() + Duration::from_secs(5);
    let mut failed = false;
    while Instant::now() < deadline {
        let snap = engine.snapshot();
        if snap.recording.status == BroadcastRecordingStatus::Failed {
            failed = true;
            assert!(snap.recording.error.is_some());
            break;
        }
        std::thread::sleep(Duration::from_millis(30));
    }
    assert!(failed, "unwritable recording path should fail gracefully");
    // Stop on a failed recording is idempotent.
    engine.stop_recording(1_700_000_000_500).unwrap();
    // Real recording with unavailable hardware encoder falls back to x264.
    let path = format!(
        "/tmp/broadcast_native_p4_fallback_{}.mp4",
        std::process::id()
    );
    let _ = std::fs::remove_file(&path);
    engine
        .start_recording(settings.clone(), path.clone(), 1_700_000_001_000)
        .unwrap();
    let stop = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let feed_hub = hub.clone();
    let feed_stop = stop.clone();
    let frame = make_test_frame();
    let feeder = std::thread::spawn(move || {
        feed_loop(&feed_hub, Duration::from_secs(6), &frame, &feed_stop, false);
    });
    let deadline = Instant::now() + Duration::from_secs(10);
    let mut recording_started = false;
    while Instant::now() < deadline {
        let snap = engine.snapshot();
        if snap.recording.status == BroadcastRecordingStatus::Recording {
            recording_started = true;
            // Duplicate recording start must be rejected.
            assert!(
                engine
                    .start_recording(settings.clone(), path.clone(), 1_700_000_002_000)
                    .is_err()
            );
            break;
        }
        if snap.recording.status == BroadcastRecordingStatus::Failed {
            break;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    assert!(
        recording_started,
        "fallback recording should start: {:#?}",
        engine.snapshot()
    );
    let snap = engine.snapshot();
    assert_eq!(snap.encoders.len(), 1);
    assert!(
        snap.encoders[0].fallback_note.is_some(),
        "fallback diagnostic should be present"
    );
    assert_eq!(
        snap.encoders[0].active_encoder,
        broadcast_core::config::EncoderKind::LibX264
    );
    std::thread::sleep(Duration::from_millis(900));
    engine.stop_recording(1_700_000_003_000).unwrap();
    let deadline = Instant::now() + Duration::from_secs(10);
    let mut final_snap = engine.snapshot();
    while Instant::now() < deadline {
        final_snap = engine.snapshot();
        if matches!(
            final_snap.recording.status,
            BroadcastRecordingStatus::Finalized | BroadcastRecordingStatus::Failed
        ) {
            break;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    assert_eq!(
        final_snap.recording.status,
        BroadcastRecordingStatus::Finalized,
        "{:?}",
        final_snap.recording.error
    );
    assert_eq!(final_snap.recording.finalized_valid, Some(true));
    // Repeated stop is idempotent.
    engine.stop_recording(1_700_000_003_100).unwrap();
    stop.store(true, std::sync::atomic::Ordering::Relaxed);
    let _ = feeder.join();
    engine.shutdown();
    let _ = std::fs::remove_file(&path);
}

#[test]
fn programme_compositor_and_audio_engine_feed_real_mp4_recording() {
    use broadcast_core::broadcast::BroadcastCore;
    use broadcast_core::broadcast::Surface;
    use broadcast_core::media::MockPlatform;
    use std::sync::atomic::AtomicU64;

    let mock = MockPlatform::new();
    let mut core = BroadcastCore::with_media_platform(Box::new(mock.clone()));
    let path = format!("/tmp/broadcast_native_p4_core_{}.mp4", std::process::id());
    let filename = format!("broadcast_native_p4_core_{}.mp4", std::process::id());
    let _ = std::fs::remove_file(&path);
    let mut settings = OutputSettings::default();
    settings.resolution = "320x180".into();
    settings.fps = 15;
    settings.bitrate_kbps = 400;
    settings.audio_bitrate_kbps = 64;
    settings.audio_sample_rate = 48_000;
    settings.audio_channels = 2;
    settings.keyframe_interval_sec = 1;
    settings.recording_format = RecordingFormat::Mp4;
    settings.recording_quality = RecordingQuality::Stream;
    settings.recording_dir = "/tmp".into();
    settings.recording_filename = filename.clone();
    settings.adaptive_bitrate = false;
    core.set_output_settings(settings, 1_700_000_000_000)
        .unwrap();
    core.start_media_engine(1_700_000_000_000);
    let now = Arc::new(AtomicU64::new(1_700_000_000_000));
    let running = Arc::new(std::sync::atomic::AtomicBool::new(true));
    core.start_broadcast_recording(now.load(std::sync::atomic::Ordering::Relaxed))
        .unwrap();
    // Render Programme frames at the configured 15 fps cadence while ticking
    // the media engine so the real audio mixer fills the Programme audio hub.
    let mut next_video = Instant::now();
    let deadline = Instant::now() + Duration::from_secs(14);
    let mut recording_seen = false;
    let mut stop_requested = false;
    while Instant::now() < deadline {
        let t = now.fetch_add(16, std::sync::atomic::Ordering::Relaxed);
        core.tick(t);
        // Push microphone PCM into the Phase 3 mock capture device; the mixer
        // mixes it into the Programme audio sink consumed by the encoder.
        if t % 32 < 16 {
            let mut samples = vec![0.0f32; 960];
            for frame in 0..480 {
                let value = ((t as f32 * 0.01) + frame as f32 * 0.05).sin() * 0.2;
                samples[frame * 2] = value;
                samples[frame * 2 + 1] = value;
            }
            mock.push_capture_audio("mock-mic-1", &samples);
        }
        if Instant::now() >= next_video {
            let _ = core.render_surface(Surface::Programme, t);
            next_video += Duration::from_millis(66);
        }
        let snapshot = core.broadcast_snapshot();
        if snapshot.recording.status == BroadcastRecordingStatus::Recording {
            recording_seen = true;
            if !stop_requested && snapshot.recording.progress_frames >= 15 {
                core.stop_broadcast_recording(t).unwrap();
                stop_requested = true;
            }
        }
        if stop_requested
            && matches!(
                snapshot.recording.status,
                BroadcastRecordingStatus::Finalized | BroadcastRecordingStatus::Failed
            )
        {
            break;
        }
        if !running.load(std::sync::atomic::Ordering::Relaxed) {
            break;
        }
        std::thread::sleep(Duration::from_millis(4));
    }
    assert!(
        recording_seen,
        "core recording should enter Recording: {:#?}",
        core.broadcast_snapshot()
    );
    let final_snap = core.broadcast_snapshot();
    assert_eq!(
        final_snap.recording.status,
        BroadcastRecordingStatus::Finalized,
        "recording should finalize: {:#?}",
        final_snap
    );
    assert_eq!(final_snap.recording.finalized_valid, Some(true));
    assert!(final_snap.recording.duration_ms >= 500);
    let probe = Command::new("ffprobe")
        .args([
            "-v",
            "error",
            "-print_format",
            "json",
            "-show_streams",
            "-show_format",
            &path,
        ])
        .output()
        .unwrap();
    let text = String::from_utf8_lossy(&probe.stdout).into_owned();
    assert!(
        probe.status.success() && text.contains("h264") && text.contains("aac"),
        "{text}"
    );
    let _ = std::fs::remove_file(&path);
}

#[test]
fn distinct_destination_profiles_use_separate_encoders() {
    let id = std::process::id();
    let port_a = free_port();
    let port_b = free_port();
    let path_a = format!("/tmp/broadcast_native_p4_profile_a_{id}.flv");
    let path_b = format!("/tmp/broadcast_native_p4_profile_b_{id}.flv");
    let _ = std::fs::remove_file(&path_a);
    let _ = std::fs::remove_file(&path_b);
    let mut listener_a = spawn_rtmp_listener(port_a, &path_a);
    let mut listener_b = spawn_rtmp_listener(port_b, &path_b);
    std::thread::sleep(Duration::from_millis(300));
    let hub = Arc::new(ProgrammeInputHub::new());
    let mut config = broadcast_core::broadcast_engine::BroadcastEngineConfig::default();
    config.retry.max_attempts = 3;
    config.retry.base_delay_ms = 250;
    let mut engine = fresh_engine(&hub, config);
    let settings = minimal_settings();
    let mut dest_a = broadcast_core::config::Destination::new(
        "Profile A",
        broadcast_core::config::DestinationPlatform::Custom,
        broadcast_core::config::StreamProtocol::Rtmp,
        format!("rtmp://127.0.0.1:{port_a}/live"),
        "testa",
    );
    dest_a.overrides.video_bitrate_kbps = Some(450);
    let mut dest_b = broadcast_core::config::Destination::new(
        "Profile B",
        broadcast_core::config::DestinationPlatform::Custom,
        broadcast_core::config::StreamProtocol::Rtmp,
        format!("rtmp://127.0.0.1:{port_b}/live"),
        "testb",
    );
    dest_b.overrides.video_bitrate_kbps = Some(650);
    engine
        .start_streaming(vec![dest_a, dest_b], settings, 1_700_000_000_000)
        .unwrap();
    let stop = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let feed_hub = hub.clone();
    let feed_stop = stop.clone();
    let frame = make_test_frame();
    let feeder = std::thread::spawn(move || {
        feed_loop(&feed_hub, Duration::from_secs(8), &frame, &feed_stop, false);
    });
    let deadline = Instant::now() + Duration::from_secs(14);
    let mut both = false;
    while Instant::now() < deadline {
        let snap = engine.snapshot();
        let a = snap.destinations.iter().any(|d| {
            d.name == "Profile A"
                && d.status
                    == broadcast_core::broadcast_engine::BroadcastDestinationStatus::Streaming
        });
        let b = snap.destinations.iter().any(|d| {
            d.name == "Profile B"
                && d.status
                    == broadcast_core::broadcast_engine::BroadcastDestinationStatus::Streaming
        });
        if a && b {
            both = true;
            break;
        }
        if snap.phase == BroadcastSessionPhase::Failed {
            break;
        }
        std::thread::sleep(Duration::from_millis(40));
    }
    let snap = engine.snapshot();
    assert!(
        both,
        "both destination profiles should stream: {:#?}",
        snap.destinations
    );
    assert_eq!(
        snap.encoders.len(),
        2,
        "distinct overrides need two encoders"
    );
    let keys: std::collections::HashSet<_> = snap
        .encoders
        .iter()
        .map(|e| e.profile_key.clone())
        .collect();
    assert_eq!(keys.len(), 2);
    assert!(snap.encoders.iter().all(|e| e.encoded_frames > 0));
    std::thread::sleep(Duration::from_millis(2200));
    engine.stop_streaming(1_700_000_002_000).unwrap();
    let deadline = Instant::now() + Duration::from_secs(8);
    while Instant::now() < deadline && engine.snapshot().phase != BroadcastSessionPhase::Stopped {
        std::thread::sleep(Duration::from_millis(50));
    }
    stop.store(true, std::sync::atomic::Ordering::Relaxed);
    let _ = feeder.join();
    engine.shutdown();
    for listener in [&mut listener_a, &mut listener_b] {
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            match listener.try_wait() {
                Ok(Some(_)) => break,
                _ if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(50)),
                _ => {
                    let _ = listener.kill();
                    let _ = listener.wait();
                    break;
                }
            }
        }
    }
    for path in [&path_a, &path_b] {
        let probe = Command::new("ffprobe")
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
            .unwrap();
        let text = String::from_utf8_lossy(&probe.stdout);
        let err = String::from_utf8_lossy(&probe.stderr);
        assert!(
            probe.status.success() && text.contains("h264") && text.contains("aac"),
            "profile stream invalid path={path} exists={} out={text} err={err}",
            std::path::Path::new(path).exists()
        );
        let _ = std::fs::remove_file(path);
    }
}

#[test]
fn recording_supports_mkv_and_flv_containers_after_mp4_path() {
    let hub = Arc::new(ProgrammeInputHub::new());
    let mut engine = fresh_engine(
        &hub,
        broadcast_core::broadcast_engine::BroadcastEngineConfig::default(),
    );
    let settings = minimal_settings();
    let stop = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let feed_hub = hub.clone();
    let feed_stop = stop.clone();
    let frame = make_test_frame();
    let feeder = std::thread::spawn(move || {
        feed_loop(
            &feed_hub,
            Duration::from_secs(12),
            &frame,
            &feed_stop,
            false,
        );
    });
    let id = std::process::id();
    for (format, extension) in [(RecordingFormat::Mkv, "mkv"), (RecordingFormat::Flv, "flv")] {
        let path = format!("/tmp/broadcast_native_p4_fmt_{extension}_{id}.{extension}");
        let _ = std::fs::remove_file(&path);
        let mut format_settings = settings.clone();
        format_settings.recording_format = format;
        engine
            .start_recording(format_settings, path.clone(), 1_700_000_000_000)
            .unwrap();
        let deadline = Instant::now() + Duration::from_secs(8);
        while Instant::now() < deadline {
            let status = engine.snapshot().recording.status;
            if status == BroadcastRecordingStatus::Recording {
                break;
            }
            if status == BroadcastRecordingStatus::Failed {
                panic!("recording failed to start: {:#?}", engine.snapshot());
            }
            std::thread::sleep(Duration::from_millis(30));
        }
        std::thread::sleep(Duration::from_millis(1400));
        engine.stop_recording(1_700_000_002_000).unwrap();
        let deadline = Instant::now() + Duration::from_secs(10);
        let mut snap = engine.snapshot();
        while Instant::now() < deadline {
            snap = engine.snapshot();
            if matches!(
                snap.recording.status,
                BroadcastRecordingStatus::Finalized | BroadcastRecordingStatus::Failed
            ) {
                break;
            }
            std::thread::sleep(Duration::from_millis(40));
        }
        assert_eq!(
            snap.recording.status,
            BroadcastRecordingStatus::Finalized,
            "{extension} recording failed: {:?}",
            snap.recording.error
        );
        assert_eq!(snap.recording.finalized_valid, Some(true));
        let probe = Command::new("ffprobe")
            .args([
                "-v",
                "error",
                "-print_format",
                "json",
                "-show_format",
                "-show_streams",
                &path,
            ])
            .output()
            .unwrap();
        let text = String::from_utf8_lossy(&probe.stdout);
        assert!(
            probe.status.success() && text.contains("h264") && text.contains("aac"),
            "{extension} recording invalid: {text}"
        );
        let _ = std::fs::remove_file(&path);
    }
    stop.store(true, std::sync::atomic::Ordering::Relaxed);
    let _ = feeder.join();
}
