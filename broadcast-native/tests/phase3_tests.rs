//! Phase 3 integration tests: native audio mixer/device lifecycle, camera and
//! media-file video sources, shared scene source activation, A/V sync and
//! deterministic mock-platform simulation (plus local native enumeration and
//! ffmpeg decode smoke tests when the system tools are available).

use std::sync::Arc;
use std::time::{Duration, Instant};

use broadcast_core::audio::{AudioConfig, AudioSourceSetting};
use broadcast_core::broadcast::{BroadcastCore, Surface};
use broadcast_core::media::{
    AudioChannelRequirement, AudioChannelSource, AudioEngineSettings, AudioFormat,
    AudioMonitorSettings, MediaClock, MediaEngine, MediaPlatform, MediaRequirements,
    MediaSourcePhase, MockPlatform, NativePlatform, PlaybackState, VideoSourceKind,
    VideoSourceRequirement, negotiate_audio_format,
};
use broadcast_core::scene::model::*;

const T0: u64 = 1_700_020_000_000;

fn mock_core() -> (BroadcastCore, MockPlatform) {
    let mock = MockPlatform::new();
    let mut core = BroadcastCore::with_media_platform(Box::new(mock.clone()));
    let mut settings = core.output_settings().clone();
    settings.resolution = "320x180".into();
    core.set_output_settings(settings, T0).unwrap();
    core.start_media_engine(T0);
    (core, mock)
}

fn solid_scene(name: &str, color: &str) -> SceneDocument {
    let mut scene = create_scene(name);
    scene.canvas.background = SceneBackground {
        kind: BackgroundKind::Solid,
        color: Some(color.into()),
        ..SceneBackground::default()
    };
    scene
}

fn pixel_at(frame: &broadcast_core::compositor::ComposedFrame, x: u32, y: u32) -> [u8; 4] {
    let (w, h, bytes) = frame.rgba().expect("RGBA frame");
    assert!(x < w && y < h);
    let idx = ((y * w + x) * 4) as usize;
    [bytes[idx], bytes[idx + 1], bytes[idx + 2], bytes[idx + 3]]
}

fn pump_until(
    core: &mut BroadcastCore,
    now: &mut u64,
    timeout_ms: u64,
    mut predicate: impl FnMut(&mut BroadcastCore) -> bool,
) -> bool {
    let deadline = Instant::now() + Duration::from_millis(timeout_ms);
    loop {
        core.sync_media(*now);
        if predicate(core) {
            return true;
        }
        if Instant::now() >= deadline {
            return false;
        }
        std::thread::sleep(Duration::from_millis(8));
        *now = now.saturating_add(16);
    }
}

fn stereo_constant(frames: usize, value: f32) -> Vec<f32> {
    let mut samples = vec![0.0f32; frames * 2];
    for frame in 0..frames {
        samples[frame * 2] = value;
        samples[frame * 2 + 1] = value;
    }
    samples
}

fn cut_live(core: &mut BroadcastCore, scene_id: &str, now: u64) {
    core.set_transition_settings(TransitionSettings::new(TransitionKind::Cut, 0), now);
    core.select_preview_scene(scene_id, now);
    let take = core.take_preview_live(now).expect("take preview live");
    assert!(!take.transition_started);
}

// ---------------------------------------------------------------------------
// Audio engine: device enumeration, real mixer meters, modes, monitoring,
// disconnection/recovery and bounded buffers
// ---------------------------------------------------------------------------

#[test]
fn audio_engine_enumerates_devices_meters_modes_monitoring_and_recovers() {
    let (mut core, mock) = mock_core();
    let catalog = core.media_device_catalog().clone();
    assert!(catalog.platform.to_ascii_lowercase().contains("mock"));
    assert_eq!(catalog.audio_inputs.len(), 2);
    assert_eq!(catalog.audio_outputs.len(), 1);
    assert_eq!(catalog.cameras.len(), 2);
    assert!(
        catalog
            .audio_inputs
            .iter()
            .all(|device| device.name.contains("test device"))
    );
    assert!(!catalog.audio_inputs[0].sample_rates.is_empty());

    // Format negotiation handles a device that only supports mono/44.1k.
    let negotiated = negotiate_audio_format(AudioFormat::default(), &[44_100], &[1]);
    assert_eq!(negotiated.sample_rate, 44_100);
    assert_eq!(negotiated.channels, 1);

    // Default Mix mode captures the selected microphone device.
    core.select_audio_input_device("mock-mic-1", T0 + 1);
    let mut now = T0 + 2;
    assert!(pump_until(&mut core, &mut now, 1500, |core| {
        core.media_diagnostics().audio.input_active
    }));
    assert_eq!(mock.active_capture_count(), 1);
    assert!(mock.push_capture_audio("mock-mic-1", &stereo_constant(960, 0.25)));

    assert!(pump_until(&mut core, &mut now, 1500, |core| {
        let audio = core.media_diagnostics().audio;
        (audio.input_left - 0.25).abs() < 0.05 && (audio.programme_left - 0.25).abs() < 0.05
    }));
    let diag = core.media_diagnostics();
    assert!(diag.audio.peak_db <= 0.0 && diag.audio.peak_db > -20.0);
    assert_eq!(diag.audio.input_device_id, "mock-mic-1");
    assert_eq!(diag.audio.mode, AudioSourceSetting::Mix);

    // Gain and mute are applied live by the mixer (no device restart).
    core.set_microphone_gain(0.5, now);
    mock.push_capture_audio("mock-mic-1", &stereo_constant(960, 0.25));
    assert!(pump_until(&mut core, &mut now, 1500, |core| {
        let audio = core.media_diagnostics().audio;
        (audio.programme_left - 0.125).abs() < 0.04
    }));
    core.set_microphone_muted(true, now);
    mock.push_capture_audio("mock-mic-1", &stereo_constant(960, 0.25));
    assert!(pump_until(&mut core, &mut now, 1500, |core| {
        core.media_diagnostics().audio.programme_left < 0.01
    }));
    core.set_microphone_muted(false, now);

    // Output gain beyond unity is safety-limited rather than clipping.
    core.set_microphone_gain(2.0, now);
    mock.push_capture_audio("mock-mic-1", &stereo_constant(960, 0.9));
    assert!(pump_until(&mut core, &mut now, 1500, |core| {
        let audio = core.media_diagnostics().audio;
        audio.programme_left > 0.9 && audio.programme_left <= 1.0 && audio.peak_db <= 0.0
    }));
    core.set_microphone_gain(1.0, now);

    // Monitoring feeds a separate one-way output ring (never capture).
    core.set_audio_monitor_enabled(true, now);
    assert!(pump_until(&mut core, &mut now, 1500, |core| {
        let audio = core.media_diagnostics().audio;
        audio.monitor_enabled && audio.monitor_active
    }));
    assert_eq!(mock.active_monitor_count(), 1);
    let mut heard = false;
    for _ in 0..80 {
        core.sync_media(now);
        mock.push_capture_audio("mock-mic-1", &stereo_constant(480, 0.3));
        std::thread::sleep(Duration::from_millis(6));
        now += 8;
        if mock
            .drain_monitor_audio("mock-mon-1")
            .iter()
            .any(|sample| sample.abs() > 0.05)
        {
            heard = true;
            break;
        }
    }
    assert!(heard, "monitor output receives real programme audio");
    assert_eq!(
        mock.active_capture_count(),
        1,
        "monitoring does not create another capture stream"
    );

    // Monitor device loss recovers with backoff and increments restarts.
    assert!(mock.fail_monitor("mock-mon-1", "monitor unplugged"));
    assert!(pump_until(&mut core, &mut now, 1200, |core| {
        let audio = core.media_diagnostics().audio;
        audio.monitor_error.is_some()
    }));
    now += 600;
    assert!(pump_until(&mut core, &mut now, 2500, |core| {
        let audio = core.media_diagnostics().audio;
        audio.monitor_active && audio.monitor_restarts >= 1
    }));

    // Input device loss recovers safely and reports restarts.
    assert!(mock.fail_audio_capture("mock-mic-1", "microphone unplugged"));
    assert!(pump_until(&mut core, &mut now, 1500, |core| {
        let audio = core.media_diagnostics().audio;
        !audio.input_active && audio.input_error.is_some()
    }));
    now += 600;
    assert!(pump_until(&mut core, &mut now, 3000, |core| {
        let audio = core.media_diagnostics().audio;
        audio.input_active && audio.input_restarts >= 1
    }));

    // Silent releases all capture/monitor streams and emits zero programme.
    core.set_audio_source(AudioSourceSetting::Silent, now);
    assert!(pump_until(&mut core, &mut now, 1500, |core| {
        core.media_diagnostics().audio.mode == AudioSourceSetting::Silent
            && mock.active_capture_count() == 0
            && mock.active_monitor_count() == 0
    }));
    assert!(pump_until(&mut core, &mut now, 1000, |core| {
        core.media_diagnostics().audio.programme_left < 0.001
    }));
    core.stop_media_engine();
    assert!(!core.media_engine_started());
}

// ---------------------------------------------------------------------------
// Video/camera source lifecycle, shared capture, nested scenes and rendering
// ---------------------------------------------------------------------------

fn camera_scene(name: &str, device: &str, width: u32, height: u32, fps: u32) -> SceneDocument {
    let mut scene = solid_scene(name, "#000000");
    scene
        .elements
        .push(SceneElement::Camera(create_camera_element(|camera| {
            camera.device_id = device.into();
            camera.width = width;
            camera.height = height;
            camera.fps = fps;
            camera.base.frame = SceneFrame::new(0.0, 0.0, 320.0, 180.0);
        })));
    scene
}

#[test]
fn camera_capture_is_shared_across_surfaces_nested_and_recovers_from_failure() {
    let (mut core, mock) = mock_core();
    let scene_a = {
        let mut scene = camera_scene("Camera A", "mock-cam-1", 640, 480, 30);
        scene.id = "scene-cam-a".into();
        core.add_scene(scene, T0 + 1)
    };
    let scene_b = {
        let mut scene = camera_scene("Camera B", "mock-cam-1", 640, 480, 30);
        scene.id = "scene-cam-b".into();
        core.add_scene(scene, T0 + 2)
    };
    let scene_c = {
        let mut scene = camera_scene("Camera C", "mock-cam-2", 1280, 720, 60);
        scene.id = "scene-cam-c".into();
        core.add_scene(scene, T0 + 3)
    };
    let plain = {
        let mut scene = solid_scene("Plain", "#101010");
        scene.id = "scene-plain".into();
        core.add_scene(scene, T0 + 4)
    };
    // Nested scene that references Camera C.
    let mut nested = solid_scene("Nested camera", "#000000");
    nested.id = "scene-nested".into();
    nested
        .elements
        .push(SceneElement::Scene(create_scene_source_element(|source| {
            source.scene_id = scene_c.clone();
            source.base.frame = SceneFrame::new(0.0, 0.0, 320.0, 180.0);
        })));
    core.add_scene(nested, T0 + 5);

    let mut now = T0 + 10;
    cut_live(&mut core, &scene_a, now);
    core.select_preview_scene(&scene_b, now + 1);
    core.sync_media(now + 2);
    assert!(pump_until(&mut core, &mut now, 1500, |core| {
        core.media_source_status("camera:mock-cam-1")
            .is_some_and(|(phase, _)| phase == MediaSourcePhase::Running)
    }));
    assert_eq!(
        mock.active_camera_count(),
        1,
        "Preview and Programme share one camera session"
    );
    assert_eq!(mock.start_count("camera:mock-cam-1"), 1);
    assert_eq!(
        mock.camera_request("camera:mock-cam-1"),
        Some(("mock-cam-1".into(), 640, 480, 30)),
        "requested resolution/fps reached the capture platform"
    );

    // Deliver a real frame into the shared store and render it through the
    // Phase 2 compositor (no placeholder) on both surfaces.
    let frame = broadcast_core::media::VideoFrame::solid(640, 480, [220, 30, 30, 255], 1000);
    assert!(mock.push_camera_frame("camera:mock-cam-1", frame));
    let preview = core
        .render_surface_view(Surface::Preview, now, 320, 180)
        .unwrap();
    let programme = core
        .render_surface_view(Surface::Programme, now, 320, 180)
        .unwrap();
    assert_eq!(&pixel_at(&preview, 10, 10)[..3], &[220, 30, 30]);
    assert_eq!(&pixel_at(&programme, 10, 10)[..3], &[220, 30, 30]);
    assert!(
        preview.warnings.is_empty(),
        "captured camera renders without unsupported-source warning: {:?}",
        preview.warnings
    );
    assert_eq!(mock.active_camera_count(), 1);

    // Switch Preview to a different camera: a second independent session
    // opens while the Programme camera stays untouched.
    core.select_preview_scene(&scene_c, now + 5);
    core.sync_media(now + 6);
    assert!(pump_until(&mut core, &mut now, 1500, |core| {
        core.media_source_status("camera:mock-cam-2")
            .is_some_and(|(phase, _)| phase == MediaSourcePhase::Running)
    }));
    assert_eq!(mock.active_camera_count(), 2);
    assert!(mock.push_camera_frame(
        "camera:mock-cam-2",
        broadcast_core::media::VideoFrame::solid(1280, 720, [10, 240, 20, 255], 2000)
    ));
    let preview = core
        .render_surface_view(Surface::Preview, now, 320, 180)
        .unwrap();
    let programme = core
        .render_surface_view(Surface::Programme, now, 320, 180)
        .unwrap();
    assert_eq!(&pixel_at(&preview, 10, 10)[..3], &[10, 240, 20]);
    assert_eq!(&pixel_at(&programme, 10, 10)[..3], &[220, 30, 30]);

    // Hide the camera in the Preview scene: unused camera session released,
    // Programme camera remains active.
    let cam_c_id = core
        .scene(&scene_c)
        .unwrap()
        .elements
        .iter()
        .find(|element| element.kind() == ElementKind::Camera)
        .unwrap()
        .id()
        .to_string();
    assert!(core.set_element_visible(&scene_c, &cam_c_id, false, now + 8));
    assert!(pump_until(&mut core, &mut now, 1500, |_| {
        mock.active_camera_count() == 1
    }));
    assert!(core.media_source_status("camera:mock-cam-2").is_none());

    // Nested scene activation: Previewing the nested wrapper activates its
    // camera; switching Preview away releases it again.
    assert!(core.set_element_visible(&scene_c, &cam_c_id, true, now + 9));
    assert!(core.select_preview_scene("scene-nested", now + 10));
    assert!(pump_until(&mut core, &mut now, 1500, |core| {
        core.media_source_status("camera:mock-cam-2")
            .is_some_and(|(phase, _)| phase == MediaSourcePhase::Running)
    }));
    core.select_preview_scene(&plain, now + 12);
    assert!(pump_until(&mut core, &mut now, 1500, |_| {
        mock.active_camera_count() == 1
    }));
    assert!(core.render_surface(Surface::Preview, now).is_ok());

    // Device failure: status reports error, handle releases, retry recovers
    // and increments restart count without affecting Preview/Programme flow.
    assert!(mock.fail_camera("camera:mock-cam-1", "camera disconnected"));
    assert!(pump_until(&mut core, &mut now, 1500, |core| {
        core.media_source_status("camera:mock-cam-1")
            .is_some_and(|(phase, message)| {
                phase == MediaSourcePhase::Error
                    && message
                        .as_deref()
                        .is_some_and(|m| m.contains("disconnected"))
            })
    }));
    now += 600;
    assert!(pump_until(&mut core, &mut now, 3000, |core| {
        core.media_source_status("camera:mock-cam-1")
            .is_some_and(|(phase, _)| phase == MediaSourcePhase::Running)
            && core
                .media_source_diagnostics("camera:mock-cam-1")
                .is_some_and(|diagnostic| diagnostic.restart_count >= 1)
    }));
    assert!(core.render_surface(Surface::Programme, now).is_ok());

    // Take a plain scene live: last camera source releases cleanly.
    cut_live(&mut core, &plain, now + 20);
    assert!(pump_until(&mut core, &mut now, 1500, |_| {
        mock.active_camera_count() == 0
    }));
    assert!(core.media_diagnostics().video.sources.is_empty());
}

// ---------------------------------------------------------------------------
// Scene audio inputs + media file video/audio, playback controls and failure
// ---------------------------------------------------------------------------

#[test]
fn media_file_plays_in_scene_mixes_audio_and_controls_seek_pause_stop_loop() {
    let (mut core, mock) = mock_core();
    let mut scene = solid_scene("Media scene", "#000000");
    scene.id = "scene-media".into();
    let media_id = "media-clip-1".to_string();
    scene
        .elements
        .push(SceneElement::Media(create_media_element(|media| {
            media.base.id = media_id.clone();
            media.base.name = "Clip".into();
            media.base.frame = SceneFrame::new(0.0, 0.0, 320.0, 180.0);
            media.src = "mock://clip.mp4".into();
            media.loop_playback = true;
            media.audio_enabled = true;
            media.volume = 0.8;
        })));
    let audio_input_id = "audio-line-1".to_string();
    scene
        .elements
        .push(SceneElement::AudioInput(create_audio_input_element(
            |input| {
                input.base.id = audio_input_id.clone();
                input.base.name = "Line input".into();
                input.base.visible = true;
                input.device_id = "mock-line-1".into();
            },
        )));
    core.add_scene(scene, T0 + 1);
    let mut now = T0 + 10;
    cut_live(&mut core, "scene-media", now);
    core.set_audio_source(AudioSourceSetting::Program, now + 1);
    let media_key = format!("media:{media_id}");

    assert!(pump_until(&mut core, &mut now, 1500, |core| {
        matches!(
            core.media_source_status(&media_key),
            Some((MediaSourcePhase::Playing, _))
        ) && core
            .media_playback_for_element(&media_id)
            .is_some_and(|playback| playback.state == PlaybackState::Playing)
    }));
    assert_eq!(mock.active_media_count(), 1);
    assert_eq!(mock.active_capture_count(), 1, "scene line input captured");
    assert_eq!(
        core.media_diagnostics().audio.mode,
        AudioSourceSetting::Program
    );

    // Media video renders in the scene through the compositor.
    assert!(mock.push_media_frame(
        &media_key,
        broadcast_core::media::VideoFrame::solid(320, 180, [20, 60, 230, 255], 1000)
    ));
    let frame = core
        .render_surface_view(Surface::Programme, now, 320, 180)
        .unwrap();
    assert_eq!(&pixel_at(&frame, 10, 10)[..3], &[20, 60, 230]);

    // Media audio and scene audio-input both feed the real Programme mixer.
    mock.push_media_audio(&media_key, &stereo_constant(960, 0.4));
    let ok = pump_until(&mut core, &mut now, 1500, |core| {
        let diag = core.media_diagnostics().audio;
        diag.programme_left > 0.2
            && diag.channel_levels.iter().any(|channel| {
                channel.kind == broadcast_core::audio::AudioChannelKind::Media
                    && channel.label == "Clip"
                    && channel.peak > 0.2
            })
            && diag
                .channel_levels
                .iter()
                .any(|channel| channel.kind == broadcast_core::audio::AudioChannelKind::AudioInput)
    });
    assert!(ok);
    let diag = core.media_diagnostics().audio;
    assert_eq!(diag.channel_levels.len(), 2);

    // Pause / seek / play / stop update real control state.
    mock.set_media_duration(&media_key, 12_000);
    core.media_pause_element(&media_id, now).unwrap();
    assert_eq!(
        core.media_playback_for_element(&media_id).unwrap().state,
        PlaybackState::Paused
    );
    core.media_seek_element(&media_id, 4_500, now).unwrap();
    let playback = core.media_playback_for_element(&media_id).unwrap();
    assert_eq!(playback.position_ms, 4_500);
    assert_eq!(playback.state, PlaybackState::Paused);
    core.media_play_element(&media_id, now).unwrap();
    assert_eq!(
        core.media_playback_for_element(&media_id).unwrap().state,
        PlaybackState::Playing
    );
    core.media_stop_element(&media_id, now).unwrap();
    let stopped = core.media_playback_for_element(&media_id).unwrap();
    assert_eq!(stopped.state, PlaybackState::Stopped);
    assert_eq!(stopped.position_ms, 0);

    // Loop restart at EOF and non-loop End state.
    core.media_play_element(&media_id, now).unwrap();
    assert!(mock.mark_media_ended(&media_key));
    let looped = core.media_playback_for_element(&media_id).unwrap();
    assert_eq!(looped.state, PlaybackState::Playing);
    assert_eq!(looped.position_ms, 0);
    let media_id_clone = media_id.clone();
    assert!(core.update_element(
        "scene-media",
        &media_id_clone,
        |el| {
            if let SceneElement::Media(media) = el {
                media.loop_playback = false;
            }
        },
        now + 1
    ));
    core.sync_media(now + 2);
    assert!(
        !core
            .media_playback_for_element(&media_id)
            .unwrap()
            .loop_playback
    );
    assert!(mock.mark_media_ended(&media_key));
    let ended = core.media_playback_for_element(&media_id).unwrap();
    assert_eq!(ended.state, PlaybackState::Ended);
    assert_eq!(ended.position_ms, 12_000);

    // Device/decoder failure releases the handle and retries after backoff.
    core.media_play_element(&media_id, now + 3).unwrap();
    assert!(mock.fail_media(&media_key, "simulated decoder exit"));
    assert!(pump_until(&mut core, &mut now, 1500, |core| {
        core.media_source_status(&media_key)
            .is_some_and(|(phase, _)| phase == MediaSourcePhase::Error)
    }));
    now += 600;
    assert!(pump_until(&mut core, &mut now, 2500, |core| {
        matches!(
            core.media_source_status(&media_key),
            Some((MediaSourcePhase::Playing, _))
        )
    }));
    assert!(mock.start_count(&media_key) >= 2);

    // Switch modes: Device drops scene audio from the plan; Silent releases
    // all media/audio resources and stops capture streams.
    core.set_audio_source(AudioSourceSetting::Device, now + 5);
    core.sync_media(now + 6);
    assert!(pump_until(&mut core, &mut now, 1500, |core| {
        let diag = core.media_diagnostics().audio;
        diag.mode == AudioSourceSetting::Device
            && diag
                .channel_levels
                .iter()
                .all(|channel| channel.kind != broadcast_core::audio::AudioChannelKind::Media)
            && diag
                .channel_levels
                .iter()
                .any(|channel| channel.key == "input:microphone")
    }));
    core.set_audio_source(AudioSourceSetting::Silent, now + 7);
    assert!(pump_until(&mut core, &mut now, 1500, |_| {
        mock.active_capture_count() == 0
    }));
    // Media session remains active for its video while Silent suppresses all
    // programme audio output.
    assert_eq!(mock.active_media_count(), 1);
    assert!(pump_until(&mut core, &mut now, 1000, |core| {
        core.media_diagnostics().audio.programme_left < 0.001
    }));

    // Deactivate the scene: media decoder and all resources release.
    let other_scene = {
        let mut other = solid_scene("Other", "#000000");
        other.id = "scene-other".into();
        core.add_scene(other, now + 8)
    };
    cut_live(&mut core, &other_scene, now + 10);
    assert!(pump_until(&mut core, &mut now, 1500, |_| {
        mock.active_media_count() == 0
    }));
    assert!(core.media_source_status(&media_key).is_none());
}

// ---------------------------------------------------------------------------
// Scene audio inputs share a device session, support per-channel gain/mute,
// nested activation and release cleanly when hidden or the mode changes.
// ---------------------------------------------------------------------------

#[test]
fn scene_audio_inputs_share_device_and_respect_gain_mute_activation_and_modes() {
    let (mut core, mock) = mock_core();
    let mut nested = solid_scene("Nested audio", "#000000");
    nested.id = "scene-nested-audio".into();
    nested
        .elements
        .push(SceneElement::AudioInput(create_audio_input_element(
            |input| {
                input.base.id = "nested-line".into();
                input.base.name = "Nested line".into();
                input.base.visible = true;
                input.device_id = "mock-line-1".into();
            },
        )));
    core.add_scene(nested, T0 + 1);

    let mut scene = solid_scene("Audio inputs", "#000000");
    scene.id = "scene-audio-inputs".into();
    scene
        .elements
        .push(SceneElement::AudioInput(create_audio_input_element(
            |input| {
                input.base.id = "root-line-a".into();
                input.base.name = "Root line A".into();
                input.base.visible = true;
                input.device_id = "mock-line-1".into();
            },
        )));
    scene
        .elements
        .push(SceneElement::AudioInput(create_audio_input_element(
            |input| {
                input.base.id = "root-line-b".into();
                input.base.name = "Root line B".into();
                input.base.visible = true;
                input.device_id = "mock-line-1".into();
            },
        )));
    scene
        .elements
        .push(SceneElement::Scene(create_scene_source_element(|source| {
            source.base.id = "nested-audio-source".into();
            source.base.name = "Nested".into();
            source.scene_id = "scene-nested-audio".into();
            source.base.frame = SceneFrame::new(0.0, 0.0, 1.0, 1.0);
        })));
    core.add_scene(scene, T0 + 2);
    core.set_audio_source(AudioSourceSetting::Program, T0 + 3);
    let mut now = T0 + 10;
    cut_live(&mut core, "scene-audio-inputs", now);
    assert!(pump_until(&mut core, &mut now, 1500, |core| {
        let diag = core.media_diagnostics();
        diag.audio.mode == AudioSourceSetting::Program
            && mock.active_capture_count() == 1
            && diag.audio.channel_levels.len() == 3
    }));
    // One capture ring feeds three channels (two roots + nested scene).
    let channels = core.programme_audio_channels();
    assert_eq!(channels.len(), 3);
    mock.push_capture_audio("mock-line-1", &stereo_constant(960, 0.5));
    assert!(pump_until(&mut core, &mut now, 1500, |core| {
        let diag = core.media_diagnostics().audio;
        diag.channel_levels.len() == 3
            && diag.channel_levels.iter().all(|channel| channel.peak > 0.3)
    }));

    // Per-channel gain and mute overrides apply to the shared source.
    let key_a = channels
        .iter()
        .find(|channel| channel.name == "Root line A")
        .unwrap()
        .key
        .clone();
    let key_b = channels
        .iter()
        .find(|channel| channel.name == "Root line B")
        .unwrap()
        .key
        .clone();
    core.set_channel_gain(&key_a, 0.5, now + 1);
    core.set_channel_muted(&key_b, true, now + 2);
    core.sync_media(now + 3);
    let deadline = Instant::now() + Duration::from_millis(1500);
    let mut adjustments_ok = false;
    while Instant::now() < deadline {
        core.sync_media(now);
        mock.push_capture_audio("mock-line-1", &stereo_constant(480, 0.5));
        now += 8;
        std::thread::sleep(Duration::from_millis(5));
        let diag = core.media_diagnostics().audio;
        let a = diag.channel_levels.iter().find(|c| c.key == key_a).unwrap();
        let b = diag.channel_levels.iter().find(|c| c.key == key_b).unwrap();
        if a.peak > 0.1 && a.peak < 0.4 && b.peak < 0.01 {
            adjustments_ok = true;
            break;
        }
    }
    assert!(
        adjustments_ok,
        "gain override and mute apply to shared device channels"
    );
    assert_eq!(mock.active_capture_count(), 1);

    // Hiding the nested scene releases its channel while the shared capture
    // device remains open for the two root audio inputs.
    assert!(core.set_element_visible("scene-audio-inputs", "nested-audio-source", false, now + 4));
    assert!(pump_until(&mut core, &mut now, 1500, |core| {
        core.media_diagnostics().audio.channel_levels.len() == 2
    }));
    assert_eq!(mock.active_capture_count(), 1);

    // Device mode releases scene inputs and captures only the selected
    // microphone; Silent releases every stream.
    core.set_audio_source(AudioSourceSetting::Device, now + 5);
    assert!(pump_until(&mut core, &mut now, 1500, |core| {
        let diag = core.media_diagnostics().audio;
        diag.mode == AudioSourceSetting::Device
            && diag
                .channel_levels
                .iter()
                .any(|c| c.key == "input:microphone")
            && diag.channel_levels.iter().all(|c| c.key != key_a)
            && mock.active_capture_count() == 1
    }));
    core.set_audio_source(AudioSourceSetting::Silent, now + 6);
    assert!(pump_until(&mut core, &mut now, 1500, |_| {
        mock.active_capture_count() == 0
    }));
}

// ---------------------------------------------------------------------------
// Preview-only camera/media source independence
// ---------------------------------------------------------------------------

#[test]
fn preview_editor_and_programme_sources_activate_independently() {
    let (mut core, mock) = mock_core();
    let preview_scene = {
        let mut scene = camera_scene("Preview Cam", "mock-cam-2", 640, 480, 30);
        scene.id = "scene-preview-cam".into();
        core.add_scene(scene, T0 + 1)
    };
    let programme_scene = {
        let mut scene = camera_scene("Programme Cam", "mock-cam-1", 640, 480, 30);
        scene.id = "scene-programme-cam".into();
        core.add_scene(scene, T0 + 2)
    };
    let mut now = T0 + 10;
    cut_live(&mut core, &programme_scene, now);
    core.select_preview_scene(&preview_scene, now + 1);
    assert!(pump_until(&mut core, &mut now, 1500, |core| {
        core.media_source_status("camera:mock-cam-1")
            .is_some_and(|(p, _)| p == MediaSourcePhase::Running)
            && core
                .media_source_status("camera:mock-cam-2")
                .is_some_and(|(p, _)| p == MediaSourcePhase::Running)
    }));
    assert_eq!(mock.active_camera_count(), 2);

    // Activating the editor surface also shares the existing camera session
    // instead of opening a duplicate.
    let before = mock.start_count("camera:mock-cam-2");
    core.set_media_editor_scene(Some(preview_scene.clone()));
    assert!(pump_until(&mut core, &mut now, 1000, |core| {
        core.activation_snapshot()
            .elements_by_surface
            .contains_key("editor")
    }));
    assert_eq!(mock.start_count("camera:mock-cam-2"), before);
    assert_eq!(mock.active_camera_count(), 2);

    // Removing preview/editor surfaces releases Preview-only camera while the
    // live Programme camera stays active.
    core.select_preview_scene(&programme_scene, now + 2);
    core.set_media_editor_scene(None);
    assert!(pump_until(&mut core, &mut now, 1500, |_| {
        mock.active_camera_count() == 1
    }));
    assert!(core.media_source_status("camera:mock-cam-2").is_none());
    assert!(core.media_source_status("camera:mock-cam-1").is_some());
}

// ---------------------------------------------------------------------------
// Synchronisation and media clock
// ---------------------------------------------------------------------------

#[test]
fn shared_media_clock_applies_offset_detects_drift_and_recovers_segments() {
    let mut clock = MediaClock::new();
    clock.set_offset_ms(80.0);
    assert_eq!(clock.offset_us(), 80_000);
    let video = clock.map_video_timestamp(2_000_000, 2_000_000);
    assert_eq!(video, 2_000_000);
    let audio = clock.map_audio_chunk(2_000_000, 20_000, 2_000_000);
    assert_eq!(audio.timestamp_us, 2_080_000);
    assert!(!audio.discontinuity);
    assert!((audio.rate - 1.0).abs() < 1e-6);
    let snapshot = clock.snapshot();
    assert_eq!(snapshot.configured_offset_ms, 80.0);
    assert!((snapshot.av_offset_ms - 80.0).abs() < 0.1);

    // Monotonicity across overlapping smoothed drift.
    let mut last = audio.timestamp_us;
    for index in 1..400u64 {
        let mapped = clock.map_audio_chunk(
            2_000_000 + index * 20_400,
            20_000,
            2_000_000 + index * 20_000,
        );
        assert!(mapped.timestamp_us >= last);
        last = mapped.timestamp_us;
    }
    let drifting = clock.snapshot();
    assert!(
        drifting.audio_drift_ms.abs() > 100.0,
        "drift {:?}",
        drifting.audio_drift_ms
    );
    assert!(clock.is_drifting());

    // A device reconnect/seek discontinuity starts a fresh segment at the
    // current session time instead of jumping backward.
    let discontinuity = clock.map_audio_chunk(0, 20_000, 20_000_000);
    assert!(discontinuity.discontinuity);
    assert!(discontinuity.timestamp_us >= 20_000_000);
    assert!(clock.snapshot().audio_discontinuities >= 1);
    assert!(clock.snapshot().recovered_segments >= 1);

    // Video backwards jump (seek/restart) also recovers.
    let _ = clock.map_video_timestamp(5_000_000, 30_000_000);
    let _ = clock.map_video_timestamp(1_000, 32_000_000);
    assert!(clock.snapshot().video_discontinuities >= 1);
    assert_eq!(
        clock
            .map_audio_chunk(20_000, 20_000, 20_040_000)
            .timestamp_us,
        20_040_000 + 80_000
    );
}

// ---------------------------------------------------------------------------
// Native platform enumeration + local ffmpeg file decode smoke test
// ---------------------------------------------------------------------------

#[test]
fn native_platform_enumerates_without_fake_devices_and_decodes_local_file() {
    let native = NativePlatform::new();
    assert!(native.name().to_ascii_lowercase().contains("linux"));
    let inputs = native
        .enumerate_audio_inputs()
        .expect("ALSA/libasound enumeration should work on Linux or report an explicit error");
    let outputs = native
        .enumerate_audio_outputs()
        .expect("ALSA/libasound output enumeration should work on Linux");
    let cameras = native
        .enumerate_cameras()
        .expect("V4L2 enumeration should work");
    assert!(!inputs.iter().any(|device| device.name.contains("mock")));
    assert!(!outputs.iter().any(|device| device.name.contains("mock")));
    assert!(!cameras.iter().any(|device| device.name.contains("mock")));
    for camera in &cameras {
        assert!(camera.id.starts_with("/dev/video"));
        assert!(!camera.card.is_empty());
    }

    // Generate a short real media file with ffmpeg (skip cleanly if system
    // tools are not installed on a CI host).
    let ffmpeg_ok = std::process::Command::new("ffmpeg")
        .arg("-version")
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .is_ok();
    if !ffmpeg_ok {
        return;
    }
    let path = format!("/tmp/broadcast_native_phase3_{}.mp4", std::process::id());
    let generated = std::process::Command::new("ffmpeg")
        .args([
            "-hide_banner",
            "-loglevel",
            "error",
            "-y",
            "-f",
            "lavfi",
            "-i",
            "color=c=red:s=96x64:r=15:d=0.5",
            "-f",
            "lavfi",
            "-i",
            "sine=frequency=440:sample_rate=48000:duration=0.5",
            "-c:v",
            "mpeg4",
            "-c:a",
            "aac",
            "-shortest",
            &path,
        ])
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status();
    if !generated.is_ok_and(|status| status.success()) {
        let _ = std::fs::remove_file(&path);
        return;
    }

    let mut engine = MediaEngine::new(Box::new(NativePlatform::new()));
    engine.start(T0);
    let requirements = MediaRequirements {
        video_sources: vec![VideoSourceRequirement {
            key: "media:native-clip".into(),
            label: "Native clip".into(),
            kind: VideoSourceKind::MediaFile,
            device_id: String::new(),
            element_id: "native-clip".into(),
            src: path.clone(),
            requested_width: 0,
            requested_height: 0,
            requested_fps: 0,
            loop_playback: false,
            audio_enabled: true,
            volume: 0.8,
            playback_rate: 1.0,
        }],
        audio_channels: vec![AudioChannelRequirement {
            key: "media:scene:native-clip".into(),
            label: "Native clip audio".into(),
            kind: broadcast_core::audio::AudioChannelKind::Media,
            source: AudioChannelSource::Media {
                source_key: "media:native-clip".into(),
            },
            gain: 1.0,
            muted: false,
            on_air: true,
        }],
        audio: AudioEngineSettings {
            mode: AudioSourceSetting::Program,
            input_device_id: String::new(),
            mic_gain: 1.0,
            mic_muted: false,
            scene_gain: 1.0,
            scene_muted: false,
            delay_ms: 0,
            monitor: AudioMonitorSettings::default(),
        },
        ndi: Default::default(),
        timestamp_ms: T0,
    };
    engine.sync(&requirements, T0);
    let deadline = Instant::now() + Duration::from_secs(6);
    let mut frame = None;
    let mut audio_seen = false;
    while Instant::now() < deadline && (frame.is_none() || !audio_seen) {
        engine.sync(&requirements, T0 + 100);
        if frame.is_none() {
            frame = engine.frames().latest("media:native-clip");
        }
        let diag = engine.diagnostics();
        if diag.audio.programme_left > 0.001
            || diag.audio.channel_levels.iter().any(|c| c.peak > 0.001)
        {
            audio_seen = true;
        }
        std::thread::sleep(Duration::from_millis(25));
    }
    let frame = frame.expect("ffmpeg video worker delivered a decoded frame");
    assert_eq!((frame.width, frame.height), (96, 64));
    assert!(frame.media_pts_us.is_some(), "media PTS preserved");
    assert!(
        frame.timestamp_us > 0,
        "monotonic session timestamp recorded"
    );
    let bytes = &frame.rgba[..3];
    assert!(
        bytes[0] > bytes[1],
        "decoded red test frame is red: {bytes:?}"
    );
    assert!(
        audio_seen,
        "audio decoded from the video file entered the mixer"
    );
    let diag = engine.diagnostics();
    assert!(
        diag.video
            .sources
            .iter()
            .any(|source| source.key == "media:native-clip" && source.frames_received > 0)
    );
    engine.stop();
    let _ = std::fs::remove_file(&path);
}

// ---------------------------------------------------------------------------
// Audio buffer / format pure checks used by engine QA
// ---------------------------------------------------------------------------

#[test]
fn audio_buffers_are_bounded_and_audio_config_defaults_match_modes() {
    let ring = broadcast_core::media::PcmRing::new(8);
    assert_eq!(ring.capacity(), 8);
    assert_eq!(ring.push_slice(&[1.0; 5]), 5);
    assert_eq!(ring.push_slice(&[2.0; 6]), 3);
    assert_eq!(ring.used(), 8);
    assert!(ring.overruns() > 0);
    let mut out = vec![0.0; 10];
    assert_eq!(ring.pop_slice(&mut out), 8);
    assert_eq!(out[0], 1.0);
    assert_eq!(out[4], 1.0);
    assert_eq!(out[5], 2.0);
    assert!(ring.underruns() > 0);
    assert_eq!(ring.used(), 0);

    // Existing broadcast config compatibility is preserved while real media
    // settings are separate.
    let config = AudioConfig::default();
    assert_eq!(config.source, AudioSourceSetting::Mix);
    assert_eq!(config.gain, 1.0);
    assert!(!config.muted);
    let _ = Arc::new(());
}
