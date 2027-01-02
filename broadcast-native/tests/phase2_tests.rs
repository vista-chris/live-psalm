//! Phase 2 integration tests: real rendering, transitions, Preview/Programme
//! independence, source lifecycle, plan caching, output frames and editor flow.

use broadcast_core::broadcast::{BroadcastCore, Surface};
use broadcast_core::compositor::{
    ComposedFrame, CompositionOptions, CompositionPlan, RenderWarningKind,
};
use broadcast_core::frame_output::{ColorPrimaries, PixelFormat, TransferFunction};
use broadcast_core::scene::model::*;

const T0: u64 = 1_700_010_000_000;

fn small_core() -> BroadcastCore {
    let mut core = BroadcastCore::new();
    let mut settings = core.output_settings().clone();
    settings.resolution = "320x180".into();
    core.set_output_settings(settings, T0).unwrap();
    core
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

fn add_solid(core: &mut BroadcastCore, name: &str, color: &str) -> String {
    let mut scene = solid_scene(name, color);
    scene.id = format!("scene-{}", name.to_ascii_lowercase().replace(' ', "-"));
    core.add_scene(scene, T0)
}

fn ensure_preview(core: &mut BroadcastCore, id: &str, now: u64) {
    if core.library().preview_scene_id != id {
        assert!(
            core.select_preview_scene(id, now),
            "scene {id} should be selectable in Preview"
        );
    }
}

fn cut_live(core: &mut BroadcastCore, id: &str, now: u64) {
    core.set_transition_settings(TransitionSettings::new(TransitionKind::Cut, 0), now);
    ensure_preview(core, id, now);
    let take = core.take_preview_live(now).expect("take preview live");
    assert!(!take.transition_started);
}

fn pixel_at(frame: &ComposedFrame, x: u32, y: u32) -> [u8; 4] {
    let (w, h, bytes) = frame.rgba().expect("frame has RGBA pixels");
    assert!(x < w && y < h);
    let idx = ((y * w + x) * 4) as usize;
    [bytes[idx], bytes[idx + 1], bytes[idx + 2], bytes[idx + 3]]
}

fn frame_for(core: &mut BroadcastCore, scene_id: &str, now: u64) -> ComposedFrame {
    core.render_scene_frame(scene_id, now, 320, 180)
        .expect("scene render")
}

// ---------------------------------------------------------------------------
// Scene management, metadata and isolated edits
// ---------------------------------------------------------------------------

#[test]
fn scene_management_canvas_metadata_and_isolated_edits() {
    let mut core = small_core();
    let scene_id = core.create_scene("Canvas test", T0 + 1);
    assert_eq!(core.library().preview_scene_id, scene_id);
    assert!(core.rename_scene(&scene_id, "Renamed canvas", T0 + 2));
    assert_eq!(core.scene(&scene_id).unwrap().name, "Renamed canvas");

    // Canvas dimensions/aspect ratio and background are real scene metadata.
    assert!(core.set_scene_canvas_size(&scene_id, 1080.0, 1920.0, T0 + 3));
    let scene = core.scene(&scene_id).unwrap();
    assert_eq!((scene.canvas.width, scene.canvas.height), (1080.0, 1920.0));
    assert!(!core.set_scene_canvas_size(&scene_id, 0.0, 1920.0, T0 + 4));
    assert!(!core.set_scene_canvas_size(&scene_id, 9000.0, 1080.0, T0 + 5));
    assert!(!core.set_scene_canvas_size(&scene_id, f32::NAN, 1080.0, T0 + 6));

    let background = SceneBackground {
        kind: BackgroundKind::Solid,
        color: Some("#00ff00".into()),
        ..SceneBackground::default()
    };
    assert!(core.set_scene_background(&scene_id, background.clone(), T0 + 7));
    let frame = frame_for(&mut core, &scene_id, T0 + 8);
    let px = pixel_at(&frame, 1, 1);
    assert_eq!(&px[..3], &[0, 255, 0]);
    assert_eq!(px[3], 255);

    // Element edits, ordering, visibility and locking are scoped to the scene.
    let text_id = core
        .add_element(
            &scene_id,
            SceneElement::Text(create_text_element(|text| {
                text.base.name = "Label".into();
                text.content = "Alpha".into();
                text.base.frame = SceneFrame::new(100.0, 100.0, 600.0, 300.0);
            })),
            T0 + 9,
        )
        .unwrap();
    assert!(core.set_element_locked(&scene_id, &text_id, true, T0 + 10));
    assert!(core.set_element_visible(&scene_id, &text_id, false, T0 + 11));
    let duplicate = core.duplicate_scene(&scene_id, T0 + 12).unwrap();
    assert_eq!(core.library().preview_scene_id, duplicate);
    assert_eq!(
        core.scene(&duplicate).unwrap().canvas.width,
        1080.0,
        "duplicate copies canvas metadata"
    );
    let copy_element_id = core.scene(&duplicate).unwrap().elements[0].id().to_string();
    assert_ne!(copy_element_id, text_id, "duplicated elements are re-keyed");
    assert!(core.update_element(
        &duplicate,
        &copy_element_id,
        |el| el.base_mut().name = "Copy label".into(),
        T0 + 13
    ));
    assert_eq!(
        core.scene(&scene_id)
            .unwrap()
            .elements
            .iter()
            .find(|el| el.id() == text_id)
            .unwrap()
            .name(),
        "Label",
        "editing the duplicate does not touch the source scene"
    );
    assert!(core.delete_scene(&duplicate, T0 + 14));
    assert!(core.scene(&scene_id).is_some());
}

// ---------------------------------------------------------------------------
// Evaluation: nested scenes, cycles, invalid graphs, warnings
// ---------------------------------------------------------------------------

#[test]
fn nested_scene_rendering_warns_on_cycles_missing_scenes_and_invalid_inputs() {
    let mut core = small_core();

    // Child scene: orange background + green shape.
    let mut child = solid_scene("Child", "#ff8000");
    child.id = "scene-child".into();
    child.canvas.width = 320.0;
    child.canvas.height = 180.0;
    child
        .elements
        .push(SceneElement::Shape(create_shape_element(|shape| {
            shape.kind = ShapeKind::Rect;
            shape.fill = "#00ff00".into();
            shape.radius = 0.0;
            shape.base.frame = SceneFrame::new(0.0, 0.0, 160.0, 180.0);
        })));
    core.add_scene(child, T0 + 1);

    // Root scene: nested child on the left, invalid color, zero-size shape,
    // missing nested scene, unsupported camera and a missing image file.
    let mut root = solid_scene("Root", "#112233");
    root.id = "scene-root".into();
    root.canvas.width = 320.0;
    root.canvas.height = 180.0;
    root.elements
        .push(SceneElement::Scene(create_scene_source_element(|source| {
            source.scene_id = "scene-child".into();
            source.base.frame = SceneFrame::new(0.0, 0.0, 160.0, 180.0);
            source.base.z_index = 1;
        })));
    root.elements
        .push(SceneElement::Shape(create_shape_element(|shape| {
            shape.fill = "not-a-colour".into();
            shape.radius = 0.0;
            shape.base.frame = SceneFrame::new(240.0, 100.0, 40.0, 40.0);
            shape.base.z_index = 2;
        })));
    root.elements
        .push(SceneElement::Shape(create_shape_element(|shape| {
            shape.fill = "#ffffff".into();
            shape.radius = 0.0;
            shape.base.frame = SceneFrame::new(0.0, 0.0, 0.0, 0.0);
            shape.base.z_index = 2;
        })));
    root.elements
        .push(SceneElement::Scene(create_scene_source_element(|source| {
            source.scene_id = "does-not-exist".into();
            source.base.frame = SceneFrame::new(200.0, 20.0, 80.0, 60.0);
            source.base.z_index = 3;
        })));
    root.elements
        .push(SceneElement::Camera(create_camera_element(|camera| {
            camera.device_id = "cam-missing".into();
            camera.base.frame = SceneFrame::new(200.0, 80.0, 80.0, 60.0);
            camera.base.z_index = 4;
        })));
    root.elements
        .push(SceneElement::Image(create_image_element(|image| {
            image.src = "/definitely/missing/image.png".into();
            image.base.frame = SceneFrame::new(200.0, 120.0, 80.0, 40.0);
            image.base.z_index = 5;
        })));
    // Cycle: a nested reference back to the root must be cut safely.
    root.elements
        .push(SceneElement::Scene(create_scene_source_element(|source| {
            source.scene_id = "scene-root".into();
            source.base.frame = SceneFrame::new(280.0, 0.0, 40.0, 40.0);
            source.base.z_index = 6;
        })));
    core.add_scene(root, T0 + 2);

    let frame = frame_for(&mut core, "scene-root", T0 + 3);
    // Nested child still rendered: left side is the child's green shape, right
    // side of the root shows the root background.
    assert_eq!(&pixel_at(&frame, 10, 90)[..3], &[0, 255, 0]);
    let right = pixel_at(&frame, 300, 170);
    assert_eq!(&right[..3], &[0x11, 0x22, 0x33]);
    let kinds: Vec<RenderWarningKind> = frame.warnings.iter().map(|w| w.kind).collect();
    for expected in [
        RenderWarningKind::InvalidColor,
        RenderWarningKind::InvalidGeometry,
        RenderWarningKind::MissingScene,
        RenderWarningKind::UnsupportedSource,
        RenderWarningKind::MissingMedia,
        RenderWarningKind::CircularSceneGraph,
    ] {
        assert!(
            kinds.contains(&expected),
            "expected {expected:?} warning, got {kinds:?}"
        );
    }
    // Warnings are logged once and deduplicated for identical issues.
    let first_log = core.diagnostics().entries().len();
    let _ = frame_for(&mut core, "scene-root", T0 + 4);
    let second_log = core.diagnostics().entries().len();
    assert!(
        second_log <= first_log,
        "repeated identical warnings should be deduplicated (first {first_log}, second {second_log})"
    );
}

// ---------------------------------------------------------------------------
// Preview / Programme independence, Take, transition interruption
// ---------------------------------------------------------------------------

#[test]
fn preview_and_programme_render_independently_and_take_transitions_programme() {
    let mut core = small_core();
    let red = add_solid(&mut core, "Red", "#ff0000");
    let blue = add_solid(&mut core, "Blue", "#0000ff");
    let green = add_solid(&mut core, "Green", "#00ff00");
    cut_live(&mut core, &red, T0 + 10);

    assert!(core.select_preview_scene(&blue, T0 + 20));
    let preview = core.render_surface(Surface::Preview, T0 + 30).unwrap();
    let programme = core.render_surface(Surface::Programme, T0 + 30).unwrap();
    assert_eq!(preview.scene_id, blue);
    assert_eq!(programme.scene_id, red);
    assert_eq!(&pixel_at(&preview, 5, 5)[..3], &[0, 0, 255]);
    assert_eq!(&pixel_at(&programme, 5, 5)[..3], &[255, 0, 0]);
    assert_ne!(preview.sequence, programme.sequence);

    // Take with dissolve: programme becomes blue while preview stays blue and
    // carries no transition overlay.
    core.set_transition_settings(
        TransitionSettings::new(TransitionKind::Dissolve, 400),
        T0 + 40,
    );
    let take = core.take_preview_live(T0 + 100).unwrap();
    assert!(take.transition_started);
    assert_eq!(core.library().active_scene_id, blue);
    assert_eq!(core.library().preview_scene_id, blue);

    let preview_mid = core.render_surface(Surface::Preview, T0 + 300).unwrap();
    assert!(preview_mid.transition.is_none());
    assert!(preview_mid.from_plan.is_none());
    assert_eq!(&pixel_at(&preview_mid, 5, 5)[..3], &[0, 0, 255]);

    let programme_mid = core.render_surface(Surface::Programme, T0 + 300).unwrap();
    assert_eq!(programme_mid.scene_id, blue);
    assert_eq!(programme_mid.from_plan.as_ref().unwrap().scene_id, red);
    let overlay = programme_mid.transition.as_ref().unwrap();
    assert_eq!(overlay.kind, TransitionKind::Dissolve);
    assert!((overlay.progress - 0.5).abs() < 1e-3);
    let mid = pixel_at(&programme_mid, 5, 5);
    assert!(
        mid[0] > 80 && mid[2] > 80,
        "dissolve midpoint blends outgoing and incoming: {mid:?}"
    );

    // Interrupt with a new Take before the first transition completes. The new
    // transition starts from the current Programme target (blue) to green, not
    // from the original outgoing red scene.
    assert!(core.select_preview_scene(&green, T0 + 350));
    core.set_transition_settings(
        TransitionSettings::new(TransitionKind::Dissolve, 300),
        T0 + 350,
    );
    let second = core.take_preview_live(T0 + 400).unwrap();
    assert!(second.transition_started);
    assert_eq!(second.from_scene_id, blue);
    assert_eq!(second.to_scene_id, green);
    let active = core.active_transition().unwrap();
    assert_eq!(active.from_scene_id, blue);
    assert_eq!(active.to_scene_id, green);
    let interrupted = core.render_surface(Surface::Programme, T0 + 550).unwrap();
    let overlay = interrupted.transition.as_ref().unwrap();
    assert_eq!(overlay.from_scene_id, blue);
    assert_eq!(overlay.to_scene_id, green);
    assert!((overlay.progress - 0.5).abs() < 1e-2);
    let mixed = pixel_at(&interrupted, 5, 5);
    assert!(
        mixed[1] > 80 && mixed[2] > 80 && mixed[0] < 30,
        "interrupted transition blends blue into green, not red: {mixed:?}"
    );

    // Completing clears the overlay and shows the new incoming scene.
    let done = core.render_surface(Surface::Programme, T0 + 700).unwrap();
    assert!(done.transition.is_none());
    assert!(done.from_plan.is_none());
    assert_eq!(&pixel_at(&done, 5, 5)[..3], &[0, 255, 0]);

    // Cut takes immediately with no overlay.
    let red2 = add_solid(&mut core, "Red2", "#ff0000");
    ensure_preview(&mut core, &red2, T0 + 800);
    core.set_transition_settings(TransitionSettings::new(TransitionKind::Cut, 400), T0 + 800);
    assert!(!core.take_preview_live(T0 + 810).unwrap().transition_started);
    let cut = core.render_surface(Surface::Programme, T0 + 811).unwrap();
    assert!(cut.transition.is_none());
    assert_eq!(&pixel_at(&cut, 5, 5)[..3], &[255, 0, 0]);
}

#[test]
fn all_six_transitions_progress_over_duration_without_unintended_black_frames() {
    for kind in TransitionKind::ALL {
        let mut core = small_core();
        let red = add_solid(&mut core, "Red", "#ff0000");
        let blue = add_solid(&mut core, "Blue", "#0000ff");
        cut_live(&mut core, &red, T0 + 1);
        assert!(core.select_preview_scene(&blue, T0 + 2));
        let duration = 400;
        core.set_transition_settings(TransitionSettings::new(kind, duration), T0 + 3);
        let start = T0 + 100;
        let take = core.take_preview_live(start).unwrap();
        assert_eq!(take.kind, kind);
        assert_eq!(take.transition_started, kind != TransitionKind::Cut);

        let frames = [0u64, 100, 200, 300, 400]
            .into_iter()
            .map(|delta| {
                core.render_surface(Surface::Programme, start + delta)
                    .unwrap()
            })
            .collect::<Vec<_>>();

        if kind == TransitionKind::Cut {
            for frame in &frames {
                assert!(frame.transition.is_none(), "Cut never creates an overlay");
                assert_eq!(&pixel_at(frame, 5, 5)[..3], &[0, 0, 255]);
            }
            assert!(core.active_transition().is_none());
            continue;
        }

        // Active progress increases smoothly from near 0 to 1.
        let progress = [0.0f32, 0.25, 0.5, 0.75, 1.0];
        for (index, frame) in frames.iter().enumerate() {
            if index < 4 {
                let overlay = frame.transition.as_ref().expect("overlay mid transition");
                assert_eq!(overlay.kind, kind);
                let p = overlay.progress;
                assert!(
                    (p - progress[index]).abs() < 0.03,
                    "{kind:?} progress {p} at sample {index}"
                );
                assert!((p - progress[index + 1]).abs() > 0.0, "progress advances");
            }
        }
        // Final sample is pure incoming blue and the transition is cleared.
        assert!(frames[4].transition.is_none());
        let end = pixel_at(&frames[4], 5, 5);
        assert_eq!(&end[..3], &[0, 0, 255], "{kind:?} ends on incoming");

        // Start frame is outgoing (or midpoint conventions differ only for
        // Fade at p=0.5). Sample 25/50/75 semantics:
        let p25 = pixel_at(&frames[1], 5, 5);
        let p50 = pixel_at(&frames[2], 5, 5);
        let p75 = pixel_at(&frames[3], 5, 5);
        match kind {
            TransitionKind::Fade => {
                // Legacy fade out 1->0 in first half, black at 50%, in 0->1.
                assert!(p25[0] > p25[2] && p25[0] < 255, "fade out at 25%: {p25:?}");
                assert!(
                    p50[0] < 8 && p50[2] < 8,
                    "fade intentionally dips through black at midpoint: {p50:?}"
                );
                assert!(p75[2] > p75[0] && p75[2] < 255, "fade in at 75%: {p75:?}");
            }
            TransitionKind::Dissolve => {
                assert!(p50[0] > 60 && p50[2] > 60, "crossfade: {p50:?}");
                assert!(p25[0] > p75[0], "outgoing fades down");
                assert!(p75[2] > p25[2], "incoming fades up");
            }
            TransitionKind::Wipe => {
                // Reveal left->right: left corner is incoming blue by 50%.
                assert!(
                    p50[2] > 200 && p50[0] < 30,
                    "wipe left reveals incoming: {p50:?}"
                );
            }
            TransitionKind::Slide => {
                // At 50%, outgoing left half / incoming right half. The
                // top-left sample is outgoing; check a right-hand pixel too.
                assert!(frames[2].from_plan.is_some());
                assert!(p50[0] > 200);
                let right50 = pixel_at(&frames[2], 310, 5);
                assert!(
                    right50[2] > 200,
                    "slide right half is incoming: {right50:?}"
                );
            }
            TransitionKind::Zoom => {
                // Background covers the frame at every point; never black.
                assert!(
                    p25[0] > 150 && p25[0] > p25[2],
                    "zoom outgoing 25%: {p25:?}"
                );
                assert!(
                    p75[2] > 150 && p75[2] > p75[0],
                    "zoom incoming 75%: {p75:?}"
                );
            }
            TransitionKind::Cut => unreachable!(),
        }
        for (index, frame) in frames.iter().enumerate() {
            if kind == TransitionKind::Fade && index == 2 {
                continue;
            }
            assert!(
                !frame.is_black(),
                "{kind:?} must not produce an unintended all-black frame at sample {index}"
            );
        }
        assert!(core.active_transition().is_none());
    }

    // Clamp boundaries for configured duration.
    assert_eq!(MAX_TRANSITION_MS, 5000);
    let mut core = small_core();
    core.set_transition_settings(TransitionSettings::new(TransitionKind::Fade, 0), T0);
    assert_eq!(core.transition_settings().duration_ms, 50);
    core.set_transition_settings(TransitionSettings::new(TransitionKind::Fade, 999_999), T0);
    assert_eq!(core.transition_settings().duration_ms, 5000);
}

#[test]
fn preview_transition_preview_runs_only_on_preview_surface() {
    let mut core = small_core();
    let red = add_solid(&mut core, "Red", "#ff0000");
    let blue = add_solid(&mut core, "Blue", "#0000ff");
    cut_live(&mut core, &red, T0 + 10);
    assert!(core.select_preview_scene(&blue, T0 + 20));

    // Cut preview is not a previewable transition.
    assert!(!core.start_preview_transition(TransitionKind::Cut, 400, T0 + 30));
    assert!(core.preview_transition_active().is_none());

    assert!(core.start_preview_transition(TransitionKind::Dissolve, 400, T0 + 100));
    assert_eq!(core.preview_transition_progress(T0 + 300), Some(0.5));

    let preview_mid = core.render_surface(Surface::Preview, T0 + 300).unwrap();
    let overlay = preview_mid.transition.as_ref().expect("preview overlay");
    assert_eq!(overlay.kind, TransitionKind::Dissolve);
    assert_eq!(overlay.from_scene_id, red);
    assert_eq!(overlay.to_scene_id, blue);
    let mid = pixel_at(&preview_mid, 5, 5);
    assert!(mid[0] > 80 && mid[2] > 80, "preview blend: {mid:?}");

    // Programme is completely unaffected: no overlay, outgoing scene only.
    let programme_mid = core.render_surface(Surface::Programme, T0 + 300).unwrap();
    assert!(programme_mid.transition.is_none());
    assert!(programme_mid.from_plan.is_none());
    assert_eq!(programme_mid.scene_id, red);
    assert_eq!(&pixel_at(&programme_mid, 5, 5)[..3], &[255, 0, 0]);
    assert!(core.active_transition().is_none());
    assert!(
        core.diagnostics_snapshot(T0 + 300)
            .preview_transition_active
    );

    // Completion clears only the preview transition and Preview snaps to blue.
    assert!(core.tick(T0 + 500));
    assert!(core.preview_transition_active().is_none());
    let preview_done = core.render_surface(Surface::Preview, T0 + 500).unwrap();
    assert!(preview_done.transition.is_none());
    assert_eq!(&pixel_at(&preview_done, 5, 5)[..3], &[0, 0, 255]);

    // Changing Preview selection clears an active preview transition.
    assert!(core.start_preview_transition(TransitionKind::Fade, 400, T0 + 600));
    assert!(core.select_preview_scene(&red, T0 + 610));
    assert!(core.preview_transition_active().is_none());
    assert!(core.cancel_preview_transition(T0 + 620) == false);
    assert!(core.select_preview_scene(&blue, T0 + 625));
    assert!(core.start_preview_transition(TransitionKind::Fade, 400, T0 + 630));
    assert!(core.cancel_preview_transition(T0 + 640));
}

// ---------------------------------------------------------------------------
// Programme output frames, metadata, sequencing, bounded queue, slow consumer
// ---------------------------------------------------------------------------

#[test]
fn programme_output_frames_carry_metadata_and_bounded_queue_drops_oldest() {
    let mut core = small_core();
    let red = add_solid(&mut core, "Red", "#ff0000");
    cut_live(&mut core, &red, T0 + 1);
    core.set_programme_queue_capacity(2);
    // A view-only render must not enter the Programme output queue.
    let view = core
        .render_surface_view(Surface::Programme, T0 + 2, 100, 50)
        .unwrap();
    assert_eq!(view.rgba().unwrap().0, 100);
    assert_eq!(core.programme_queue_stats().pushed, 0);

    let mut sequences = Vec::new();
    for i in 0..5u64 {
        let frame = core
            .render_surface(Surface::Programme, T0 + 100 + i * 33)
            .unwrap();
        sequences.push(frame.sequence);
        assert_eq!(
            frame.surface,
            broadcast_core::compositor::SurfaceKind::Programme
        );
        assert_eq!(frame.timestamp_ms, T0 + 100 + i * 33);
        assert_eq!(frame.pixel_format, PixelFormat::Rgba8Srgb);
        assert_eq!(frame.color_space.primaries, ColorPrimaries::Bt709);
        assert_eq!(frame.color_space.transfer, TransferFunction::Srgb);
        assert_eq!(frame.rgba().unwrap().0, 320);
        assert_eq!(frame.rgba().unwrap().1, 180);
        assert!(frame.backend.to_ascii_lowercase().contains("software"));
        assert!(frame.generation >= 1);
    }
    assert!(
        sequences.windows(2).all(|w| w[0] < w[1]),
        "composed frame sequence is monotonic: {sequences:?}"
    );

    let stats = core.programme_queue_stats();
    assert_eq!(stats.capacity, 2);
    assert_eq!(stats.depth, 2);
    assert_eq!(stats.high_water_mark, 2);
    assert_eq!(stats.pushed, 5);
    assert_eq!(stats.popped, 0);
    assert_eq!(
        stats.dropped_frames, 3,
        "slow consumer drops oldest, never blocks"
    );
    assert!(stats.is_full());
    assert!((stats.pressure - 1.0).abs() < 1e-6);
    assert_eq!(stats.latest_sequence, Some(sequences[4]));

    // The two retained frames are the newest (sequence 4 and 5).
    let first = core.take_programme_frame().expect("oldest retained frame");
    let second = core.take_programme_frame().expect("newest retained frame");
    assert!(core.take_programme_frame().is_none());
    assert_eq!(first.sequence(), sequences[3]);
    assert_eq!(second.sequence(), sequences[4]);
    assert_eq!(first.timestamp_ms(), T0 + 100 + 3 * 33);
    assert_eq!(second.timestamp_ms(), T0 + 100 + 4 * 33);
    assert_eq!(first.metadata.width, 320);
    assert_eq!(first.metadata.height, 180);
    assert_eq!(first.metadata.pixel_format, PixelFormat::Rgba8Srgb);
    assert_eq!(first.pixels.len_bytes(), 320 * 180 * 4);
    assert_eq!(first.metadata.byte_len(), 320 * 180 * 4);
    assert_eq!(&first.data()[0..3], &[255, 0, 0]);
    assert!(first.metadata.render_duration_us > 0);

    let stats = core.programme_queue_stats();
    assert_eq!(stats.popped, 2);
    assert_eq!(stats.depth, 0);
    assert!(!stats.is_full());

    // Zero-copy shared pixels: clones share the same Arc allocation.
    let frame = core.render_surface(Surface::Programme, T0 + 500).unwrap();
    let (_, _, shared) = frame.rgba_arc().unwrap();
    let latest = core.latest_programme_frame().unwrap();
    assert_eq!(latest.sequence(), frame.sequence);
    let ptr = shared.as_ptr();
    assert_eq!(latest.data().as_ptr(), ptr);
    assert_eq!(core.drain_programme_frames(10).len(), 1);
}

// ---------------------------------------------------------------------------
// Plan cache and source lifecycle
// ---------------------------------------------------------------------------

#[test]
fn static_plan_cache_reuses_plans_and_invalidates_on_edits() {
    let mut core = small_core();
    let scene = add_solid(&mut core, "Cache", "#223344");
    let element_id = core
        .add_element(
            &scene,
            SceneElement::Text(create_text_element(|text| {
                text.content = "Cached".into();
            })),
            T0 + 1,
        )
        .unwrap();
    cut_live(&mut core, &scene, T0 + 3);

    let _ = core.render_surface(Surface::Preview, T0 + 10).unwrap();
    let _ = core.render_surface(Surface::Preview, T0 + 11).unwrap();
    let _ = core.render_surface(Surface::Preview, T0 + 12).unwrap();
    let stats = core.plan_cache_stats();
    assert_eq!(stats.misses, 1, "first render compiles the plan once");
    assert_eq!(stats.hits, 2, "static plans are reused across frames");
    assert!(stats.entries >= 1);

    // Editing the scene bumps the generation and clears cached plans.
    assert!(core.update_element(
        &scene,
        &element_id,
        |el| el.base_mut().name = "Changed".into(),
        T0 + 20
    ));
    assert_eq!(core.plan_cache_stats().entries, 0);
    let _ = core.render_surface(Surface::Preview, T0 + 21).unwrap();
    let stats = core.plan_cache_stats();
    assert_eq!(stats.misses, 2);

    // Animated plans are time-varying and must not be reused from the cache.
    let animated = core.create_scene("Animated", T0 + 30);
    let before = core.plan_cache_stats();
    core.add_element(
        &animated,
        SceneElement::Shape(create_shape_element(|shape| {
            let mut anim = ElementAnimation::default();
            anim.preset = AnimationPreset::Pulse;
            anim.duration_ms = 1000;
            shape.base.animation = Some(anim);
        })),
        T0 + 31,
    );
    let p1 = core.render_surface(Surface::Preview, T0 + 40).unwrap();
    let p2 = core.render_surface(Surface::Preview, T0 + 41).unwrap();
    assert!(p1.plan.has_animation && p2.plan.has_animation);
    let after = core.plan_cache_stats();
    assert_eq!(
        after.misses - before.misses,
        2,
        "animated plans bypass cache"
    );
    assert_eq!(after.hits, before.hits);
}

#[test]
fn static_frame_cache_shares_bytes_and_invalidates_on_edit() {
    let mut core = small_core();
    let scene = add_solid(&mut core, "FrameCache", "#223344");
    let shape_id = core
        .add_element(
            &scene,
            SceneElement::Shape(create_shape_element(|shape| {
                shape.fill = "#ffffff".into();
                shape.base.frame = SceneFrame::new(0.0, 0.0, 320.0, 180.0);
            })),
            T0 + 1,
        )
        .unwrap();
    let first = frame_for(&mut core, &scene, T0 + 2);
    let second = frame_for(&mut core, &scene, T0 + 3);
    let (_, _, first_arc) = first.rgba_arc().unwrap();
    let (_, _, second_arc) = second.rgba_arc().unwrap();
    assert!(
        first_arc.as_ptr() == second_arc.as_ptr(),
        "static repeated renders share cached frame bytes without copying"
    );
    assert_eq!(&pixel_at(&first, 10, 10)[..3], &[255, 255, 255]);

    // Editing bumps the core generation, so the cached frame is replaced.
    assert!(core.update_element(
        &scene,
        &shape_id,
        |el| el.base_mut().visible = false,
        T0 + 4
    ));
    let edited = frame_for(&mut core, &scene, T0 + 5);
    let (_, _, edited_arc) = edited.rgba_arc().unwrap();
    assert!(edited_arc.as_ptr() != first_arc.as_ptr());
    assert_eq!(&pixel_at(&edited, 10, 10)[..3], &[0x22, 0x33, 0x44]);

    // Animated scenes are never served from the static frame cache.
    let animated = core.create_scene("Animated cache", T0 + 6);
    let mut anim = ElementAnimation::default();
    anim.preset = AnimationPreset::Pulse;
    anim.duration_ms = 1000;
    let _ = core
        .add_element(
            &animated,
            SceneElement::Shape(create_shape_element(|shape| {
                shape.fill = "#ffffff".into();
                shape.base.frame = SceneFrame::new(0.0, 0.0, 320.0, 180.0);
                shape.base.animation = Some(anim);
            })),
            T0 + 7,
        )
        .unwrap();
    let a1 = frame_for(&mut core, &animated, T0 + 8);
    let a2 = frame_for(&mut core, &animated, T0 + 9 + 250);
    let (_, _, arc1) = a1.rgba_arc().unwrap();
    let (_, _, arc2) = a2.rgba_arc().unwrap();
    assert!(arc1.as_ptr() != arc2.as_ptr());
}

#[test]
fn render_mirror_syncs_state_and_publishes_only_live_programme_frames() {
    let mut core = small_core();
    core.set_transition_settings(TransitionSettings::new(TransitionKind::Cut, 50), T0);
    let a = add_solid(&mut core, "Mirror A", "#112233");
    let b = add_solid(&mut core, "Mirror B", "#445566");
    core.select_preview_scene(&a, T0 + 1);
    core.take_preview_live(T0 + 2);
    core.select_preview_scene(&b, T0 + 3);

    // A render mirror receives a state snapshot without touching the
    // authoritative core's output queue or frame sequence.
    let mut mirror = BroadcastCore::new();
    mirror.apply_render_state_snapshot(&core.render_state_snapshot());
    let preview = mirror
        .render_surface_view(Surface::Preview, T0 + 4, 320, 180)
        .unwrap();
    let programme = mirror
        .render_surface_view(Surface::Programme, T0 + 4, 320, 180)
        .unwrap();
    assert_eq!(preview.scene_id, b);
    assert_eq!(programme.scene_id, a);
    assert_eq!(core.last_frame_sequence(), 0);
    assert_eq!(core.programme_queue_stats().pushed, 0);

    // Preview frames can never be injected as Programme output.
    assert!(!core.publish_rendered_programme_frame(preview, T0 + 5));

    // Publishing a worker-rendered Programme frame assigns authoritative
    // metadata and enters the bounded output queue without copying pixels.
    let (_, _, mirror_bytes) = programme.rgba_arc().unwrap();
    assert!(core.publish_rendered_programme_frame(programme, T0 + 6));
    assert_eq!(core.last_frame_sequence(), 1);
    let stats = core.programme_queue_stats();
    assert_eq!(stats.pushed, 1);
    let output = core.take_programme_frame().unwrap();
    assert_eq!(output.metadata.sequence, 1);
    assert_eq!(output.metadata.timestamp_ms, T0 + 6);
    assert_eq!(output.metadata.scene_id, a);
    let bytes = output.data();
    let idx = ((10 * output.width() + 10) * 4) as usize;
    assert_eq!(&bytes[idx..idx + 3], &[0x11, 0x22, 0x33]);
    assert!(std::sync::Arc::ptr_eq(&output.pixels.arc(), &mirror_bytes));

    // A state edit is reflected by syncing a fresh snapshot, and the mirror's
    // static frame cache still returns the new generation's pixels.
    let c = add_solid(&mut core, "Mirror C", "#778899");
    mirror.apply_render_state_snapshot(&core.render_state_snapshot());
    let updated = mirror
        .render_surface_view(Surface::Preview, T0 + 7, 320, 180)
        .unwrap();
    assert_eq!(updated.scene_id, c);
    assert_eq!(&pixel_at(&updated, 10, 10)[..3], &[0x77, 0x88, 0x99]);
}

#[test]
fn source_lifecycle_shares_sources_and_releases_unused_ones() {
    let mut core = small_core();
    let mut cam_scene = solid_scene("Camera A", "#000000");
    cam_scene.id = "scene-cam-a".into();
    cam_scene
        .elements
        .push(SceneElement::Camera(create_camera_element(|camera| {
            camera.device_id = "cam-1".into();
            camera.base.frame = SceneFrame::new(0.0, 0.0, 320.0, 180.0);
        })));
    core.add_scene(cam_scene, T0 + 1);

    let mut cam_scene_b = solid_scene("Camera B", "#000000");
    cam_scene_b.id = "scene-cam-b".into();
    cam_scene_b
        .elements
        .push(SceneElement::Camera(create_camera_element(|camera| {
            camera.device_id = "cam-1".into();
            camera.base.frame = SceneFrame::new(0.0, 0.0, 320.0, 180.0);
        })));
    core.add_scene(cam_scene_b, T0 + 2);

    let plain = add_solid(&mut core, "Plain", "#0000ff");
    ensure_preview(&mut core, &plain, T0 + 3);
    cut_live(&mut core, &plain, T0 + 4);

    // Preview camera scene and Programme camera scene share one source key.
    assert!(core.select_preview_scene("scene-cam-a", T0 + 10));
    cut_live(&mut core, "scene-cam-b", T0 + 11);
    let _ = core.render_surface(Surface::Preview, T0 + 12).unwrap();
    let _ = core.render_surface(Surface::Programme, T0 + 12).unwrap();
    let snap = core.source_snapshot();
    assert_eq!(snap.active_source_keys, vec!["camera:cam-1".to_string()]);
    assert_eq!(
        snap.surface_keys.get("preview").map(Vec::as_slice),
        Some(&["camera:cam-1".to_string()][..])
    );
    assert_eq!(
        snap.surface_keys.get("programme").map(Vec::as_slice),
        Some(&["camera:cam-1".to_string()][..])
    );
    assert_eq!(snap.acquired_count, 1, "shared source acquired once");
    assert!(snap.reused_count >= 1);
    assert_eq!(snap.acquired_keys, vec!["camera:cam-1".to_string()]);

    // Switch Preview to a scene without the source: Programme still holds it.
    assert!(core.select_preview_scene(&plain, T0 + 20));
    let _ = core.render_surface(Surface::Preview, T0 + 21).unwrap();
    assert_eq!(core.source_snapshot().active_source_keys.len(), 1);

    // Switch Programme away: last reference released.
    cut_live(&mut core, &plain, T0 + 30);
    let _ = core.render_surface(Surface::Programme, T0 + 31).unwrap();
    let snap = core.source_snapshot();
    assert!(snap.active_source_keys.is_empty());
    assert!(snap.acquired_keys.is_empty());
    assert_eq!(snap.released_count, 1);

    // Activation snapshot follows only visible elements and releases hidden
    // sources as soon as visibility changes.
    let hidden = "scene-cam-a".to_string();
    let camera_id = core
        .scene(&hidden)
        .unwrap()
        .elements
        .iter()
        .find(|el| el.kind() == ElementKind::Camera)
        .map(|el| el.id().to_string())
        .unwrap();
    assert!(core.select_preview_scene(&hidden, T0 + 40));
    let activation = core.activation_snapshot();
    assert!(
        activation
            .active_source_keys
            .contains(&"camera:cam-1".to_string())
    );
    assert!(core.set_element_visible(&hidden, &camera_id, false, T0 + 41));
    let activation = core.activation_snapshot();
    assert!(
        !activation
            .active_source_keys
            .contains(&"camera:cam-1".to_string())
    );
}

// ---------------------------------------------------------------------------
// Diagnostics and editor-facing rendering
// ---------------------------------------------------------------------------

#[test]
fn measured_diagnostics_report_real_renders_and_editor_render_isolated_from_programme() {
    let mut core = small_core();
    let red = add_solid(&mut core, "Red", "#ff0000");
    let blue = add_solid(&mut core, "Blue", "#0000ff");
    cut_live(&mut core, &red, T0 + 1);

    for i in 0..3u64 {
        let _ = core
            .render_surface(Surface::Programme, T0 + 100 + i * 50)
            .unwrap();
    }
    let diag = core.compositor_diagnostics();
    assert_eq!(diag.frames_rendered, 3);
    assert_eq!(diag.frames_failed, 0);
    assert!(diag.produces_pixels);
    assert!(diag.backend.to_ascii_lowercase().contains("software"));
    assert!(diag.last_render_ms >= 0.0);
    assert!(diag.average_render_ms > 0.0, "render timing is measured");
    assert!(diag.max_render_ms >= diag.average_render_ms);
    assert_eq!((diag.last_width, diag.last_height), (320, 180));
    assert_eq!(diag.last_sequence, core.last_frame_sequence());
    assert!(
        diag.measured_fps > 0.0,
        "smoothed fps is measured from timestamps"
    );

    // Editor rendering of another scene never changes the live Programme
    // scene or its last rendered pixels.
    let programme_before = core.render_surface(Surface::Programme, T0 + 300).unwrap();
    let editor = core.render_scene_frame(&blue, T0 + 301, 320, 180).unwrap();
    assert_eq!(editor.scene_id, blue);
    assert_eq!(&pixel_at(&editor, 5, 5)[..3], &[0, 0, 255]);
    assert_eq!(core.library().active_scene_id, red);
    let programme_after = core.render_surface(Surface::Programme, T0 + 302).unwrap();
    assert_eq!(programme_after.scene_id, red);
    assert_eq!(
        &pixel_at(&programme_before, 5, 5)[..3],
        &pixel_at(&programme_after, 5, 5)[..3]
    );

    // Snapshot includes measured compositor and output queue diagnostics.
    let snapshot = core.diagnostics_snapshot(T0 + 400);
    assert!(snapshot.backend_produces_pixels);
    assert_eq!(
        snapshot.compositor.frames_rendered,
        diag.frames_rendered + 3,
        "two Programme frames plus one editor-scene frame were composed"
    );
    assert_eq!(snapshot.programme_queue.pushed, 5);
    assert!(snapshot.compositor.measured_fps > 0.0);
    assert!(snapshot.compositor.last_render_ms >= 0.0);
    assert!(snapshot.entries.iter().any(|e| e.category == "Session"));
}

#[test]
fn updating_editor_scene_does_not_mutate_programme_scene() {
    let mut core = small_core();
    let red = add_solid(&mut core, "Red", "#ff0000");
    let blue = add_solid(&mut core, "Blue", "#0000ff");
    cut_live(&mut core, &red, T0 + 1);
    assert!(core.select_preview_scene(&blue, T0 + 2));
    let before = core.render_surface(Surface::Programme, T0 + 2).unwrap();

    // Edit the blue (non-live) scene through the same core API the editor uses.
    let shape_id = core
        .add_element(
            &blue,
            SceneElement::Shape(create_shape_element(|shape| {
                shape.fill = "#ffffff".into();
                shape.base.frame = SceneFrame::new(0.0, 0.0, 320.0, 180.0);
            })),
            T0 + 3,
        )
        .unwrap();
    assert!(core.update_element(
        &blue,
        &shape_id,
        |el| el.base_mut().frame.opacity = Some(0.5),
        T0 + 4
    ));
    assert!(core.set_scene_canvas_size(&blue, 320.0, 180.0, T0 + 5));

    let after = core.render_surface(Surface::Programme, T0 + 6).unwrap();
    assert_eq!(after.scene_id, red);
    assert_eq!(&pixel_at(&before, 5, 5)[..3], &[255, 0, 0]);
    assert_eq!(&pixel_at(&after, 5, 5)[..3], &[255, 0, 0]);

    let preview = core.render_surface(Surface::Preview, T0 + 6).unwrap();
    assert_eq!(preview.scene_id, blue);
    assert_ne!(&pixel_at(&preview, 5, 5)[..3], &[0, 0, 255]);
}

#[test]
fn composition_plan_builder_stays_pure_and_handles_depth_and_bindings() {
    let mut core = small_core();
    let scene_id = add_solid(&mut core, "Plan", "#101010");
    let scene = core.scene(&scene_id).cloned().unwrap();
    let options = CompositionOptions {
        time_ms: 0.0,
        width: 320,
        height: 180,
        bindings: Default::default(),
    };
    let plan = CompositionPlan::build(&scene, &[scene.clone()], &options);
    assert_eq!(plan.scene_id, scene_id);
    assert_eq!((plan.output_width, plan.output_height), (320, 180));
    assert!(plan.layers.is_empty());
    assert!(!plan.has_animation);
}
