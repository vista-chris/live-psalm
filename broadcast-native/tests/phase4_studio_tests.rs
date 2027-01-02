//! Phase 4 unified Programme coordinator tests: Studio vs Scene source,
//! Studio preview/programme independence, transitions, black/clear and mirror
//! snapshot propagation.

use broadcast_core::studio::{ProgrammeSource, StudioOutputState, StudioSurface};
use broadcast_core::{BroadcastCore, Surface};
use content::{Background, Color, PresentationSlide, Transition, TransitionKind, builtin_themes};

fn studio_surface(
    slide_id: &str,
    title: &str,
    background: Color,
    transition: Transition,
) -> StudioSurface {
    let theme = builtin_themes()[0].clone();
    let mut slide = PresentationSlide::new(title);
    slide.id = slide_id.to_owned();
    slide.background = Background::Solid { color: background };
    slide.transition = transition.clone();
    StudioSurface {
        presentation_id: "pres-test".to_owned(),
        presentation_title: "Studio Test".to_owned(),
        slide_id: slide_id.to_owned(),
        slide_name: title.to_owned(),
        slide_index: 0,
        slide_count: 2,
        slide,
        theme,
        item_background: None,
        global_background: None,
        show_logo: false,
        logo: None,
        black: false,
        cleared: false,
    }
}

fn centre_pixel(frame: &broadcast_core::ComposedFrame) -> [u8; 4] {
    let (width, height, bytes) = frame.rgba().expect("rgba");
    let index = ((height as usize / 2) * width as usize + width as usize / 2) * 4;
    [bytes[index], bytes[index + 1], bytes[index + 2], bytes[index + 3]]
}

#[test]
fn unified_programme_renders_studio_when_selected_and_scene_when_switched() {
    let mut core = BroadcastCore::new();
    assert_eq!(core.programme_source(), ProgrammeSource::Scene);
    let red = studio_surface(
        "slide-red",
        "Red",
        Color::rgb(200, 20, 30),
        Transition::default(),
    );
    let blue = studio_surface(
        "slide-blue",
        "Blue",
        Color::rgb(20, 40, 200),
        Transition::default(),
    );
    let changed = core.set_studio_output_state(
        StudioOutputState {
            preview: Some(blue.clone()),
            programme: Some(red.clone()),
            transition_override: None,
        },
        1_000,
    );
    assert!(changed);
    assert!(core.set_programme_source(ProgrammeSource::Studio));

    let preview = core
        .render_surface_view(Surface::Preview, 1_000, 320, 180)
        .expect("preview");
    let programme = core
        .render_surface_view(Surface::Programme, 1_000, 320, 180)
        .expect("programme");
    assert_eq!(centre_pixel(&preview)[..3], [20, 40, 200]);
    assert_eq!(centre_pixel(&programme)[..3], [200, 20, 30]);
    assert!(programme.scene_id.contains("studio:pres-test:slide-red"));

    // Publishing a Studio programme frame feeds the authoritative bounded
    // output queue with Studio metadata.
    let published = core
        .render_surface_sized(Surface::Programme, 1_000, 320, 180)
        .expect("publish studio");
    assert_eq!(centre_pixel(&published)[..3], [200, 20, 30]);
    let stats = core.programme_queue_stats();
    assert!(stats.pushed > 0);
    assert_eq!(core.latest_programme_frame().expect("latest").metadata.scene_id, "studio:pres-test:slide-red");

    // Snapshot mirror receives the coordinator state and renders identically.
    let snapshot = core.render_state_snapshot();
    let mut mirror = BroadcastCore::new();
    mirror.apply_render_state_snapshot(&snapshot);
    assert_eq!(mirror.programme_source(), ProgrammeSource::Studio);
    let mirrored = mirror
        .render_surface_view(Surface::Programme, 1_000, 320, 180)
        .expect("mirror");
    assert_eq!(centre_pixel(&mirrored)[..3], [200, 20, 30]);

    // Switching back to Scene immediately restores scene compositor output.
    assert!(core.set_programme_source(ProgrammeSource::Scene));
    let scene = core
        .render_surface_view(Surface::Programme, 1_000, 320, 180)
        .expect("scene");
    assert!(!scene.scene_id.starts_with("studio:"));
}

#[test]
fn studio_transition_black_clear_and_studio_preview_independence() {
    let mut core = BroadcastCore::new();
    core.set_programme_source(ProgrammeSource::Studio);
    let red = studio_surface(
        "slide-red",
        "Red",
        Color::rgb(200, 20, 30),
        Transition::default(),
    );
    core.set_studio_output_state(
        StudioOutputState {
            preview: Some(red.clone()),
            programme: Some(red.clone()),
            transition_override: None,
        },
        1_000,
    );
    // Change programme to green with a fade transition.
    let green = studio_surface(
        "slide-green",
        "Green",
        Color::rgb(20, 200, 40),
        Transition {
            kind: TransitionKind::Fade,
            duration_ms: 400,
        },
    );
    core.set_studio_output_state(
        StudioOutputState {
            preview: Some(red.clone()),
            programme: Some(green.clone()),
            transition_override: None,
        },
        2_000,
    );
    let transition = core.studio_transition().expect("transition started").clone();
    assert_eq!(transition.from.slide_id, "slide-red");
    let middle = core
        .render_surface_view(Surface::Programme, 2_200, 320, 180)
        .expect("mid transition");
    let pixel = centre_pixel(&middle);
    assert!(pixel[0] > 40 && pixel[0] < 180, "red mix: {pixel:?}");
    assert!(pixel[1] > 40 && pixel[1] < 180, "green mix: {pixel:?}");
    let finished = core
        .render_surface_view(Surface::Programme, 2_500, 320, 180)
        .expect("after transition");
    assert_eq!(centre_pixel(&finished)[..3], [20, 200, 40]);

    // Studio Preview stays on the red slide while Programme is green.
    let preview = core
        .render_surface_view(Surface::Preview, 2_500, 320, 180)
        .expect("preview");
    assert_eq!(centre_pixel(&preview)[..3], [200, 20, 30]);

    // Black and cleared states are honoured on the Programme surface.
    let mut black = green.clone();
    black.black = true;
    core.set_studio_output_state(
        StudioOutputState {
            preview: Some(red.clone()),
            programme: Some(black),
            transition_override: None,
        },
        3_000,
    );
    let black_frame = core
        .render_surface_view(Surface::Programme, 3_000, 320, 180)
        .expect("black");
    assert_eq!(centre_pixel(&black_frame)[..3], [0, 0, 0]);
    let mut cleared = green.clone();
    cleared.cleared = true;
    let clear_changed = core.set_studio_output_state(
        StudioOutputState {
            preview: Some(red),
            programme: Some(cleared),
            transition_override: None,
        },
        3_100,
    );
    assert!(clear_changed);
    let clear_frame = core
        .render_surface_view(Surface::Programme, 3_100, 320, 180)
        .expect("clear");
    assert_eq!(centre_pixel(&clear_frame)[3], 0);
}
