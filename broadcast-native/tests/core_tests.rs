//! Behavioural tests for the GPUI-independent broadcast core.
//!
//! These cover every behaviour listed in the Phase 1 brief without launching
//! a window: scene model compatibility, library operations, ordering,
//! visibility, nested traversal/cycle protection, Preview/Programme
//! independence, taking live, transitions, compositor data flow, audio,
//! configuration, session/output/recording state, diagnostics and mock
//! adapters.

use std::sync::{Arc, Mutex};

use broadcast_core::activation::SceneActivationGraph;
use broadcast_core::audio::{
    AudioChannelKind, AudioConfig, AudioGraphSource, AudioSourceSetting, MAX_AUDIO_DELAY_MS,
    MAX_AUDIO_GAIN, ResolvedAudioInput,
};
use broadcast_core::broadcast::{BroadcastCore, BroadcastError, CoreEvent, SessionPhase, Surface};
use broadcast_core::compositor::{
    CompositionOptions, CompositionPlan, CompositorBackend, CompositorError, FrameData,
    LayerContent, PlanOnlyBackend, RenderRequest, SlideBindings, SurfaceKind,
};
use broadcast_core::config::{
    Destination, DestinationPlatform, EncoderKind, EncoderPreset, OutputSettings, RecordingFormat,
    StreamProtocol,
};
use broadcast_core::library::SceneLibrary;
use broadcast_core::mock::{MOCK_ADAPTERS_NOTE, MockDeviceCatalog, MockTransport};
use broadcast_core::output::{DestinationStatus, OutputManager, RecordingStatus};
use broadcast_core::scene::model::*;
use broadcast_core::transition::TransitionController;

const T0: u64 = 1_700_000_000_000;

fn camera_scene(name: &str, device: &str) -> SceneDocument {
    let mut scene = create_scene(name);
    scene
        .elements
        .push(SceneElement::Camera(create_camera_element(|camera| {
            camera.base.name = "Camera".into();
            camera.device_id = device.into();
            camera.base.frame = SceneFrame::new(0.0, 0.0, SCENE_WIDTH, SCENE_HEIGHT);
        })));
    scene
}

fn sample_text_scene(name: &str, content: &str) -> SceneDocument {
    let mut scene = create_scene(name);
    scene
        .elements
        .push(SceneElement::Text(create_text_element(|text| {
            text.base.name = "Slide text".into();
            text.binding = Some(TextBinding::SlideContent);
            text.content = content.into();
            text.font_size = 92.0;
            text.base.frame = SceneFrame::new(160.0, 260.0, 1600.0, 520.0);
            text.base.z_index = 2;
        })));
    scene
}

fn add_text(scene: &mut SceneDocument, id: &str, name: &str, content: &str, z: i32) -> String {
    let mut text = create_text_element(|text| {
        text.base.name = name.into();
        text.content = content.into();
        text.base.z_index = z;
    });
    text.base.id = id.into();
    scene.elements.push(SceneElement::Text(text));
    id.into()
}

// ---------------------------------------------------------------------------
// Scene models: compatibility, all element types, creation & updates
// ---------------------------------------------------------------------------

#[test]
fn legacy_v1_scene_json_deserializes_normalises_and_roundtrips() {
    let parsed: SceneDocument =
        serde_json::from_str(legacy_scene_json()).expect("legacy scene JSON should parse");
    assert_eq!(parsed.version, 1);
    assert_eq!(parsed.id, "scene-legacy");
    assert_eq!(parsed.canvas.width, 1920.0);
    assert_eq!(parsed.canvas.background.kind, BackgroundKind::Gradient);
    assert_eq!(parsed.canvas.background.from.as_deref(), Some("#111827"));
    assert_eq!(parsed.canvas.background.angle, Some(160.0));
    assert_eq!(parsed.elements.len(), 4);
    assert_eq!(parsed.elements[0].kind(), ElementKind::Text);
    assert_eq!(parsed.elements[1].kind(), ElementKind::Camera);
    assert_eq!(parsed.elements[2].kind(), ElementKind::Media);
    assert_eq!(parsed.elements[3].kind(), ElementKind::VideoDevice);
    match &parsed.elements[0] {
        SceneElement::Text(text) => {
            assert_eq!(text.binding, Some(TextBinding::SlideContent));
            assert_eq!(text.font_size, 88.0);
            assert_eq!(text.base.frame.x, 200.0);
        }
        other => panic!("expected text, got {:?}", other.kind()),
    }
    match &parsed.elements[2] {
        SceneElement::Media(media) => {
            assert!(media.audio_enabled);
            assert_eq!(media.volume, 1.8);
            assert!(media.loop_playback);
        }
        other => panic!("expected media, got {:?}", other.kind()),
    }
    // Scene JSON used "crossfade"; canonical transition is Dissolve.
    assert_eq!(parsed.transition.kind, TransitionKind::Dissolve);
    assert_eq!(parsed.transition.duration_ms, 500);

    let normalized = normalise_scene(parsed.clone());
    assert_eq!(normalized.version, SCENE_VERSION);
    match &normalized.elements[2] {
        SceneElement::Media(media) => assert_eq!(media.volume, 1.0, "media volume clamps to 0..1"),
        _ => unreachable!(),
    }
    match &normalized.elements[3] {
        // v1 video devices stored "cover"; v2 migrates them to "contain".
        SceneElement::VideoDevice(video) => assert_eq!(video.fit, Fit::Contain),
        _ => unreachable!(),
    }
    // A v2 scene is not mutated by the migration pass.
    let v2 = normalise_scene(normalized.clone());
    assert_eq!(v2, normalized);

    // Serialise -> deserialise preserves everything, including element tags.
    let json = serde_json::to_string(&normalized).unwrap();
    let reparsed: SceneDocument = serde_json::from_str(&json).unwrap();
    assert_eq!(reparsed, normalized);
    assert!(json.contains("\"type\":\"videoDevice\""));
    assert!(json.contains("\"zIndex\":4"));
    assert!(json.contains("\"durationMs\":500"));
}

#[test]
fn all_scene_element_types_roundtrip_with_their_fields() {
    let mut scene = create_scene("Everything");
    scene.canvas.background = SceneBackground {
        kind: BackgroundKind::Image,
        color: None,
        from: None,
        to: None,
        angle: None,
        src: Some("asset://background.jpg".into()),
    };
    scene.description = Some("All supported element types".into());
    scene.groups.push(SceneGroup {
        id: "grp-1".into(),
        name: "Lower third".into(),
        animation: Some(ElementAnimation {
            preset: AnimationPreset::SlideUp,
            duration_ms: 900,
            delay_ms: 100,
            loop_: false,
            easing: Some(Easing::EaseOut),
        }),
    });

    let mut text = create_text_element(|t| {
        t.binding = Some(TextBinding::SlideTitle);
        t.font_family = "Inter".into();
        t.font_size = 72.0;
        t.font_weight = "700".into();
        t.italic = Some(true);
        t.color = "#fafafa".into();
        t.align = TextAlign::Left;
        t.vertical_align = Some(VerticalAlign::Bottom);
        t.line_height = 1.1;
        t.letter_spacing = 1.5;
        t.shadow = false;
        t.background_color = Some("#000000".into());
        t.background_opacity = Some(0.5);
        t.padding = 12.0;
        t.radius = 8.0;
        t.uppercase = Some(true);
        t.base.crop = None;
        t.base.animation = Some(ElementAnimation {
            preset: AnimationPreset::FadeIn,
            duration_ms: 500,
            delay_ms: 0,
            loop_: false,
            easing: Some(Easing::Linear),
        });
        t.base.group_id = Some("grp-1".into());
    });
    text.base.id = "el-text".into();
    scene.elements.push(SceneElement::Text(text));

    let mut image = create_image_element(|image| {
        image.src = "asset://logo.png".into();
        image.asset_id = Some("asset-1".into());
        image.fit = Fit::Contain;
        image.radius = 6.0;
        image.base.crop = Some(SceneCrop {
            left: 0.05,
            top: 0.10,
            right: 0.05,
            bottom: 0.0,
        });
        image.base.blur = Some(4.0);
        image.base.flip_vertical = Some(true);
    });
    image.base.id = "el-image".into();
    scene.elements.push(SceneElement::Image(image));

    let mut shape = create_shape_element(|shape| {
        shape.kind = ShapeKind::Circle;
        shape.fill = "#111111".into();
        shape.fill_type = Some(FillType::Linear);
        shape.gradient_from = Some("#111111".into());
        shape.gradient_to = Some("#333333".into());
        shape.gradient_angle = Some(45.0);
        shape.fill_opacity = Some(0.8);
    });
    shape.base.id = "el-shape".into();
    scene.elements.push(SceneElement::Shape(shape));

    let mut camera = create_camera_element(|camera| {
        camera.device_id = "cam-a".into();
        camera.fit = Fit::Cover;
        camera.mirror = true;
        camera.base.frame.opacity = Some(0.9);
        camera.base.frame.rotation = Some(5.0);
    });
    camera.base.id = "el-cam".into();
    scene.elements.push(SceneElement::Camera(camera));

    let mut display = create_capture_element(ElementKind::Display, |capture| {
        capture.source_id = "screen-1".into();
        capture.source_name = Some("Main display".into());
        capture.fit = Fit::Cover;
    });
    display.base_mut().id = "el-display".into();
    scene.elements.push(display);

    let mut window = create_capture_element(ElementKind::Window, |capture| {
        capture.source_id = "win-1".into();
        capture.fit = Fit::Contain;
        capture.radius = 8.0;
    });
    window.base_mut().id = "el-window".into();
    scene.elements.push(window);

    let mut video = create_video_device_element(|video| {
        video.device_id = "usb-1".into();
        video.fit = Fit::Contain;
        video.mirror = false;
    });
    video.base.id = "el-video".into();
    scene.elements.push(SceneElement::VideoDevice(video));

    let mut audio = create_audio_input_element(|audio| {
        audio.device_id = "mic-1".into();
        audio.muted = false;
    });
    audio.base.id = "el-audio".into();
    scene.elements.push(SceneElement::AudioInput(audio));

    let mut media = create_media_element(|media| {
        media.src = "asset://loop.mp4".into();
        media.audio_enabled = true;
        media.volume = 0.7;
        media.loop_playback = true;
    });
    media.base.id = "el-media".into();
    scene.elements.push(SceneElement::Media(media));

    let mut nested = create_scene_source_element(|nested| {
        nested.scene_id = "scene-other".into();
        nested.fit = Fit::Contain;
    });
    nested.base.id = "el-scene".into();
    scene.elements.push(SceneElement::Scene(nested));

    let mut browser = create_browser_element(|browser| {
        browser.url = "https://example.com/overlay".into();
        browser.frame_rate = Some(15.0);
        browser.mirror = Some(true);
    });
    browser.base.id = "el-browser".into();
    scene.elements.push(SceneElement::Browser(browser));

    let mut ndi = create_ndi_element("Stage Camera", |ndi| {
        ndi.mirror = Some(true);
        ndi.frame_rate = Some(30.0);
    });
    ndi.base.id = "el-ndi".into();
    scene.elements.push(SceneElement::Browser(ndi));

    let mut presentation = create_presentation_element(|presentation| {
        presentation.fit = Fit::Contain;
        presentation.show_background = true;
    });
    presentation.base.id = "el-presentation".into();
    scene
        .elements
        .push(SceneElement::Presentation(presentation));

    assert_eq!(scene.elements.len(), 13);
    let json = serde_json::to_string(&scene).unwrap();
    let reparsed: SceneDocument = serde_json::from_str(&json).unwrap();
    assert_eq!(reparsed, scene);

    let kinds: Vec<ElementKind> = reparsed.elements.iter().map(|e| e.kind()).collect();
    assert_eq!(
        kinds,
        vec![
            ElementKind::Text,
            ElementKind::Image,
            ElementKind::Shape,
            ElementKind::Camera,
            ElementKind::Display,
            ElementKind::Window,
            ElementKind::VideoDevice,
            ElementKind::AudioInput,
            ElementKind::Media,
            ElementKind::Scene,
            ElementKind::Browser,
            ElementKind::Browser,
            ElementKind::Presentation,
        ]
    );

    // NDI rides on the browser element as ndi://<encoded name>.
    let ndi_element = &reparsed.elements[11];
    assert_eq!(ndi_element.ndi_source().as_deref(), Some("Stage Camera"));
    assert!(ndi_element.contributes_audio());
    assert!(!reparsed.elements[10].contributes_audio());

    // Shared base fields are preserved.
    let first = &reparsed.elements[0];
    assert_eq!(first.visible(), true);
    assert_eq!(first.locked(), false);
    assert_eq!(first.z_index(), 1);
    assert_eq!(first.base().group_id.as_deref(), Some("grp-1"));
    assert_eq!(
        first.base().animation.as_ref().unwrap().preset,
        AnimationPreset::FadeIn
    );
    let image = &reparsed.elements[1];
    assert_eq!(image.base().blur, Some(4.0));
    assert_eq!(image.base().flip_vertical, Some(true));
    assert_eq!(image.base().crop.as_ref().unwrap().fractions().left, 0.05);
}

#[test]
fn scene_creation_and_library_updates() {
    let mut library = SceneLibrary::fresh();
    assert_eq!(library.scenes.len(), 8);
    let names: Vec<&str> = library.scenes.iter().map(|s| s.name.as_str()).collect();
    assert_eq!(names[0], "Full screen presentation");
    assert_eq!(names[1], "Presentation with lower third");
    assert_eq!(names[2], "Speaker introduction");
    assert_eq!(names[3], "Live camera");
    assert_eq!(names[4], "Scripture display");
    assert_eq!(names[5], "Worship lyrics");
    assert_eq!(names[6], "Announcement");
    assert_eq!(names[7], "Countdown");
    assert_eq!(library.active_scene_id, library.scenes[0].id);
    assert_eq!(library.preview_scene_id, library.scenes[0].id);
    // Fresh preset scenes have unique ids.
    let mut ids: Vec<&str> = library.scenes.iter().map(|s| s.id.as_str()).collect();
    ids.sort();
    ids.dedup();
    assert_eq!(ids.len(), 8);

    let active_before = library.active_scene_id.clone();
    let new_id = library.create_scene("Sunday AM");
    assert_eq!(
        library.preview_scene_id, new_id,
        "new scenes are queued in preview"
    );
    assert_eq!(
        library.active_scene_id, active_before,
        "creating a scene never changes programme"
    );
    assert_eq!(library.scene(&new_id).unwrap().name, "Sunday AM");
    assert_eq!(library.scene(&new_id).unwrap().canvas.width, 1920.0);
    assert_eq!(library.scene(&new_id).unwrap().canvas.height, 1080.0);

    // Duplicate names get a numeric suffix.
    let second_id = library.create_scene("Sunday AM");
    assert_eq!(library.scene(&second_id).unwrap().name, "Sunday AM 2");

    // Rename trims whitespace and ignores blank names.
    assert!(library.rename_scene(&new_id, "  Sunday Service  "));
    assert_eq!(library.scene(&new_id).unwrap().name, "Sunday Service");
    assert!(!library.rename_scene(&new_id, "   "));
    assert_eq!(library.scene(&new_id).unwrap().name, "Sunday Service");
    assert!(!library.rename_scene("missing", "Nope"));

    // Update fn runs and bumps updatedAt.
    let mut updated = false;
    assert!(library.update_scene(&new_id, |scene| {
        scene.description = Some("Updated".into());
        updated = true;
    }));
    assert!(updated);
    assert_eq!(
        library.scene(&new_id).unwrap().description.as_deref(),
        Some("Updated")
    );

    // Duplicate inserts below the source and re-keys elements and groups.
    let source = library.scene(&new_id).unwrap().clone();
    let mut source_with_group = source.clone();
    source_with_group.groups.push(SceneGroup {
        id: "g-old".into(),
        name: "Group".into(),
        animation: None,
    });
    let text = create_text_element(|t| {
        t.base.id = "t-old".into();
        t.base.group_id = Some("g-old".into());
    });
    source_with_group.elements.push(SceneElement::Text(text));
    let source_idx = library.scene_index(&new_id).unwrap();
    library.scenes[source_idx] = source_with_group;
    let copy_id = library
        .duplicate_scene(&new_id)
        .expect("duplicate should succeed");
    assert_eq!(library.scene_index(&copy_id), Some(source_idx + 1));
    assert_eq!(library.scene(&copy_id).unwrap().name, "Sunday Service copy");
    let copy = library.scene(&copy_id).unwrap();
    assert_eq!(copy.elements.len(), 1);
    let copy_el = &copy.elements[0];
    assert_ne!(copy_el.id(), "t-old");
    let copy_group_id = copy_el.base().group_id.clone().unwrap();
    assert_ne!(copy_group_id, "g-old");
    assert_eq!(
        copy.groups[0].id, copy_group_id,
        "group references are re-keyed with the copy"
    );
    assert_ne!(copy.id, new_id);
    assert_eq!(library.preview_scene_id, copy_id);
    assert_eq!(library.active_scene_id, active_before);

    // Element add/update/remove through the library.
    let mut scene = library.scene(&new_id).unwrap().clone();
    scene.elements.clear();
    library.update_scene(&new_id, |s| s.elements = scene.elements.clone());
    let element_id = library
        .add_element(&new_id, SceneElement::Text(create_text_element(|_| {})))
        .unwrap();
    assert_eq!(library.scene(&new_id).unwrap().elements.len(), 1);
    assert!(library.update_element(&new_id, &element_id, |el| {
        el.base_mut().frame.x = 50.0;
        el.base_mut().visible = false;
    }));
    assert_eq!(library.scene(&new_id).unwrap().elements[0].frame().x, 50.0);
    assert!(!library.scene(&new_id).unwrap().elements[0].visible());
    assert!(library.remove_element(&new_id, &element_id));
    assert!(library.scene(&new_id).unwrap().elements.is_empty());

    // Move scene order.
    let first_id = library.scenes[0].id.clone();
    assert!(library.move_scene(&first_id, false));
    assert_eq!(library.scenes[1].id, first_id);
    assert!(!library.move_scene(&first_id, true) == false || library.scenes[0].id == first_id);
}

#[test]
fn library_selection_delete_rules_and_json_repair() {
    let mut library = SceneLibrary::fresh();
    let a = library.scenes[0].id.clone();
    let b = library.scenes[1].id.clone();
    let c = library.scenes[2].id.clone();

    assert!(library.set_preview_scene(&b));
    assert_eq!(library.preview_scene_id, b);
    assert_eq!(
        library.active_scene_id, a,
        "preview selection never changes active"
    );
    assert!(!library.set_preview_scene("does-not-exist"));
    assert!(
        !library.set_preview_scene(&b),
        "re-selecting the same scene is a no-op"
    );

    // Delete preview scene -> preview falls back to first; active untouched.
    assert!(library.delete_scene(&b));
    assert_eq!(library.preview_scene_id, a);
    assert_eq!(library.active_scene_id, a);

    // Delete active scene -> active falls back to first remaining scene.
    assert!(library.set_active_scene(&c));
    assert_eq!(library.active_scene_id, c);
    assert!(library.delete_scene(&c));
    assert_eq!(library.active_scene_id, library.scenes[0].id);

    // Deleting the last remaining scene is refused.
    while library.scenes.len() > 1 {
        let id = library.scenes.last().unwrap().id.clone();
        assert!(library.delete_scene(&id));
    }
    assert!(!library.delete_scene(&library.scenes[0].id.clone()));
    assert_eq!(library.scenes.len(), 1);

    // JSON round-trip and tolerant loading (same repair rules as loadLibrary).
    let mut original = SceneLibrary::fresh();
    original.set_preview_scene(&original.scenes[2].id.clone());
    let json = original.to_json();
    let loaded = SceneLibrary::from_json(&json);
    assert_eq!(loaded, original);

    let mut raw: serde_json::Value = serde_json::from_str(&json).unwrap();
    raw["activeSceneId"] = serde_json::json!("missing");
    raw["previewSceneId"] = serde_json::json!(12345);
    let repaired = SceneLibrary::from_json(&raw.to_string());
    assert_eq!(repaired.active_scene_id, repaired.scenes[0].id);
    assert_eq!(repaired.preview_scene_id, repaired.active_scene_id);

    assert_eq!(SceneLibrary::from_json("not json").scenes.len(), 8);
    assert_eq!(SceneLibrary::from_json("{}").scenes.len(), 8);
    assert_eq!(SceneLibrary::from_json("{\"scenes\":[]}").scenes.len(), 8);

    // Missing fields and v1 scenes are normalised on import.
    let mut v1: serde_json::Value = serde_json::from_str(legacy_scene_json()).unwrap();
    v1["id"] = serde_json::json!("imported-legacy");
    let library = SceneLibrary::from_scenes(vec![
        serde_json::from_value(v1.clone()).unwrap(),
        create_scene("Second"),
    ]);
    assert_eq!(library.scenes[0].version, SCENE_VERSION);
    assert_eq!(library.active_scene_id, "imported-legacy");
    assert_eq!(library.preview_scene_id, "imported-legacy");
}

// ---------------------------------------------------------------------------
// Ordering, visibility, activation & nested traversal
// ---------------------------------------------------------------------------

#[test]
fn element_ordering_and_layer_list_are_deterministic() {
    let mut scene = create_scene("Ordering");
    add_text(&mut scene, "el-low", "Low", "low", 1);
    add_text(&mut scene, "el-high", "High", "high", 10);
    add_text(&mut scene, "el-mid-a", "Mid A", "mid a", 5);
    add_text(&mut scene, "el-mid-b", "Mid B", "mid b", 5);
    // Paint order: zIndex ascending, ties keep document order.
    let paint: Vec<&str> = SceneLibrary::layers_paint_order(&scene)
        .iter()
        .map(|e| e.id())
        .collect();
    assert_eq!(paint, vec!["el-low", "el-mid-a", "el-mid-b", "el-high"]);
    // Editor list: top first, ties keep document order.
    let top: Vec<&str> = SceneLibrary::layers_top_first(&scene)
        .iter()
        .map(|e| e.id())
        .collect();
    assert_eq!(top, vec!["el-high", "el-mid-a", "el-mid-b", "el-low"]);

    // Plan follows paint order and evaluates visibility.
    let plan = CompositionPlan::build(&scene, &[], &CompositionOptions::default());
    let ids: Vec<&str> = plan.layers.iter().map(|l| l.element_id.as_str()).collect();
    assert_eq!(ids, vec!["el-low", "el-mid-a", "el-mid-b", "el-high"]);

    let mut library = SceneLibrary::fresh();
    let scene_id = library.add_scene(scene);
    // Reorder normalises zIndex to 0..n-1 in paint order.
    assert!(library.reorder_element(&scene_id, "el-low", true));
    let scene = library.scene(&scene_id).unwrap();
    let paint: Vec<(&str, i32)> = SceneLibrary::layers_paint_order(scene)
        .iter()
        .map(|e| (e.id(), e.z_index()))
        .collect();
    assert_eq!(
        paint,
        vec![
            ("el-mid-a", 0),
            ("el-low", 1),
            ("el-mid-b", 2),
            ("el-high", 3)
        ]
    );
    assert!(library.reorder_element(&scene_id, "el-high", false));
    let scene = library.scene(&scene_id).unwrap();
    let paint: Vec<&str> = SceneLibrary::layers_paint_order(scene)
        .iter()
        .map(|e| e.id())
        .collect();
    assert_eq!(paint, vec!["el-mid-a", "el-low", "el-high", "el-mid-b"]);
    assert!(
        !library.reorder_element(&scene_id, "el-mid-a", false),
        "bottom layer can't move back"
    );
    assert!(
        !library.reorder_element(&scene_id, "el-mid-b", true),
        "top layer can't move forward"
    );
    // Add element is placed on top by default.
    let new_id = library
        .add_element(&scene_id, SceneElement::Text(create_text_element(|_| {})))
        .unwrap();
    let scene = library.scene(&scene_id).unwrap();
    let new_el = scene.elements.iter().find(|e| e.id() == new_id).unwrap();
    assert_eq!(new_el.z_index(), 4);
}

#[test]
fn hidden_elements_are_excluded_from_plans_and_activation_releases_sources() {
    let mut scene = create_scene("Visibility");
    scene
        .elements
        .push(SceneElement::Camera(create_camera_element(|c| {
            c.base.id = "cam-visible".into();
            c.base.z_index = 0;
            c.device_id = "cam-1".into();
        })));
    scene
        .elements
        .push(SceneElement::Camera(create_camera_element(|c| {
            c.base.id = "cam-hidden".into();
            c.base.visible = false;
            c.device_id = "cam-2".into();
        })));
    scene
        .elements
        .push(SceneElement::VideoDevice(create_video_device_element(
            |v| {
                v.base.id = "video-visible".into();
                v.base.z_index = 1;
                v.device_id = "usb-1".into();
            },
        )));
    scene
        .elements
        .push(SceneElement::Media(create_media_element(|m| {
            m.base.id = "media-visible".into();
            m.base.z_index = 2;
            m.src = "asset://a.mp4".into();
            m.audio_enabled = true;
        })));
    scene
        .elements
        .push(SceneElement::Browser(create_browser_element(|b| {
            b.base.id = "browser-visible".into();
            b.url = "https://example.com/lower".into();
            b.base.visible = false;
        })));
    scene
        .elements
        .push(create_capture_element(ElementKind::Display, |d| {
            d.base.id = "display-visible".into();
            d.base.z_index = 3;
            d.source_id = "screen-1".into();
        }));

    let plan = CompositionPlan::build(&scene, &[], &CompositionOptions::default());
    let layer_ids: Vec<&str> = plan.layers.iter().map(|l| l.element_id.as_str()).collect();
    assert_eq!(
        layer_ids,
        vec![
            "cam-visible",
            "video-visible",
            "media-visible",
            "display-visible"
        ]
    );
    assert!(!layer_ids.contains(&"cam-hidden"));
    assert!(!layer_ids.contains(&"browser-visible"));
    assert_eq!(
        plan.source_keys,
        vec![
            "camera:cam-1".to_string(),
            "desktop:screen-1".to_string(),
            "media:media-visible".to_string(),
            "video:usb-1".to_string(),
        ]
    );

    let mut graph = SceneActivationGraph::new();
    graph.update_surface("preview", scene.clone(), &[scene.clone()]);
    let snapshot = graph.snapshot().clone();
    assert_eq!(snapshot.active_scene_ids, vec![scene.id.clone()]);
    assert_eq!(
        snapshot.active_source_keys,
        vec![
            "camera:cam-1".to_string(),
            "desktop:screen-1".to_string(),
            "media:media-visible".to_string(),
            "video:usb-1".to_string(),
        ]
    );
    assert_eq!(
        graph.surface_elements("preview"),
        &[
            "cam-visible".to_string(),
            "video-visible".to_string(),
            "media-visible".to_string(),
            "display-visible".to_string(),
        ]
    );
    assert!(
        snapshot
            .active_source_keys
            .iter()
            .all(|key| !key.contains("cam-2"))
    );
    assert!(
        snapshot
            .active_source_keys
            .iter()
            .all(|key| !key.contains("browser"))
    );

    // Hide the camera and browser sources: keys are released immediately.
    let mut changed = scene.clone();
    for element in &mut changed.elements {
        match element {
            SceneElement::Camera(c) if c.base.id == "cam-visible" => c.base.visible = false,
            SceneElement::Display(d) => d.base.visible = false,
            _ => {}
        }
    }
    let revision_before = snapshot.revision;
    graph.update_surface("preview", changed, &[scene.clone()]);
    let snapshot = graph.snapshot();
    assert!(snapshot.revision > revision_before);
    assert_eq!(
        snapshot.active_source_keys,
        vec!["media:media-visible", "video:usb-1"]
    );
    assert_eq!(
        graph.surface_elements("preview"),
        &["video-visible".to_string(), "media-visible".to_string()]
    );

    // Removal releases the remaining sources and bumps the revision.
    let rev = graph.snapshot().revision;
    graph.remove_surface("preview");
    assert!(graph.snapshot().revision > rev);
    assert!(graph.snapshot().active_source_keys.is_empty());
}

#[test]
fn nested_scene_traversal_depth_limit_and_cycle_protection() {
    // Chain: root -> level1 -> level2 -> level3 -> level4 (depth 4 must be cut).
    let mut level4 = camera_scene("Level 4", "cam-level4");
    level4.id = "s4".into();
    let mut level3 = create_scene("Level 3");
    level3.id = "s3".into();
    level3
        .elements
        .push(SceneElement::Scene(create_scene_source_element(|s| {
            s.scene_id = "s4".into();
        })));
    level3
        .elements
        .push(SceneElement::VideoDevice(create_video_device_element(
            |v| {
                v.device_id = "video-3".into();
            },
        )));
    let mut level2 = create_scene("Level 2");
    level2.id = "s2".into();
    level2
        .elements
        .push(SceneElement::Scene(create_scene_source_element(|s| {
            s.scene_id = "s3".into();
        })));
    let mut level1 = create_scene("Level 1");
    level1.id = "s1".into();
    level1
        .elements
        .push(SceneElement::Scene(create_scene_source_element(|s| {
            s.scene_id = "s2".into();
        })));
    let mut root = create_scene("Root");
    root.id = "root".into();
    root.elements
        .push(SceneElement::Scene(create_scene_source_element(|s| {
            s.scene_id = "s1".into();
        })));
    root.elements
        .push(SceneElement::Camera(create_camera_element(|c| {
            c.device_id = "cam-root".into();
        })));

    let library = vec![
        root.clone(),
        level1.clone(),
        level2.clone(),
        level3.clone(),
        level4.clone(),
    ];

    let mut graph = SceneActivationGraph::new();
    graph.update_surface("programme", root.clone(), &library);
    let snap = graph.snapshot().clone();
    assert_eq!(snap.active_scene_ids, vec!["root", "s1", "s2", "s3"]);
    assert!(
        !snap.active_scene_ids.contains(&"s4".to_string()),
        "depth 4 is beyond the limit"
    );
    assert!(
        snap.active_source_keys
            .contains(&"camera:cam-root".to_string())
    );
    assert!(
        snap.active_source_keys
            .contains(&"video:video-3".to_string())
    );
    assert!(!snap.active_source_keys.iter().any(|k| k.contains("level4")));

    let plan = CompositionPlan::build(&root, &library, &CompositionOptions::default());
    let flat = plan.flattened_layers();
    assert!(flat.iter().any(|l| l.scene_id == "s3"));
    assert!(
        !flat.iter().any(|l| l.scene_id == "s4"),
        "plan stops at depth 3"
    );
    assert!(plan.source_keys.contains(&"camera:cam-root".to_string()));
    assert!(plan.source_keys.contains(&"video:video-3".to_string()));
    // The level-3 scene element cannot expand level 4.
    let depth_cut = flat.iter().any(|layer| match &layer.content {
        LayerContent::Scene {
            depth_cut,
            scene_id,
            ..
        } => *depth_cut && scene_id == "s4",
        _ => false,
    });
    assert!(depth_cut);

    // Hidden nested scene elements are not traversed at all.
    let mut hidden_root = root.clone();
    for element in &mut hidden_root.elements {
        if matches!(element, SceneElement::Scene(_)) {
            element.base_mut().visible = false;
        }
    }
    graph.update_surface("programme", hidden_root, &library);
    let snap = graph.snapshot();
    assert_eq!(snap.active_scene_ids, vec!["root"]);
    assert_eq!(snap.active_source_keys, vec!["camera:cam-root"]);

    // Two-scene cycle: a -> b -> a -> b ... must terminate; both scenes active once.
    let mut a = create_scene("A");
    a.id = "a".into();
    a.elements
        .push(SceneElement::Scene(create_scene_source_element(|s| {
            s.scene_id = "b".into();
        })));
    a.elements
        .push(SceneElement::Camera(create_camera_element(|c| {
            c.device_id = "cam-a".into();
        })));
    let mut b = create_scene("B");
    b.id = "b".into();
    b.elements
        .push(SceneElement::Scene(create_scene_source_element(|s| {
            s.scene_id = "a".into();
        })));
    b.elements
        .push(SceneElement::VideoDevice(create_video_device_element(
            |v| {
                v.device_id = "usb-b".into();
            },
        )));
    let cycle_lib = vec![a.clone(), b.clone()];
    let mut cycle_graph = SceneActivationGraph::new();
    cycle_graph.update_surface("preview", a.clone(), &cycle_lib);
    let snap = cycle_graph.snapshot();
    assert_eq!(snap.active_scene_ids, vec!["a", "b"]);
    assert_eq!(snap.active_source_keys, vec!["camera:cam-a", "video:usb-b"]);

    let cycle_plan = CompositionPlan::build(&a, &cycle_lib, &CompositionOptions::default());
    // Finite tree, bounded by depth 3.
    let flat = cycle_plan.flattened_layers();
    assert!(
        flat.len() < 20,
        "cycle expansion must stay bounded, got {}",
        flat.len()
    );
    let cycle_cuts = flat
        .iter()
        .filter(|layer| {
            matches!(
                &layer.content,
                LayerContent::Scene {
                    cycle_cut: true,
                    ..
                }
            )
        })
        .count();
    assert!(
        cycle_cuts >= 1,
        "cycle back-edge is marked rather than expanded"
    );
    assert!(flat.iter().any(|l| l.scene_id == "a"));
    assert!(flat.iter().any(|l| l.scene_id == "b"));
    assert!(cycle_plan.source_keys.contains(&"camera:cam-a".to_string()));
    assert!(cycle_plan.source_keys.contains(&"video:usb-b".to_string()));

    // Self-reference is also safe.
    let mut self_ref = create_scene("Self");
    self_ref.id = "self".into();
    self_ref
        .elements
        .push(SceneElement::Scene(create_scene_source_element(|s| {
            s.scene_id = "self".into();
        })));
    self_ref
        .elements
        .push(SceneElement::Text(create_text_element(|t| {
            t.content = "Still here".into()
        })));
    cycle_graph.update_surface("preview", self_ref.clone(), &[self_ref.clone()]);
    let snap = cycle_graph.snapshot();
    assert_eq!(snap.active_scene_ids, vec!["self"]);
    let self_plan = CompositionPlan::build(
        &self_ref,
        &[self_ref.clone()],
        &CompositionOptions::default(),
    );
    assert_eq!(self_plan.flattened_layers().len(), 2);
}

// ---------------------------------------------------------------------------
// Compositor plan, text binding, animation and backend flow
// ---------------------------------------------------------------------------

#[test]
fn plan_resolves_text_bindings_animations_and_source_keys() {
    let mut scene = create_scene("Bindings");
    scene.groups.push(SceneGroup {
        id: "g1".into(),
        name: "Entrance".into(),
        animation: Some(ElementAnimation {
            preset: AnimationPreset::SlideInLeft,
            duration_ms: 1000,
            delay_ms: 0,
            loop_: false,
            easing: Some(Easing::Linear),
        }),
    });
    let mut text = create_text_element(|t| {
        t.base.id = "t1".into();
        t.base.name = "Bound text".into();
        t.binding = Some(TextBinding::SlideTitle);
        t.content = "Static fallback".into();
        t.font_size = 80.0;
        t.base.group_id = Some("g1".into());
        t.base.visible = true;
        t.base.crop = Some(SceneCrop {
            left: 0.10,
            top: 0.0,
            right: 0.0,
            bottom: 0.0,
        });
        t.base.blur = Some(2.5);
        t.base.flip_vertical = Some(true);
        t.base.frame.rotation = Some(3.0);
        t.base.frame.opacity = Some(0.8);
    });
    text.binding = Some(TextBinding::SlideTitle);
    scene.elements.push(SceneElement::Text(text));
    let mut fallback = create_text_element(|t| {
        t.base.id = "t2".into();
        t.binding = Some(TextBinding::CountdownText);
        t.content = "Fallback countdown".into();
    });
    fallback.content = "Fallback countdown".into();
    scene.elements.push(SceneElement::Text(fallback));

    let options = CompositionOptions {
        time_ms: 500.0,
        // Countdown text is absent in this presentation, so the bound element
        // falls back to its literal content.
        bindings: SlideBindings {
            countdown_text: None,
            ..SlideBindings::default()
        },
        ..CompositionOptions::default()
    };
    let plan = CompositionPlan::build(&scene, &[], &options);
    let bound = &plan.layers[0];
    assert_eq!(bound.element_id, "t1");
    assert_eq!(bound.depth, 0);
    assert_eq!(bound.z_index, 1);
    assert!(bound.locked == false);
    assert_eq!(bound.crop.as_ref().unwrap().left, 0.10);
    assert_eq!(bound.blur, Some(2.5));
    assert!(bound.flip_vertical);
    match &bound.content {
        LayerContent::Text { text, binding, .. } => {
            assert_eq!(
                text, "Walking in wisdom",
                "bound text resolves from SlideBindings"
            );
            assert_eq!(*binding, Some(TextBinding::SlideTitle));
        }
        other => panic!("expected text, got {other:?}"),
    }
    // Group animation inherited; linear SlideInLeft at 50% => opacity 0.5, x shift -60.
    assert!(
        (bound.opacity - 0.4).abs() < 1e-4,
        "0.8 frame opacity × 0.5 animation opacity = 0.4"
    );
    assert!((bound.transform.translate_x + 60.0).abs() < 1e-3);
    assert!((bound.transform.scale - 1.0).abs() < 1e-4);

    // Unbound/missing binding value falls back to static content.
    let second = &plan.layers[1];
    match &second.content {
        LayerContent::Text { text, .. } => assert_eq!(text, "Fallback countdown"),
        other => panic!("expected text, got {other:?}"),
    }

    // At the end of a non-looping animation, the state is settled.
    let settled = CompositionPlan::build(
        &scene,
        &[],
        &CompositionOptions {
            time_ms: 5000.0,
            ..CompositionOptions::default()
        },
    );
    assert!((settled.layers[0].opacity - 0.8).abs() < 1e-4);
    assert!(settled.layers[0].transform.translate_x.abs() < 1e-3);

    // Elements with their own animation override the group animation.
    let mut own = scene.clone();
    own.elements[0].base_mut().animation = Some(ElementAnimation {
        preset: AnimationPreset::FadeIn,
        duration_ms: 200,
        delay_ms: 0,
        loop_: false,
        easing: Some(Easing::Linear),
    });
    let own_plan = CompositionPlan::build(
        &own,
        &[],
        &CompositionOptions {
            time_ms: 100.0,
            ..CompositionOptions::default()
        },
    );
    assert!(own_plan.layers[0].transform.translate_x.abs() < 1e-3);
    assert!((own_plan.layers[0].opacity - 0.4).abs() < 1e-4);
}

#[derive(Clone, Debug)]
struct RecordedRequest {
    surface: SurfaceKind,
    scene_id: String,
    from_scene_id: Option<String>,
    transition_progress: Option<f32>,
    layer_ids: Vec<String>,
    source_keys: Vec<String>,
    generation: u64,
}

struct RecordingBackend {
    requests: Arc<Mutex<Vec<RecordedRequest>>>,
}

impl CompositorBackend for RecordingBackend {
    fn name(&self) -> &str {
        "test recording backend (wraps plan-only)"
    }

    fn produces_pixels(&self) -> bool {
        false
    }

    fn compose(
        &mut self,
        request: RenderRequest,
    ) -> Result<broadcast_core::compositor::ComposedFrame, CompositorError> {
        self.requests.lock().unwrap().push(RecordedRequest {
            surface: request.surface,
            scene_id: request.scene_id.clone(),
            from_scene_id: request.from_plan.as_ref().map(|p| p.scene_id.clone()),
            transition_progress: request.transition.as_ref().map(|t| t.progress),
            layer_ids: request
                .plan
                .layers
                .iter()
                .map(|l| l.element_id.clone())
                .collect(),
            source_keys: request.plan.source_keys.clone(),
            generation: request.generation,
        });
        PlanOnlyBackend.compose(request)
    }
}

#[test]
fn compositor_receives_preview_and_programme_requests_with_transition_plans() {
    let requests = Arc::new(Mutex::new(Vec::new()));
    let backend = RecordingBackend {
        requests: requests.clone(),
    };
    let mut core = BroadcastCore::with_parts(Box::new(backend), Box::new(MockTransport::new()));
    assert!(!core.backend_produces_pixels());
    assert!(core.backend_name().contains("recording backend"));

    // Default programme = preset 0, preview = preset 0.
    let frame = core.render_surface(Surface::Preview, T0).unwrap();
    assert_eq!(frame.surface, SurfaceKind::Preview);
    assert!(matches!(
        frame.data,
        FrameData::PlanOnly { media_rendering } if media_rendering.contains("deferred")
    ));
    assert!(frame.transition.is_none());
    assert!(frame.from_plan.is_none());
    assert!(
        frame
            .plan
            .layers
            .iter()
            .any(|l| l.element_id.starts_with("el-"))
    );

    // Select "Live camera" as preview: preview renders camera, programme stays preset 0.
    let live_camera_id = core.library().scenes[3].id.clone();
    let text_scene_id = core.library().scenes[0].id.clone();
    assert!(core.select_preview_scene(&live_camera_id, T0 + 10));

    let preview_frame = core.render_surface(Surface::Preview, T0 + 20).unwrap();
    assert_eq!(preview_frame.scene_id, live_camera_id);
    assert_eq!(preview_frame.plan.scene_id, live_camera_id);
    assert!(
        preview_frame
            .plan
            .source_keys
            .iter()
            .any(|k| k == "camera:default")
    );
    let programme_frame = core.render_surface(Surface::Programme, T0 + 20).unwrap();
    assert_eq!(programme_frame.scene_id, text_scene_id);
    assert_ne!(preview_frame.scene_id, programme_frame.scene_id);
    assert!(
        programme_frame
            .plan
            .layers
            .iter()
            .all(|l| !matches!(l.content, LayerContent::Camera { .. }))
    );

    // Take preview live with a 400 ms dissolve: programme plan = camera, outgoing plan = text.
    core.set_transition_settings(
        TransitionSettings::new(TransitionKind::Dissolve, 400),
        T0 + 30,
    );
    let take = core.take_preview_live(T0 + 100).expect("take live");
    assert_eq!(take.from_scene_id, text_scene_id);
    assert_eq!(take.to_scene_id, live_camera_id);
    assert!(take.transition_started);
    assert_eq!(take.kind, TransitionKind::Dissolve);
    assert_eq!(take.duration_ms, 400);

    // Preview still renders the same preview scene while programme transitions.
    let preview_mid = core.render_surface(Surface::Preview, T0 + 300).unwrap();
    assert_eq!(preview_mid.scene_id, live_camera_id);
    assert!(preview_mid.transition.is_none());
    assert_eq!(preview_mid.plan.scene_id, live_camera_id);

    let programme_mid = core.render_surface(Surface::Programme, T0 + 300).unwrap();
    assert_eq!(programme_mid.scene_id, live_camera_id);
    assert_eq!(programme_mid.plan.scene_id, live_camera_id);
    assert_eq!(
        programme_mid.from_plan.as_ref().unwrap().scene_id,
        text_scene_id
    );
    let overlay = programme_mid.transition.as_ref().unwrap();
    assert_eq!(overlay.kind, TransitionKind::Dissolve);
    assert!((overlay.progress - 0.5).abs() < 1e-3);
    assert_eq!(overlay.duration_ms, 400);
    assert_eq!(overlay.from_scene_id, text_scene_id);
    assert_eq!(overlay.to_scene_id, live_camera_id);

    // After completion, no overlay/from_plan is attached.
    let programme_done = core.render_surface(Surface::Programme, T0 + 500).unwrap();
    assert!(programme_done.transition.is_none());
    assert!(programme_done.from_plan.is_none());
    assert_eq!(programme_done.scene_id, live_camera_id);
    assert!(core.active_transition().is_none());

    // Four requests were composed; generations advance when Programme changes.
    let recorded = requests.lock().unwrap().clone();
    assert_eq!(recorded.len(), 6, "preview x3 + programme x3");
    let prog_mid = &recorded[4];
    assert_eq!(prog_mid.surface, SurfaceKind::Programme);
    assert_eq!(prog_mid.scene_id, live_camera_id);
    assert_eq!(
        prog_mid.from_scene_id.as_deref(),
        Some(text_scene_id.as_str())
    );
    assert!((prog_mid.transition_progress.unwrap() - 0.5).abs() < 1e-3);
    assert!(prog_mid.layer_ids.iter().any(|id| id.starts_with("el-")));
    assert!(prog_mid.source_keys.contains(&"camera:default".to_string()));
    assert!(recorded[5].transition_progress.is_none());
    assert!(
        recorded[1]
            .layer_ids
            .iter()
            .all(|id| !id.contains("Presentation"))
    );
}

#[test]
fn cut_and_preview_programme_independence_through_core() {
    let mut core = BroadcastCore::new();
    let a = core.library().scenes[0].id.clone();
    let b = core.library().scenes[1].id.clone();
    let c = core.library().scenes[2].id.clone();

    // Preview selection does not change programme, session or transitions.
    assert!(core.select_preview_scene(&b, T0));
    assert_eq!(core.library().active_scene_id, a);
    assert_eq!(core.library().preview_scene_id, b);
    assert!(core.active_transition().is_none());

    // Activation snapshot separates surfaces.
    let snap = core.activation_snapshot();
    assert_eq!(
        snap.elements_by_surface.get("programme").unwrap(),
        &core
            .scene(&a)
            .unwrap()
            .elements
            .iter()
            .filter(|e| e.visible())
            .map(|e| e.id().to_string())
            .collect::<Vec<_>>()
    );
    assert_eq!(
        snap.elements_by_surface.get("preview").unwrap(),
        &core
            .scene(&b)
            .unwrap()
            .elements
            .iter()
            .filter(|e| e.visible())
            .map(|e| e.id().to_string())
            .collect::<Vec<_>>()
    );

    // Default transition is Fade 400 ms. Taking B live starts a fade.
    core.toggle_transition_for_test();
    assert_eq!(core.transition_settings().kind, TransitionKind::Fade);
    assert_eq!(core.transition_settings().duration_ms, 400);
    assert!(core.take_preview_live(T0 + 100).unwrap().transition_started);
    assert_eq!(core.library().active_scene_id, b);
    assert_eq!(
        core.library().preview_scene_id,
        b,
        "preview selection is untouched by taking live"
    );
    assert!(core.active_transition().is_some());

    // Taking the same preview live again is a no-op.
    assert!(core.take_preview_live(T0 + 200).is_none());
    // Still active transition unchanged.
    assert!((core.active_transition().unwrap().progress(T0 + 300) - 0.5).abs() < 1e-3);

    // Tick before duration does not clear; at duration clears.
    assert!(!core.tick(T0 + 499));
    assert!(core.active_transition().is_some());
    assert!(core.tick(T0 + 500));
    assert!(core.active_transition().is_none());
    assert!(!core.tick(T0 + 600));

    // Switch to Cut and take C live: no overlay, immediate programme.
    core.select_preview_scene(&c, T0 + 700);
    core.set_transition_settings(TransitionSettings::new(TransitionKind::Cut, 2000), T0 + 700);
    let take = core.take_preview_live(T0 + 800).unwrap();
    assert!(!take.transition_started);
    assert_eq!(core.library().active_scene_id, c);
    assert!(core.active_transition().is_none());
    let frame = core.render_surface(Surface::Programme, T0 + 801).unwrap();
    assert_eq!(frame.scene_id, c);
    assert!(frame.transition.is_none());
    assert!(frame.from_plan.is_none());

    // Preview surface still independently shows the selected scene.
    let preview = core.render_surface(Surface::Preview, T0 + 801).unwrap();
    assert_eq!(preview.scene_id, c);

    // Transition duration clamps 50..5000 and labels use canonical names.
    core.set_transition_settings(TransitionSettings::new(TransitionKind::Wipe, 1), T0 + 900);
    assert_eq!(core.transition_settings().duration_ms, 50);
    core.set_transition_settings(
        TransitionSettings::new(TransitionKind::Zoom, 999_999),
        T0 + 900,
    );
    assert_eq!(core.transition_settings().duration_ms, 5000);
    for kind in TransitionKind::ALL {
        let parsed = TransitionKind::parse_legacy(kind.as_str());
        assert_eq!(parsed, kind);
    }
    assert_eq!(
        TransitionKind::parse_legacy("crossfade"),
        TransitionKind::Dissolve
    );
    assert_eq!(
        TransitionKind::parse_legacy("slide-left"),
        TransitionKind::Slide
    );
    // Scene-bound transition settings and global controller are independent.
    assert_eq!(
        core.active_scene().unwrap().transition.kind,
        TransitionKind::Fade
    );
    assert!(core.update_scene_transition(
        &c,
        TransitionSettings::new(TransitionKind::Slide, 700),
        T0 + 950
    ));
    assert_eq!(
        core.scene(&c).unwrap().transition.kind,
        TransitionKind::Slide
    );
    assert_eq!(core.scene(&c).unwrap().transition.duration_ms, 700);
    assert_eq!(core.transition_settings().kind, TransitionKind::Zoom);

    // Unrelated TransitionController still works standalone.
    let mut controller = TransitionController::default();
    assert!(controller.begin(TransitionKind::Fade, 100, "a", "b", 0));
    assert_eq!(controller.active().unwrap().remaining_ms(40), 60);
}

trait CoreTestExt {
    fn toggle_transition_for_test(&mut self);
}

impl CoreTestExt for BroadcastCore {
    fn toggle_transition_for_test(&mut self) {
        // Default transition is already Fade 400 ms; force it explicitly so the
        // test reads clearly.
        self.set_transition_settings(TransitionSettings::new(TransitionKind::Fade, 400), T0);
    }
}

// ---------------------------------------------------------------------------
// Audio configuration and scene mix
// ---------------------------------------------------------------------------

fn audio_test_core() -> BroadcastCore {
    let mut scene = create_scene("Audio scene");
    let mut input_on = create_audio_input_element(|a| {
        a.device_id = "mic-1".into();
        a.muted = false;
    });
    input_on.base.id = "audio-on".into();
    input_on.base.name = "Pulpit mic".into();
    input_on.base.visible = true;
    scene.elements.push(SceneElement::AudioInput(input_on));

    let mut input_muted = create_audio_input_element(|a| {
        a.device_id = "mic-2".into();
        a.muted = true;
    });
    input_muted.base.id = "audio-muted".into();
    input_muted.base.name = "Choir mic".into();
    input_muted.base.visible = true;
    scene.elements.push(SceneElement::AudioInput(input_muted));

    let mut media_on = create_media_element(|m| {
        m.audio_enabled = true;
        m.volume = 0.8;
        m.src = "asset://walkin.mp4".into();
    });
    media_on.base.id = "media-on".into();
    media_on.base.name = "Walk-in video".into();
    scene.elements.push(SceneElement::Media(media_on));

    let mut media_off = create_media_element(|m| {
        m.audio_enabled = false;
        m.volume = 1.0;
        m.src = "asset://broll.mp4".into();
    });
    media_off.base.id = "media-off".into();
    scene.elements.push(SceneElement::Media(media_off));

    let mut ndi = create_ndi_element("Stage Feed", |_| {});
    ndi.base.id = "ndi-1".into();
    ndi.base.name = "NDI feed".into();
    scene.elements.push(SceneElement::Browser(ndi));

    let mut hidden_input = create_audio_input_element(|a| a.device_id = "mic-hidden".into());
    hidden_input.base.id = "audio-hidden".into();
    hidden_input.base.visible = false;
    scene.elements.push(SceneElement::AudioInput(hidden_input));

    // Nested scene with another media channel.
    let mut nested = create_scene("Nested audio");
    nested.id = "nested-audio".into();
    let mut nested_media = create_media_element(|m| {
        m.audio_enabled = true;
        m.volume = 0.5;
    });
    nested_media.base.id = "nested-media".into();
    nested_media.base.name = "Nested loop".into();
    nested.elements.push(SceneElement::Media(nested_media));
    let mut nested_ref = create_scene_source_element(|s| s.scene_id = "nested-audio".into());
    nested_ref.base.id = "nested-ref".into();
    scene.elements.push(SceneElement::Scene(nested_ref));

    let mut core = BroadcastCore::new();
    core.add_scene(nested, T0);
    let id = core.add_scene(scene, T0 + 1);
    core.library_mut_select_active_for_test(&id);
    core
}

trait CoreTestExt2 {
    fn library_mut_select_active_for_test(&mut self, id: &str);
}

impl CoreTestExt2 for BroadcastCore {
    fn library_mut_select_active_for_test(&mut self, id: &str) {
        // Go through preview + cut so programme points at the audio test scene.
        self.select_preview_scene(id, T0);
        self.set_transition_settings(TransitionSettings::new(TransitionKind::Cut, 100), T0);
        self.take_preview_live(T0);
    }
}

#[test]
fn audio_config_delay_gain_and_encoder_input_rules() {
    let mut core = BroadcastCore::new();
    assert_eq!(core.audio_config().source, AudioSourceSetting::Mix);
    assert_eq!(core.audio_config().gain, 1.0);
    assert_eq!(core.audio_config().delay_ms, 0);

    core.set_audio_config(
        AudioConfig {
            source: AudioSourceSetting::Program,
            device_id: "  mic-1  ".into(),
            gain: 9.0,
            muted: false,
            scene_gain: -3.0,
            scene_muted: false,
            delay_ms: 99_999,
        },
        T0,
    );
    let cfg = core.audio_config().clone();
    assert_eq!(cfg.device_id, "mic-1");
    assert_eq!(cfg.gain, MAX_AUDIO_GAIN);
    assert_eq!(cfg.scene_gain, 0.0);
    assert_eq!(cfg.delay_ms, MAX_AUDIO_DELAY_MS);

    core.set_audio_delay_ms(-50, T0 + 1);
    assert_eq!(core.audio_config().delay_ms, 0);
    core.set_audio_delay_ms(250, T0 + 2);
    assert_eq!(core.audio_config().delay_ms, 250);
    core.set_audio_delay_ms(9000, T0 + 3);
    assert_eq!(core.audio_config().delay_ms, 5000);
    core.set_microphone_gain(0.65, T0 + 4);
    assert!((core.audio_config().gain - 0.65).abs() < 1e-6);
    core.set_scene_gain(1.25, T0 + 5);
    assert!((core.audio_config().scene_gain - 1.25).abs() < 1e-6);
    core.set_microphone_muted(true, T0 + 6);
    assert_eq!(core.audio_config().effective_microphone_gain(), 0.0);
    core.set_scene_muted(true, T0 + 7);
    assert_eq!(core.audio_config().effective_scene_gain(), 0.0);

    // Fresh core with no audio-bearing scene: programme mix falls back to no track.
    let mut silent_scene_core = BroadcastCore::new();
    assert!(!silent_scene_core.programme_has_scene_audio());
    silent_scene_core.set_audio_source(AudioSourceSetting::Program, T0);
    assert_eq!(silent_scene_core.encoder_audio_input(), None);
    silent_scene_core.set_audio_source(AudioSourceSetting::Mix, T0);
    assert_eq!(
        silent_scene_core.encoder_audio_input(),
        Some(ResolvedAudioInput::Mix {
            device_id: String::new(),
            scene_included: false
        })
    );
    silent_scene_core.set_audio_source(AudioSourceSetting::Device, T0);
    assert_eq!(
        silent_scene_core.encoder_audio_input(),
        Some(ResolvedAudioInput::Device {
            device_id: String::new()
        })
    );
    silent_scene_core.set_audio_source(AudioSourceSetting::Silent, T0);
    assert_eq!(silent_scene_core.encoder_audio_input(), None);
    assert_eq!(silent_scene_core.audio_config().graph_source(false), None);
    assert_eq!(
        AudioSourceSetting::Mix.graph_source(true),
        Some(AudioGraphSource::Mix)
    );
}

#[test]
fn scene_audio_mix_discovers_visible_channels_and_applies_overrides() {
    let mut core = audio_test_core();
    let channels = core.programme_audio_channels();
    // audio-on, audio-muted, media-on, media-off, ndi, nested media (hidden input excluded)
    let keys: Vec<&str> = channels.iter().map(|c| c.key.as_str()).collect();
    assert_eq!(channels.len(), 6, "keys: {keys:?}");
    assert!(!keys.iter().any(|k| k.contains("audio-hidden")));
    assert!(channels.iter().any(|c| c.name == "Nested loop"));
    assert_eq!(channels[0].kind, AudioChannelKind::AudioInput);
    assert!(channels[0].on_air && !channels[0].muted);
    assert_eq!(channels[1].kind, AudioChannelKind::AudioInput);
    assert!(channels[1].muted, "intrinsic input mute is preserved");
    assert!(!channels[1].on_air);
    assert_eq!(channels[2].kind, AudioChannelKind::Media);
    assert!(channels[2].on_air);
    assert!((channels[2].gain - 0.8).abs() < 1e-6);
    assert_eq!(channels[3].kind, AudioChannelKind::Media);
    assert!(
        !channels[3].on_air,
        "disabled media is listed but not on air"
    );
    assert_eq!(channels[4].kind, AudioChannelKind::Ndi);
    assert!(channels[4].on_air);
    let nested = channels.iter().find(|c| c.name == "Nested loop").unwrap();
    assert!(nested.on_air);
    assert_eq!(nested.scene_id, "nested-audio");

    assert!(core.programme_has_scene_audio());
    let levels = core.programme_mix_levels();
    assert_eq!(levels.channel_count, 6);
    assert_eq!(levels.active_channel_count, 4); // audio-on, media-on, ndi, nested 0.5
    assert!((levels.scene_sum - (1.0 + 0.8 + 1.0 + 0.5)).abs() < 1e-5);
    assert!((levels.scene_mix_level - 3.3).abs() < 1e-5);
    assert!((levels.microphone_level - 1.0).abs() < 1e-5);
    assert_eq!(levels.delay_ms, 0);

    // Channel gain and mute overrides.
    let media_key = channels[2].key.clone();
    let input_key = channels[0].key.clone();
    core.set_channel_gain(&media_key, 0.2, T0 + 10);
    core.set_channel_gain(&input_key, 10.0, T0 + 10); // clamps to 2.0
    let channels = core.programme_audio_channels();
    let media = channels.iter().find(|c| c.key == media_key).unwrap();
    assert!((media.gain - 0.2).abs() < 1e-6);
    let input = channels.iter().find(|c| c.key == input_key).unwrap();
    assert!((input.gain - 2.0).abs() < 1e-6);
    // sum: input 2.0 + media 0.2 + ndi 1.0 + nested 0.5 = 3.7
    assert!((core.programme_mix_levels().scene_sum - 3.7).abs() < 1e-5);

    core.set_channel_muted(&input_key, true, T0 + 11);
    let levels = core.programme_mix_levels();
    assert!((levels.scene_sum - 1.7).abs() < 1e-5);
    assert_eq!(levels.active_channel_count, 3);

    // Scene gain and scene mute scale/silence the mix.
    core.set_scene_gain(0.5, T0 + 12);
    assert!((core.programme_mix_levels().scene_mix_level - 0.85).abs() < 1e-5);
    core.set_scene_muted(true, T0 + 13);
    assert_eq!(core.programme_mix_levels().scene_mix_level, 0.0);
    // Scene audio still structurally exists; encoder routing reports the mix.
    core.set_scene_muted(false, T0 + 14);
    core.set_audio_source(AudioSourceSetting::Program, T0 + 15);
    assert_eq!(core.encoder_audio_input(), Some(ResolvedAudioInput::Scene));
    core.set_audio_source(AudioSourceSetting::Mix, T0 + 16);
    assert_eq!(
        core.encoder_audio_input(),
        Some(ResolvedAudioInput::Mix {
            device_id: String::new(),
            scene_included: true
        })
    );
    // AudioInputStatus is mock-flagged and only active while live.
    let status = core.audio_status();
    assert!(status.mock);
    assert!(!status.active, "offline session has no live input");
    assert_eq!(status.delay_ms, 0);
    core.go_live(T0 + 20).unwrap();
    let status = core.audio_status();
    assert!(status.active);
    assert!(status.mock);

    // Preview scene mix is separate from programme.
    core.select_preview_scene(&core.library().scenes[0].id.clone(), T0 + 30);
    assert!(core.preview_mix_levels().active_channel_count <= 1);
    // Programme's own mix is unchanged by preview selection.
    assert_eq!(core.programme_audio_channels().len(), 6);
}

// ---------------------------------------------------------------------------
// Config, output and recording state
// ---------------------------------------------------------------------------

#[test]
fn output_settings_validation_and_updates() {
    let settings = OutputSettings::default();
    let validated = settings.validate().unwrap();
    assert_eq!((validated.width, validated.height), (1920, 1080));
    assert_eq!(validated.resolution, "1920x1080");
    assert_eq!(validated.fps, 30);
    assert_eq!(validated.bitrate_kbps, 6000);
    assert!(!validated.non_standard_fps);
    assert_eq!(settings.keyframe_interval_frames(30), 60);
    assert!((settings.estimated_video_mb_per_minute() - 43.945).abs() < 0.1);

    let mut bad = settings.clone();
    bad.resolution = "1000x100".into();
    let err = bad.validate().unwrap_err();
    assert_eq!(err.field, "resolution");
    assert!(err.message.contains("Invalid output resolution"));
    bad = settings.clone();
    bad.fps = 0;
    assert_eq!(bad.validate().unwrap_err().field, "fps");
    bad = settings.clone();
    bad.fps = 300;
    assert_eq!(bad.validate().unwrap_err().field, "fps");
    bad = settings.clone();
    bad.bitrate_kbps = 100;
    assert_eq!(bad.validate().unwrap_err().field, "bitrate");
    bad = settings.clone();
    bad.bitrate_kbps = 100_000;
    assert_eq!(bad.validate().unwrap_err().field, "bitrate");
    bad = settings.clone();
    bad.audio_bitrate_kbps = 16;
    assert_eq!(bad.validate().unwrap_err().field, "audio_bitrate");
    bad = settings.clone();
    bad.keyframe_interval_sec = 0;
    assert_eq!(bad.validate().unwrap_err().field, "keyframe_interval");
    bad = settings.clone();
    bad.recording_dir = "   ".into();
    assert_eq!(bad.validate().unwrap_err().field, "recording_dir");

    // Non-standard but valid fps is accepted and flagged, never rejected.
    bad = settings.clone();
    bad.fps = 45;
    let validated = bad.validate().unwrap();
    assert_eq!(validated.fps, 45);
    assert!(validated.non_standard_fps);
    // Odd resolution rounds to even, like parseResolution.
    bad = settings.clone();
    bad.resolution = "1281x721".into();
    assert_eq!(bad.validate().unwrap().resolution, "1280x720");

    let mut core = BroadcastCore::new();
    let updated = core
        .update_output_settings(
            |s| {
                s.resolution = "1280x720".into();
                s.fps = 60;
                s.bitrate_kbps = 4500;
                s.encoder = EncoderKind::H264Nvenc;
                s.preset = EncoderPreset::High;
                s.recording_format = RecordingFormat::Mkv;
                s.recording_quality = broadcast_core::config::RecordingQuality::High;
            },
            T0,
        )
        .unwrap();
    assert_eq!(updated.resolution, "1280x720");
    assert_eq!(core.output_settings().fps, 60);
    assert_eq!(core.telemetry().target_fps, 60);
    assert_eq!(core.telemetry().bitrate_kbps, 4500);
    assert!(core.telemetry().simulated);

    // Invalid update leaves previous settings untouched.
    let err = core
        .update_output_settings(|s| s.bitrate_kbps = 1, T0 + 1)
        .unwrap_err();
    assert_eq!(err.field, "bitrate");
    assert_eq!(core.output_settings().bitrate_kbps, 4500);

    // Settings cannot change while live.
    core.go_live(T0 + 2).unwrap();
    let err = core
        .update_output_settings(|s| s.fps = 30, T0 + 3)
        .unwrap_err();
    assert_eq!(err.field, "session");
    assert_eq!(core.output_settings().fps, 60);
    core.stop_stream(T0 + 4).unwrap();
    core.update_output_settings(|s| s.fps = 30, T0 + 5).unwrap();
    assert_eq!(core.output_settings().fps, 30);
}

#[test]
fn destination_management_and_validation() {
    let mut outputs = OutputManager::with_samples();
    assert_eq!(outputs.destinations().len(), 2);
    let selected = outputs.selected_destination().unwrap();
    assert_eq!(selected.id, outputs.selected_destination_id());
    assert!(selected.name.contains("sample"));
    assert!(selected.stream_key.starts_with("mock-"));
    assert!(
        !outputs
            .destination_states()
            .iter()
            .any(|s| s.masked_key.contains("mock-youtube-stream-key"))
    );
    assert!(
        outputs
            .destination_states()
            .iter()
            .all(|s| s.status == DestinationStatus::Offline)
    );

    // Invalid destination rejected.
    let mut bad = Destination::new(
        "",
        DestinationPlatform::Custom,
        StreamProtocol::Rtmp,
        "rtmp://example.com/live",
        "key",
    );
    assert_eq!(
        outputs.add_destination(bad.clone()).unwrap_err().field,
        "destination_name"
    );
    bad.name = "Bad".into();
    bad.server_url = "https://example.com/live".into();
    assert_eq!(
        outputs.add_destination(bad.clone()).unwrap_err().field,
        "destination_url"
    );
    bad.server_url = "rtmp://example.com/live".into();
    bad.stream_key = " ".into();
    assert_eq!(
        outputs.add_destination(bad.clone()).unwrap_err().field,
        "destination_key"
    );

    // Valid destination added, selected, updated, used for output, then protected while active.
    bad.stream_key = "secret-key-123456".into();
    let id = outputs.add_destination(bad.clone()).unwrap();
    assert_eq!(outputs.selected_destination_id(), id);
    assert_eq!(outputs.destination(&id).unwrap().masked_key(), "••••3456");
    outputs.set_destination_status(&id, DestinationStatus::Live, None);
    let first_destination = outputs.destinations()[0].id.clone();
    assert_eq!(
        outputs.select_destination(&first_destination),
        Err(broadcast_core::config::ConfigError::new(
            "destination",
            "Stop the current output before switching destinations."
        ))
    );
    assert!(outputs.active_destination().is_some());
    assert_eq!(
        outputs.remove_destination(&id).unwrap_err().field,
        "destination"
    );
    outputs.set_destination_status(&id, DestinationStatus::Offline, None);
    outputs.select_destination("dest-youtube-sample").unwrap();
    bad.name = "Updated".into();
    outputs.update_destination(bad.clone()).unwrap();
    assert_eq!(outputs.destination(&id).unwrap().name, "Updated");
    assert_eq!(outputs.destination_state(&id).unwrap().name, "Updated");
    outputs.remove_destination(&id).unwrap();
    assert!(outputs.destination(&id).is_none());
    // Destination id collision gets a fresh id.
    let dup = Destination::sample_youtube();
    let new_id = outputs.add_destination(dup).unwrap();
    assert_ne!(new_id, "dest-youtube-sample");

    // Keep at least one destination.
    let mut single = OutputManager::new(vec![Destination::sample_custom()], None);
    let only = single.destinations()[0].id.clone();
    assert_eq!(
        single.remove_destination(&only).unwrap_err().field,
        "destinations"
    );
    // Selecting a missing destination errors.
    assert!(single.select_destination("missing").is_err());

    // Core wrappers log and enforce the same rules.
    let mut core = BroadcastCore::new();
    core.go_live(T0).unwrap();
    let live_dest = core.outputs().selected_destination_id().to_string();
    let scene_id_as_destination = core.library().scenes[0].id.clone();
    assert!(
        core.select_destination(&scene_id_as_destination, T0)
            .is_err()
    );
    assert!(
        core.select_destination(&scene_id_as_destination, T0 + 1)
            .is_err(),
        "unknown destination still errors"
    );
    assert!(
        core.select_destination("dest-custom-sample", T0).is_err(),
        "can't switch while live on first destination"
    );
    core.stop_stream(T0 + 1).unwrap();
    core.select_destination("dest-custom-sample", T0 + 2)
        .unwrap();
    assert_eq!(
        core.outputs().selected_destination_id(),
        "dest-custom-sample"
    );
    assert_eq!(live_dest, "dest-youtube-sample");
}

#[test]
fn recording_lifecycle_is_simulated_and_named_by_settings() {
    let mut outputs = OutputManager::with_samples();
    let settings = OutputSettings::default();
    assert_eq!(RecordingStatus::Stopped.label(), "Stopped");
    let recording = outputs.begin_recording(&settings, T0).unwrap();
    assert_eq!(recording.status, RecordingStatus::Recording);
    assert!(recording.simulated);
    assert_eq!(recording.started_at_ms, Some(T0));
    assert_eq!(
        recording.path.as_deref(),
        Some("~/Videos/Live Psalm/recording-1700000000.mp4")
    );
    assert_eq!(
        outputs
            .begin_recording(&settings, T0 + 10)
            .unwrap_err()
            .field,
        "recording"
    );

    let finished = outputs.finish_recording(T0 + 5000).unwrap();
    assert_eq!(finished.status, RecordingStatus::Finalized);
    assert_eq!(finished.ended_at_ms, Some(T0 + 5000));
    assert_eq!(
        outputs.finish_recording(T0 + 6000).unwrap_err().field,
        "recording"
    );
    outputs.clear_recording();
    assert_eq!(outputs.recording().status, RecordingStatus::Stopped);
    assert!(outputs.recording().path.is_none());

    // Custom format/directory; empty recording dir rejected even if other fields valid.
    let mut custom = settings.clone();
    custom.recording_format = RecordingFormat::Mkv;
    custom.recording_dir = "/tmp/live-psalm-captures".into();
    let rec = outputs.begin_recording(&custom, T0 + 1000).unwrap();
    assert_eq!(
        rec.path.as_deref(),
        Some("/tmp/live-psalm-captures/recording-1700000001.mkv")
    );
    outputs.fail_recording("Simulated disk full", T0 + 2000);
    assert_eq!(outputs.recording().status, RecordingStatus::Failed);
    assert_eq!(
        outputs.recording().error.as_deref(),
        Some("Simulated disk full")
    );

    let mut bad = custom.clone();
    bad.recording_dir = "".into();
    outputs.clear_recording();
    assert_eq!(
        outputs.begin_recording(&bad, T0).unwrap_err().field,
        "recording_dir"
    );

    // Through the core, recording is independent from streaming.
    let mut core = BroadcastCore::new();
    core.start_recording(T0).unwrap();
    core.go_live(T0 + 1).unwrap();
    assert_eq!(
        core.outputs().recording().status,
        RecordingStatus::Recording
    );
    assert_eq!(core.session().phase, SessionPhase::Live);
    core.stop_stream(T0 + 2).unwrap();
    assert_eq!(
        core.outputs().recording().status,
        RecordingStatus::Recording
    );
    let done = core.stop_recording(T0 + 3).unwrap();
    assert_eq!(done.status, RecordingStatus::Finalized);
    assert!(done.simulated);
    assert_eq!(
        core.stop_recording(T0 + 4).unwrap_err().to_string(),
        "There is no active recording to stop."
    );
    core.clear_recording(T0 + 5);
    assert_eq!(core.outputs().recording().status, RecordingStatus::Stopped);
}

// ---------------------------------------------------------------------------
// Session state machine, diagnostics, mocks, Tokio events
// ---------------------------------------------------------------------------

#[test]
fn broadcast_session_state_machine_and_output_states() {
    let mut core = BroadcastCore::new();
    assert_eq!(core.session().phase, SessionPhase::Offline);
    assert!(!core.session().is_active());
    assert_eq!(
        core.outputs()
            .destination_state("dest-youtube-sample")
            .unwrap()
            .status,
        DestinationStatus::Offline
    );

    // Cannot go live before connecting.
    assert!(matches!(
        core.confirm_live(T0),
        Err(BroadcastError::InvalidState(_))
    ));
    assert!(matches!(
        core.stop_stream(T0),
        Err(BroadcastError::InvalidState(_))
    ));

    // Connecting -> Live -> connection lost -> Reconnecting -> Live -> Ended.
    core.start_stream(T0 + 100).unwrap();
    assert_eq!(core.session().phase, SessionPhase::Connecting);
    assert!(core.session().is_active());
    assert_eq!(core.session().started_at_ms, Some(T0 + 100));
    assert!(core.transport_is_connected());
    assert!(core.transport_is_mock());
    assert_eq!(
        core.outputs()
            .destination_state("dest-youtube-sample")
            .unwrap()
            .status,
        DestinationStatus::Connecting
    );
    assert!(matches!(
        core.start_stream(T0 + 110),
        Err(BroadcastError::InvalidState(_))
    ));

    core.confirm_live(T0 + 200).unwrap();
    assert_eq!(core.session().phase, SessionPhase::Live);
    assert_eq!(core.session().live_since_ms, Some(T0 + 200));
    assert!(core.session().is_live());
    assert_eq!(
        core.outputs()
            .destination_state("dest-youtube-sample")
            .unwrap()
            .status,
        DestinationStatus::Live
    );
    assert!(core.telemetry().active);
    assert!(core.telemetry().simulated);
    assert_eq!(core.telemetry().fps, 30.0);
    assert_eq!(core.telemetry().bitrate_kbps, 6000);

    // Rendering programme while live records simulated telemetry; preview does not.
    let _ = core.render_surface(Surface::Preview, T0 + 300).unwrap();
    assert_eq!(core.telemetry().frames_encoded, 0);
    let _ = core.render_surface(Surface::Programme, T0 + 300).unwrap();
    assert_eq!(core.telemetry().frames_encoded, 1);
    assert_eq!(core.telemetry().updated_at_ms(), T0 + 300);
    let _ = core.render_surface(Surface::Programme, T0 + 333).unwrap();
    assert_eq!(core.telemetry().frames_encoded, 2);

    core.connection_lost("Simulated network drop", T0 + 400)
        .unwrap();
    assert_eq!(core.session().phase, SessionPhase::Reconnecting);
    assert!(core.session().is_active());
    assert_eq!(
        core.session().error.as_deref(),
        Some("Simulated network drop")
    );
    assert_eq!(
        core.session().live_since_ms,
        Some(T0 + 200),
        "original live time is kept"
    );
    assert!(!core.transport_is_connected());
    assert_eq!(core.telemetry().reconnects, 1);
    assert_eq!(
        core.outputs()
            .destination_state("dest-youtube-sample")
            .unwrap()
            .status,
        DestinationStatus::Reconnecting
    );
    assert_eq!(
        core.outputs()
            .destination_state("dest-youtube-sample")
            .unwrap()
            .error
            .as_deref(),
        Some("Simulated network drop")
    );
    assert!(matches!(
        core.connection_lost("again", T0 + 401),
        Err(BroadcastError::InvalidState(_))
    ));

    core.reconnect(T0 + 500).unwrap();
    assert_eq!(core.session().phase, SessionPhase::Live);
    assert!(core.session().error.is_none());
    assert!(core.transport_is_connected());
    assert_eq!(core.session().live_since_ms, Some(T0 + 200));
    assert_eq!(
        core.outputs()
            .destination_state("dest-youtube-sample")
            .unwrap()
            .status,
        DestinationStatus::Live
    );
    assert!(matches!(
        core.reconnect(T0 + 510),
        Err(BroadcastError::InvalidState(_))
    ));

    core.stop_stream(T0 + 600).unwrap();
    assert_eq!(core.session().phase, SessionPhase::Ended);
    assert_eq!(core.session().ended_at_ms, Some(T0 + 600));
    assert!(!core.session().is_active());
    assert!(!core.transport_is_connected());
    assert!(!core.telemetry().active);
    assert_eq!(core.telemetry().fps, 0.0);
    assert_eq!(
        core.outputs()
            .destination_state("dest-youtube-sample")
            .unwrap()
            .status,
        DestinationStatus::Offline
    );

    // Session can restart from Ended.
    core.start_stream(T0 + 700).unwrap();
    assert_eq!(core.session().phase, SessionPhase::Connecting);
    core.confirm_live(T0 + 800).unwrap();
    assert_eq!(core.session().phase, SessionPhase::Live);

    // Fatal error path.
    core.fail_stream("Encoder exhausted retries", T0 + 900)
        .unwrap();
    assert_eq!(core.session().phase, SessionPhase::Error);
    assert_eq!(
        core.session().error.as_deref(),
        Some("Encoder exhausted retries")
    );
    assert_eq!(
        core.outputs()
            .destination_state("dest-youtube-sample")
            .unwrap()
            .status,
        DestinationStatus::Error
    );
    assert!(core.session().ended_at_ms.is_some());
    assert!(matches!(
        core.fail_stream("again", T0 + 901),
        Err(BroadcastError::InvalidState(_))
    ));

    // Restart allowed directly from Error and clears previous error.
    core.start_stream(T0 + 1000).unwrap();
    assert_eq!(core.session().phase, SessionPhase::Connecting);
    assert!(core.session().error.is_none());
    core.stop_stream(T0 + 1010).unwrap();
    core.reset_session(T0 + 1020);
    assert_eq!(core.session().phase, SessionPhase::Offline);
    assert!(core.session().destination_id.is_none());
}

#[test]
fn transport_connect_failure_moves_session_to_error_and_recovers() {
    let mut transport = MockTransport::new();
    transport.fail_next_connect("simulated connection refused");
    let mut core = BroadcastCore::with_parts(Box::new(PlanOnlyBackend), Box::new(transport));
    let error = core.start_stream(T0).unwrap_err();
    assert!(matches!(error, BroadcastError::Transport(_)));
    assert_eq!(core.session().phase, SessionPhase::Error);
    assert!(
        core.session()
            .error
            .as_deref()
            .unwrap()
            .contains("simulated connection refused")
    );
    assert_eq!(
        core.outputs()
            .destination_state("dest-youtube-sample")
            .unwrap()
            .status,
        DestinationStatus::Error
    );
    assert!(!core.transport_is_connected());

    // Failure was one-shot: the next start succeeds.
    core.start_stream(T0 + 100).unwrap();
    assert_eq!(core.session().phase, SessionPhase::Connecting);
    core.confirm_live(T0 + 200).unwrap();
    assert_eq!(core.session().phase, SessionPhase::Live);
}

#[test]
fn mock_adapters_diagnostics_and_event_bus() {
    let mut core = BroadcastCore::new();
    let mut events = core.subscribe();

    // Event bus uses Tokio's broadcast channel.
    assert!(core.select_preview_scene(&core.library().scenes[1].id.clone(), T0));
    assert_eq!(
        events.try_recv().unwrap(),
        CoreEvent::PreviewChanged(core.library().scenes[1].id.clone())
    );

    // Scene mutation, take live and session transitions emit typed events.
    core.set_transition_settings(TransitionSettings::new(TransitionKind::Fade, 400), T0 + 1);
    let _ = core.take_preview_live(T0 + 2).unwrap();
    let mut saw_programme = false;
    while let Ok(event) = events.try_recv() {
        if matches!(
            event,
            CoreEvent::ProgrammeChanged {
                transition_started: true,
                ..
            }
        ) {
            saw_programme = true;
        }
    }
    assert!(saw_programme, "take live emits ProgrammeChanged");

    core.start_recording(T0 + 3).unwrap();
    core.start_stream(T0 + 4).unwrap();
    core.confirm_live(T0 + 5).unwrap();
    let mut drained: Vec<CoreEvent> = Vec::new();
    while let Ok(event) = events.try_recv() {
        drained.push(event);
    }
    assert!(drained.contains(&CoreEvent::SessionChanged(SessionPhase::Connecting)));
    assert!(drained.contains(&CoreEvent::SessionChanged(SessionPhase::Live)));
    assert!(
        drained
            .iter()
            .any(|e| matches!(e, CoreEvent::RecordingChanged(RecordingStatus::Recording)))
    );

    // Mock catalogue and adapter labels are explicit.
    let catalog = MockDeviceCatalog::default();
    assert!(catalog.is_mock());
    assert!(catalog.device_name("mock-cam-1").unwrap().contains("mock"));
    assert!(catalog.ndi_sources.iter().all(|d| d.name.contains("mock")));
    assert_eq!(
        core.mock_catalog().label(),
        "Mock device catalogue (no hardware discovery)"
    );

    // Diagnostics snapshot carries planned active sources and explicit labels.
    let snap = core.diagnostics_snapshot(T0 + 6);
    assert_eq!(snap.generated_at_ms, T0 + 6);
    assert_eq!(snap.session_phase, "Live");
    assert!(
        snap.backend_name.to_ascii_lowercase().contains("software"),
        "default backend is the CPU software renderer: {}",
        snap.backend_name
    );
    assert!(snap.backend_produces_pixels);
    assert!(snap.compositor.produces_pixels);
    assert_eq!(snap.compositor.backend, snap.backend_name);
    assert!(snap.transport_name.to_ascii_lowercase().contains("mock"));
    assert!(snap.transport_is_mock);
    assert!(snap.adapters_note.contains("Mock adapters active"));
    assert_eq!(snap.adapters_note, MOCK_ADAPTERS_NOTE);
    assert!(snap.telemetry.simulated);
    assert!(snap.telemetry.active);
    assert_eq!(snap.active_scene_id, core.library().active_scene_id);
    assert_eq!(snap.preview_scene_id, core.library().preview_scene_id);
    assert_eq!(snap.scene_count, 8);
    assert!(snap.entries.iter().any(|e| e.category == "Session"));
    assert!(snap.entries.iter().any(|e| e.category == "Recording"));
    assert!(snap.recording_status == "Recording");
    assert!(
        snap.entries.windows(2).all(|w| w[0].seq > w[1].seq),
        "newest first"
    );

    // Stream keys never appear in diagnostics or logs.
    let mut secret_core = BroadcastCore::new();
    let mut destination = Destination::new(
        "Secret Test",
        DestinationPlatform::Custom,
        StreamProtocol::Rtmp,
        "rtmp://127.0.0.1/live",
        "super-secret-stream-key-9999",
    );
    destination.id = "dest-secret".into();
    secret_core.add_destination(destination, T0).unwrap();
    secret_core.go_live(T0 + 1).unwrap();
    secret_core.connection_lost("drop", T0 + 2).unwrap();
    secret_core.reconnect(T0 + 3).unwrap();
    secret_core.stop_stream(T0 + 4).unwrap();
    let json = serde_json::to_string(&secret_core.diagnostics_snapshot(T0 + 5)).unwrap();
    assert!(!json.contains("super-secret-stream-key-9999"));
    let destination_state = secret_core
        .outputs()
        .destination_state("dest-secret")
        .unwrap();
    assert_eq!(destination_state.masked_key, "••••9999");

    // Diagnostics ring buffer respects its configured capacity.
    let mut diagnostics = broadcast_core::diagnostics::Diagnostics::with_capacity(3);
    for i in 0..5 {
        diagnostics.info("Test", format!("entry {i}"), T0 + i);
    }
    assert_eq!(diagnostics.len(), 3);
    let entries = diagnostics.entries();
    assert_eq!(entries[0].message, "entry 2");
    assert_eq!(entries[2].message, "entry 4");
    assert_eq!(diagnostics.recent(2)[0].message, "entry 4");
    assert_eq!(
        diagnostics.count(broadcast_core::diagnostics::DiagnosticSeverity::Info),
        3
    );
}

#[test]
fn library_and_element_edits_flow_through_core() {
    let mut core = BroadcastCore::new();
    let scene_id = core.create_scene("Editor test", T0);
    assert_eq!(core.library().preview_scene_id, scene_id);
    assert_ne!(core.library().active_scene_id, scene_id);

    assert!(core.rename_scene(&scene_id, "Renamed scene", T0 + 1));
    assert_eq!(core.scene(&scene_id).unwrap().name, "Renamed scene");

    let element_id = core
        .add_element(
            &scene_id,
            SceneElement::Text(create_text_element(|t| {
                t.base.name = "Lower third".into();
                t.content = "Hello".into();
                t.base.z_index = 2;
            })),
            T0 + 2,
        )
        .unwrap();
    let second_id = core
        .add_element(
            &scene_id,
            SceneElement::Text(create_text_element(|t| {
                t.base.name = "Reference".into();
                t.content = "John 3:16".into();
                t.base.visible = false;
            })),
            T0 + 3,
        )
        .unwrap();
    let scene = core.scene(&scene_id).unwrap();
    assert_eq!(
        scene.elements[0].z_index(),
        1,
        "first new layer sits on top (maxZ 0 + 1)"
    );
    assert_eq!(scene.elements[1].z_index(), 2, "new layers go on top");

    // Editing through core mutates the document and re-renders different plans.
    let before = core.plan_for_scene(&scene_id, T0 as f32).unwrap();
    assert_eq!(before.layers.len(), 1);
    assert_eq!(before.layers[0].element_id, element_id);
    assert!(core.set_element_locked(&scene_id, &element_id, true, T0 + 4));
    assert!(core.scene(&scene_id).unwrap().elements[0].locked());
    assert!(core.update_element(
        &scene_id,
        &element_id,
        |el| {
            if let SceneElement::Text(text) = el {
                text.content = "Updated text".into();
            }
        },
        T0 + 5
    ));
    let after = core.plan_for_scene(&scene_id, T0 as f32).unwrap();
    assert!(after.layers[0].locked);
    assert!(matches!(
        &after.layers[0].content,
        LayerContent::Text { text, .. } if text == "Updated text"
    ));
    // Hidden layer excluded; toggling visibility makes it active.
    assert!(core.set_element_visible(&scene_id, &second_id, true, T0 + 6));
    let plan = core.plan_for_scene(&scene_id, T0 as f32).unwrap();
    assert_eq!(plan.layers.len(), 2);
    assert_eq!(plan.layers[1].element_id, second_id);
    // Reorder and remove.
    assert!(core.reorder_element(&scene_id, &second_id, false, T0 + 7));
    assert!(core.remove_element(&scene_id, &element_id, T0 + 8));
    assert_eq!(core.scene(&scene_id).unwrap().elements.len(), 1);
    assert!(!core.remove_element(&scene_id, &element_id, T0 + 9));

    // Duplicate/delete through core maintains preview selections and logs.
    let copy_id = core.duplicate_scene(&scene_id, T0 + 10).unwrap();
    assert_eq!(core.library().preview_scene_id, copy_id);
    assert!(core.delete_scene(&copy_id, T0 + 11));
    assert_eq!(
        core.library().preview_scene_id,
        core.library().scenes[0].id,
        "deleting the preview scene falls back to the first scene"
    );
    assert_eq!(core.library().active_scene_id, core.library().scenes[0].id);
    assert!(
        core.diagnostics()
            .entries()
            .iter()
            .any(|e| e.message.contains("Removed scene 'Renamed scene copy'"))
    );

    // Scene transitions can be updated independently.
    assert!(core.update_scene_transition(
        &scene_id,
        TransitionSettings::new(TransitionKind::Zoom, 250),
        T0 + 12
    ));
    assert_eq!(
        core.scene(&scene_id).unwrap().transition.kind,
        TransitionKind::Zoom
    );
}
