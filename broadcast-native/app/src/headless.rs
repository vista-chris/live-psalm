//! Headless smoke check (`--check`): runs a representative operator sequence
//! through [`broadcast_core::BroadcastCore`] without GPUI, a window or a GPU.
//!
//! This is a runtime sanity check for packaged builds and CI; the exhaustive
//! behavioural coverage lives in `broadcast-native/tests/core_tests.rs` and
//! `tests/phase2_tests.rs`.

use broadcast_core::audio::AudioSourceSetting;
use broadcast_core::broadcast::{BroadcastCore, SessionPhase, Surface};
use broadcast_core::compositor::FrameData;
use broadcast_core::scene::model::{
    ElementKind, SceneElement, TransitionKind, TransitionSettings, create_audio_input_element,
};

const T: u64 = 1_700_000_100_000;

fn ensure(condition: bool, message: &str) -> Result<(), String> {
    if condition {
        Ok(())
    } else {
        Err(message.to_string())
    }
}

/// Exercise the native system end to end: browse, edit, Preview/Programme,
/// take live with a transition, audio, validated output settings, session
/// states, recording, diagnostics and reset. Returns a readable error on the
/// first failed assertion.
pub fn run_smoke() -> Result<(), String> {
    let mut core = BroadcastCore::new();

    // --- Library & Preview/Programme independence --------------------------
    let initial = core.library().clone();
    let first_id = initial.active_scene_id.clone();
    let second_id = initial
        .scenes
        .iter()
        .find(|scene| scene.id != first_id)
        .map(|scene| scene.id.clone())
        .ok_or("default library should contain at least two scenes")?;
    ensure(
        initial.active_scene_id == initial.preview_scene_id,
        "fresh library starts with identical active and preview scenes",
    )?;

    let preview_before = core
        .render_surface(Surface::Preview, T)
        .map_err(|error| format!("preview surface: {error}"))?;
    let programme_before = core
        .render_surface(Surface::Programme, T)
        .map_err(|error| format!("programme surface: {error}"))?;
    ensure(
        preview_before.scene_id == first_id && programme_before.scene_id == first_id,
        "both surfaces start on the first scene",
    )?;
    ensure(
        core.backend_produces_pixels(),
        "Phase 2 software compositor must report pixel-producing output",
    )?;
    for frame in [&preview_before, &programme_before] {
        let (w, h, bytes) = frame
            .rgba()
            .ok_or("composited frame should carry RGBA pixels")?;
        ensure(
            w > 0 && h > 0 && bytes.len() == (w as usize) * (h as usize) * 4,
            "composited frame has valid dimensions and tightly packed RGBA pixels",
        )?;
        ensure(
            matches!(frame.data, FrameData::Rgba { .. }),
            "frame data is rendered RGBA, never plan-only",
        )?;
    }

    // Queue another scene in Preview; Programme must not move.
    ensure(
        core.select_preview_scene(&second_id, T + 10),
        "selecting a preview scene",
    )?;
    ensure(
        core.library().active_scene_id == first_id,
        "preview selection never changes the active scene",
    )?;
    let preview_after = core
        .render_surface(Surface::Preview, T + 20)
        .map_err(|error| format!("preview surface: {error}"))?;
    let programme_after = core
        .render_surface(Surface::Programme, T + 20)
        .map_err(|error| format!("programme surface: {error}"))?;
    ensure(
        preview_after.scene_id == second_id,
        "Preview surface renders the preview scene",
    )?;
    ensure(
        programme_after.scene_id == first_id,
        "Programme surface still renders the active scene",
    )?;
    ensure(
        programme_after.plan.scene_id != preview_after.plan.scene_id,
        "surface plans are built independently",
    )?;
    let queue = core.programme_queue_stats();
    ensure(
        queue.capacity >= 1 && queue.pushed >= 2 && queue.latest_sequence.is_some(),
        "programme renders publish to the bounded frame-output queue",
    )?;
    let latest = core
        .latest_programme_frame()
        .ok_or("latest programme frame should be available")?;
    ensure(
        latest.width() == programme_after.plan.output_width
            && latest.height() == programme_after.plan.output_height,
        "output frame dimensions match the programme scene canvas",
    )?;
    let _ = core.drain_programme_frames(8);

    // Preview-only transition preview leaves Programme untouched.
    core.set_transition_settings(
        TransitionSettings::new(TransitionKind::Dissolve, 300),
        T + 25,
    );
    ensure(
        core.start_preview_transition(TransitionKind::Dissolve, 300, T + 25),
        "preview transition can be started against a differing preview scene",
    )?;
    ensure(
        core.preview_transition_active().is_some(),
        "preview transition is tracked separately from programme",
    )?;
    ensure(
        core.active_transition().is_none(),
        "preview transition never starts a programme transition",
    )?;
    ensure(
        core.cancel_preview_transition(T + 30),
        "preview transition can be cancelled",
    )?;

    // --- Scene authoring: layers, ordering, visibility, audio input --------
    let authored_id = core.create_scene("Headless check scene", T + 30);
    let text = SceneElement::Text(broadcast_core::scene::model::create_text_element(|text| {
        text.base.name = "Check text".into();
        text.content = "Headless".into();
    }));
    let text_id = core
        .add_element(&authored_id, text, T + 40)
        .ok_or("adding a text layer")?;
    let audio = SceneElement::AudioInput(create_audio_input_element(|input| {
        input.base.name = "Check mic".into();
        input.device_id = "mock-mic".into();
        input.base.visible = true;
    }));
    let audio_id = core
        .add_element(&authored_id, audio, T + 50)
        .ok_or("adding an audio input layer")?;
    let scene = core
        .scene(&authored_id)
        .cloned()
        .ok_or("authored scene should exist")?;
    ensure(scene.elements.len() == 2, "two layers added")?;
    ensure(
        scene.elements[0].id() == text_id && scene.elements[1].id() == audio_id,
        "layers keep insertion order and z-index",
    )?;
    ensure(
        core.reorder_element(&authored_id, &audio_id, false, T + 60),
        "reordering a layer",
    )?;
    let reordered = core
        .scene(&authored_id)
        .cloned()
        .ok_or("authored scene should exist")?;
    ensure(
        broadcast_core::library::SceneLibrary::layers_paint_order(&reordered)
            .iter()
            .map(|el| el.kind())
            .collect::<Vec<_>>()
            == vec![ElementKind::AudioInput, ElementKind::Text],
        "moving a layer back moves it to the bottom of paint order",
    )?;
    ensure(
        core.update_element(
            &authored_id,
            &text_id,
            |el| el.base_mut().name = "Renamed layer".into(),
            T + 70,
        ),
        "updating an element",
    )?;
    let renamed = core
        .scene(&authored_id)
        .and_then(|scene| scene.elements.iter().find(|el| el.id() == text_id))
        .map(|el| el.name().to_string())
        .unwrap_or_default();
    ensure(renamed == "Renamed layer", "element update persists")?;
    ensure(
        core.set_element_visible(&authored_id, &text_id, false, T + 80),
        "hiding a layer",
    )?;
    ensure(
        !core
            .scene(&authored_id)
            .and_then(|scene| scene.elements.iter().find(|el| el.id() == text_id))
            .map(|el| el.visible())
            .unwrap_or(true),
        "hidden layer reports not visible",
    )?;
    ensure(
        core.set_element_visible(&authored_id, &text_id, true, T + 90),
        "showing a layer",
    )?;

    // --- Take Preview live with a timed transition --------------------------
    core.select_preview_scene(&authored_id, T + 100);
    core.set_transition_settings(TransitionSettings::new(TransitionKind::Fade, 400), T + 110);
    let take = core
        .take_preview_live(T + 120)
        .ok_or("taking preview live")?;
    ensure(
        take.transition_started,
        "fade take starts a timed transition",
    )?;
    ensure(
        core.library().active_scene_id == authored_id,
        "programme targets the incoming scene immediately",
    )?;
    ensure(
        core.library().preview_scene_id == authored_id,
        "preview selection is untouched by taking live",
    )?;
    let active = core
        .active_transition()
        .cloned()
        .ok_or("active transition should be tracked")?;
    ensure(
        active.kind == TransitionKind::Fade && active.duration_ms == 400,
        "active transition carries kind and duration",
    )?;
    ensure(
        !core.tick(T + 300),
        "transition is still running before its duration elapses",
    )?;
    ensure(
        core.tick(T + 600),
        "transition completes once its duration elapses",
    )?;
    ensure(
        core.active_transition().is_none(),
        "completed transition is cleared",
    )?;

    // --- Audio --------------------------------------------------------------
    core.set_audio_source(AudioSourceSetting::Mix, T + 700);
    let channels = core.programme_audio_channels();
    ensure(
        channels.iter().any(|channel| channel.name == "Check mic"),
        "visible audio input contributes a programme channel",
    )?;
    let mix_gain = core.audio_config().gain;
    core.set_microphone_gain(0.25, T + 710);
    ensure(
        (core.audio_config().gain - 0.25).abs() < f32::EPSILON
            && (mix_gain - 1.0).abs() < f32::EPSILON,
        "microphone gain updates independently of the default",
    )?;
    core.set_scene_muted(true, T + 720);
    ensure(core.audio_config().scene_muted, "scene audio mute toggles")?;

    // --- Output settings validation ----------------------------------------
    let mut settings = core.output_settings().clone();
    settings.fps = 60;
    settings.bitrate_kbps = 6000;
    let applied = core
        .set_output_settings(settings.clone(), T + 800)
        .map_err(|error| format!("valid output settings: {error}"))?;
    ensure(
        applied.resolution == settings.resolution && applied.fps == 60,
        "applied settings keep validated values",
    )?;
    let mut invalid = settings.clone();
    invalid.fps = 0;
    ensure(
        core.set_output_settings(invalid, T + 810).is_err(),
        "invalid output settings are rejected",
    )?;
    ensure(
        core.output_settings().fps == 60,
        "rejected settings leave the previous configuration intact",
    )?;

    // --- Broadcast session state machine ------------------------------------
    ensure(
        core.session().phase == SessionPhase::Offline,
        "session starts offline",
    )?;
    core.start_stream(T + 900)
        .map_err(|error| format!("start stream: {error}"))?;
    ensure(
        core.session().phase == SessionPhase::Connecting,
        "start_stream enters Connecting",
    )?;
    ensure(
        core.set_output_settings(settings.clone(), T + 910).is_err(),
        "output settings are locked while a session is active",
    )?;
    core.confirm_live(T + 920)
        .map_err(|error| format!("confirm live: {error}"))?;
    ensure(
        core.session().is_live(),
        "confirm_live moves the session to Live",
    )?;
    let telemetry_before = core.telemetry().clone();
    core.render_surface(Surface::Programme, T + 930)
        .map_err(|error| format!("programme surface: {error}"))?;
    ensure(
        core.telemetry().frames_encoded >= telemetry_before.frames_encoded,
        "live rendering advances simulated telemetry",
    )?;
    core.connection_lost("headless drop", T + 940)
        .map_err(|error| format!("connection lost: {error}"))?;
    ensure(
        core.session().phase == SessionPhase::Reconnecting,
        "connection loss signals Reconnecting",
    )?;
    core.reconnect(T + 950)
        .map_err(|error| format!("reconnect: {error}"))?;
    ensure(core.session().is_live(), "reconnect returns to Live")?;
    core.stop_stream(T + 960)
        .map_err(|error| format!("stop stream: {error}"))?;
    ensure(
        core.session().phase == SessionPhase::Ended,
        "stop_stream ends the session",
    )?;
    core.reset_session(T + 970);
    ensure(
        core.session().phase == SessionPhase::Offline,
        "reset returns the session to Offline",
    )?;

    // --- Recording (mock writer) --------------------------------------------
    let recording = core
        .start_recording(T + 1000)
        .map_err(|error| format!("start recording: {error}"))?;
    ensure(
        core.outputs().recording().status.is_active(),
        "recording becomes active",
    )?;
    ensure(
        recording
            .path
            .as_deref()
            .is_some_and(|path| path.contains("recording-")),
        "recording plans a file path",
    )?;
    core.stop_recording(T + 1100)
        .map_err(|error| format!("stop recording: {error}"))?;
    ensure(
        !core.outputs().recording().status.is_active(),
        "recording stops",
    )?;
    core.clear_recording(T + 1200);

    // --- Diagnostics & activation -------------------------------------------
    let diagnostics = core.diagnostics_snapshot(T + 1300);
    ensure(
        diagnostics.entries.len() > 5,
        "operator actions are logged to diagnostics",
    )?;
    ensure(
        diagnostics.backend_produces_pixels && diagnostics.transport_is_mock,
        "diagnostics identify pixel-producing compositor and mock transport",
    )?;
    ensure(
        diagnostics.compositor.frames_rendered > 0
            && diagnostics.compositor.last_width > 0
            && diagnostics.compositor.produces_pixels,
        "diagnostics report measured compositor frames and dimensions",
    )?;
    ensure(
        diagnostics.programme_queue.capacity >= 1 && diagnostics.programme_queue.pushed > 0,
        "diagnostics report programme queue pressure and drops",
    )?;
    ensure(
        !diagnostics.adapters_note.is_empty(),
        "diagnostics carry the mock adapter note",
    )?;
    let activation = core.activation_snapshot();
    ensure(
        activation.revision > 0
            && activation
                .elements_by_surface
                .contains_key(Surface::Preview.as_str()),
        "activation snapshot tracks both surfaces",
    )?;

    Ok(())
}

/// Exercise the typed application core and SQLite persistence without a
/// display, GPU, Electron or Slint runtime. Used by `--check`.
pub fn run_core_smoke() -> Result<(), String> {
    use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

    use app_commands::{AppCommand, ContentAction, PresentationEdit};
    use platform::AppDirectories;

    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_nanos())
        .unwrap_or(0);
    let root = std::env::temp_dir().join(format!(
        "live-psalms-check-{}-{stamp}",
        std::process::id()
    ));
    let directories = AppDirectories {
        config_dir: root.join("config"),
        data_dir: root.join("data"),
        cache_dir: root.join("cache"),
        log_dir: root.join("logs"),
    };
    let result = (|| -> Result<(), String> {
        let mut services = crate::services::CoreServices::bootstrap_with(
            platform::with_directories(directories.clone()),
            false,
        )
        .map_err(|error| format!("core bootstrap: {error}"))?;
        ensure(
            !services.content().presentations.is_empty()
                && !services.content().songs.is_empty()
                && services.content().bible.translations.len() >= 2
                && services.content().bible.catalog.len() == 14,
            "seeded content workspace and 14-entry Bible catalogue are available",
        )?;
        services
            .submit(AppCommand::SetMetadata {
                key: "check.metadata".to_owned(),
                value: "persisted".to_owned(),
            })
            .map_err(|error| format!("metadata command: {error}"))?;
        services
            .content_action(ContentAction::CreatePresentation {
                title: "Headless core check".to_owned(),
            })
            .map_err(|error| format!("create presentation command: {error}"))?;
        let deadline = Instant::now() + Duration::from_secs(5);
        let mut created_id = None;
        while Instant::now() < deadline {
            services.poll_events();
            if let Some(presentation) = services
                .content()
                .presentations
                .iter()
                .find(|presentation| presentation.metadata.title == "Headless core check")
            {
                created_id = Some(presentation.id.clone());
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        let created_id = created_id.ok_or("created presentation event did not arrive")?;
        services
            .content_action(ContentAction::EditPresentation {
                edit: PresentationEdit::AddSlide,
            })
            .map_err(|error| format!("edit presentation command: {error}"))?;
        let deadline = Instant::now() + Duration::from_secs(5);
        let mut slide_count = 0;
        while Instant::now() < deadline {
            services.poll_events();
            if let Some(presentation) = services
                .content()
                .presentations
                .iter()
                .find(|presentation| presentation.id == created_id)
            {
                slide_count = presentation.slides.len();
                if slide_count == 2 {
                    break;
                }
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        ensure(slide_count == 2, "presentation edit is applied")?;

        // Phase 4 presentation editor / layout / shape / PDF export.
        for action in [
            ContentAction::EditPresentation {
                edit: PresentationEdit::ApplyLayout {
                    layout_id: "title".to_owned(),
                    replace: true,
                },
            },
            ContentAction::EditPresentation {
                edit: PresentationEdit::AddShape {
                    shape: content::ShapeKind::Star,
                    bounds: content::Bounds::new(150.0, 150.0, 420.0, 420.0),
                    fill: content::Color::rgb(250, 190, 40),
                    name: Some("Headless star".to_owned()),
                },
            },
        ] {
            services
                .content_action(action)
                .map_err(|error| format!("phase4 editor command: {error}"))?;
        }
        let deadline = Instant::now() + Duration::from_secs(5);
        let mut phase4_shape_ready = false;
        while Instant::now() < deadline {
            services.poll_events();
            if services
                .content()
                .presentations
                .iter()
                .find(|presentation| presentation.id == created_id)
                .is_some_and(|presentation| {
                    presentation.slides.iter().any(|slide| {
                        slide.elements.iter().any(|element| {
                            matches!(
                                &element.kind,
                                content::ElementKind::Shape(shape)
                                    if shape.shape == content::ShapeKind::Star
                            )
                        })
                    })
                })
            {
                phase4_shape_ready = true;
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        ensure(
            phase4_shape_ready,
            "presentation layout and shape edits are applied",
        )?;
        let pdf_path = root.join("phase4-check.pdf");
        services
            .content_action(ContentAction::ExportPresentationPdfToPath {
                id: created_id.clone(),
                path: pdf_path.display().to_string(),
            })
            .map_err(|error| format!("phase4 pdf export command: {error}"))?;
        // Software PDF rasterisation in unoptimised debug builds can take
        // considerably longer than release builds.
        let deadline = Instant::now() + Duration::from_secs(150);
        let mut pdf_ready = false;
        while Instant::now() < deadline {
            services.poll_events();
            if let Ok(bytes) = std::fs::read(&pdf_path)
                && bytes.starts_with(b"%PDF-1.4")
                && bytes.windows(5).any(|window| window == b"/Page")
            {
                pdf_ready = true;
                break;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        ensure(pdf_ready, "presentation PDF export writes a valid PDF")?;

        // Bible tab workflows: reference search, immediate whole-chapter add
        // and Make presentation with original-style title.
        services
            .content_action(ContentAction::SetBibleSearch {
                query: "John 3:16".to_owned(),
            })
            .map_err(|error| format!("bible search command: {error}"))?;
        let deadline = Instant::now() + Duration::from_secs(5);
        let mut reference_hit = false;
        while Instant::now() < deadline {
            services.poll_events();
            if services.content().bible.search_hits.iter().any(|hit| {
                hit.book == "John" && hit.chapter == 3 && hit.verse == 16
            }) {
                reference_hit = true;
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        ensure(reference_hit, "Bible reference search finds John 3:16")?;
        services
            .content_action(ContentAction::AddBibleChapterToService {
                book: "John".to_owned(),
                chapter: 3,
            })
            .map_err(|error| format!("bible chapter add command: {error}"))?;
        let deadline = Instant::now() + Duration::from_secs(5);
        let mut chapter_added = false;
        while Instant::now() < deadline {
            services.poll_events();
            let snapshot = services.snapshot();
            let has_item = snapshot
                .content
                .services
                .iter()
                .any(|service| {
                    service.items.iter().any(|item| matches!(
                        &item.source,
                        Some(content::ServiceItemSource::Bible { passage })
                            if passage.book == "John"
                                && passage.chapter == 3
                                && passage.start_verse == 1
                                && passage.end_verse == 36
                    ))
                });
            if has_item && snapshot.content.runtime.preview_state().slide_count == 36 {
                chapter_added = true;
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        ensure(chapter_added, "Bible whole-chapter add loads 36 verses into Preview")?;
        services
            .content_action(ContentAction::CreateBiblePresentationForPassage {
                book: "John".to_owned(),
                chapter: 3,
                start_verse: 16,
                end_verse: Some(16),
            })
            .map_err(|error| format!("bible make presentation command: {error}"))?;
        let deadline = Instant::now() + Duration::from_secs(5);
        let mut bible_presentation_id = None;
        while Instant::now() < deadline {
            services.poll_events();
            if let Some(presentation) = services
                .content()
                .presentations
                .iter()
                .find(|presentation| presentation.metadata.title == "John 3:16")
            {
                bible_presentation_id = Some(presentation.id.clone());
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        ensure(
            bible_presentation_id.is_some(),
            "Bible Make presentation saves John 3:16",
        )?;
        let deadline = Instant::now() + Duration::from_secs(5);
        let mut metadata_saved = false;
        while Instant::now() < deadline {
            services.poll_events();
            if services
                .snapshot()
                .metadata
                .get("check.metadata")
                .is_some_and(|value| value == "persisted")
            {
                metadata_saved = true;
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        ensure(metadata_saved, "durable metadata is saved")?;
        services.shutdown();

        let mut reopened = crate::services::CoreServices::bootstrap_with(
            platform::with_directories(directories.clone()),
            false,
        )
        .map_err(|error| format!("core reopen: {error}"))?;
        ensure(
            reopened
                .content()
                .presentations
                .iter()
                .any(|presentation| presentation.id == created_id
                    && presentation.slides.len() == 2),
            "created presentation and slide edit survive restart",
        )?;
        ensure(
            reopened
                .snapshot()
                .metadata
                .get("check.metadata")
                .is_some_and(|value| value == "persisted"),
            "durable metadata survives restart",
        )?;
        ensure(
            reopened.content().presentations.iter().any(|presentation| {
                Some(&presentation.id) == bible_presentation_id.as_ref()
                    && presentation.metadata.title == "John 3:16"
                    && presentation.slides.len() == 1
            }),
            "Bible-created presentation survives restart",
        )?;
        reopened.shutdown();
        Ok(())
    })();
    let _ = std::fs::remove_dir_all(&root);
    result
}
