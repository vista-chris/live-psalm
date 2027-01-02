//! Starting-point scenes shown in the scene library (port of
//! `src/scene/presets.ts`). The native app seeds a fresh library from these.

use super::model::*;

fn full_text(binding: TextBinding, size: f32, color: &str) -> TextElement {
    create_text_element(|el| {
        el.base.name = "Presentation text".into();
        el.binding = Some(binding);
        el.content = if binding == TextBinding::SlideContent {
            "Slide text".into()
        } else {
            "Slide title".into()
        };
        el.font_size = size;
        el.color = color.into();
        el.base.frame = SceneFrame::new(200.0, 300.0, SCENE_WIDTH - 400.0, 480.0);
        el.base.z_index = 2;
    })
}

fn reference_text() -> TextElement {
    create_text_element(|el| {
        el.base.name = "Reference".into();
        el.binding = Some(TextBinding::SlideReference);
        el.content = "Reference".into();
        el.font_size = 34.0;
        el.color = "rgba(255,255,255,0.72)".into();
        el.shadow = true;
        el.base.frame = SceneFrame::new(600.0, 880.0, 720.0, 80.0);
        el.base.z_index = 3;
    })
}

fn gradient_scene(
    name: &str,
    description: &str,
    from: &str,
    to: &str,
    angle: f32,
) -> SceneDocument {
    let mut scene = create_scene(name);
    scene.description = Some(description.into());
    scene.canvas.background = SceneBackground {
        kind: BackgroundKind::Gradient,
        color: None,
        from: Some(from.into()),
        to: Some(to.into()),
        angle: Some(angle),
        src: None,
    };
    scene
}

/// The built-in scene presets. Each call returns fresh documents with fresh
/// ids so presets added from the library never collide.
pub fn default_scenes() -> Vec<SceneDocument> {
    let mut scenes = Vec::new();

    // 1. Full screen presentation
    {
        let mut scene = gradient_scene(
            "Full screen presentation",
            "Presentation text over a dark stage.",
            "#111827",
            "#020617",
            160.0,
        );
        let mut text = full_text(TextBinding::SlideContent, 88.0, "#ffffff");
        text.base.frame = SceneFrame::new(200.0, 300.0, SCENE_WIDTH - 400.0, 480.0);
        scene.elements.push(SceneElement::Text(text));
        scene.elements.push(SceneElement::Text(reference_text()));
        scenes.push(scene);
    }

    // 2. Presentation with lower third
    {
        let mut scene = gradient_scene(
            "Presentation with lower third",
            "Slide text with a name strap along the bottom.",
            "#0f172a",
            "#020617",
            120.0,
        );
        let mut bar = create_shape_element(|el| {
            el.base.name = "Lower third bar".into();
            el.fill = "rgba(8, 8, 10, 0.86)".into();
            el.base.frame = SceneFrame::new(120.0, 800.0, 1120.0, 170.0);
            el.radius = 10.0;
            el.base.z_index = 5;
        });
        bar.base.frame = SceneFrame::new(120.0, 800.0, 1120.0, 170.0);
        scene.elements.push(SceneElement::Shape(bar));

        let mut speaker = create_text_element(|el| {
            el.base.name = "Speaker".into();
            el.content = "Pastor name".into();
            el.font_size = 46.0;
            el.align = TextAlign::Left;
            el.base.frame = SceneFrame::new(160.0, 824.0, 1040.0, 60.0);
            el.base.z_index = 6;
        });
        speaker.base.frame = SceneFrame::new(160.0, 824.0, 1040.0, 60.0);
        scene.elements.push(SceneElement::Text(speaker));

        let role = create_text_element(|el| {
            el.base.name = "Role".into();
            el.content = "Role or church".into();
            el.font_size = 30.0;
            el.color = "rgba(255,255,255,0.72)".into();
            el.align = TextAlign::Left;
            el.base.frame = SceneFrame::new(160.0, 888.0, 1040.0, 50.0);
            el.base.z_index = 6;
        });
        scene.elements.push(SceneElement::Text(role));

        let mut slide_text = full_text(TextBinding::SlideContent, 64.0, "#ffffff");
        slide_text.base.frame = SceneFrame::new(200.0, 220.0, 1520.0, 520.0);
        scene.elements.push(SceneElement::Text(slide_text));
        scenes.push(scene);
    }

    // 3. Speaker introduction
    {
        let mut scene = create_scene("Speaker introduction");
        scene.description = Some("Camera full frame with a name strap.".into());
        scene.canvas.background.color = Some("#0b0b0e".into());
        let camera = create_camera_element(|el| {
            el.base.name = "Camera".into();
            el.base.frame = SceneFrame::new(0.0, 0.0, SCENE_WIDTH, SCENE_HEIGHT);
            el.radius = 0.0;
            el.base.z_index = 1;
        });
        scene.elements.push(SceneElement::Camera(camera));
        let strap = create_shape_element(|el| {
            el.base.name = "Strap".into();
            el.fill = "rgba(8, 8, 10, 0.82)".into();
            el.base.frame = SceneFrame::new(0.0, 840.0, 1080.0, 200.0);
            el.radius = 0.0;
            el.base.z_index = 4;
        });
        scene.elements.push(SceneElement::Shape(strap));
        let speaker = create_text_element(|el| {
            el.base.name = "Speaker".into();
            el.content = "Pastor name".into();
            el.font_size = 52.0;
            el.align = TextAlign::Left;
            el.base.frame = SceneFrame::new(80.0, 880.0, 940.0, 70.0);
            el.base.z_index = 5;
        });
        scene.elements.push(SceneElement::Text(speaker));
        let role = create_text_element(|el| {
            el.base.name = "Role".into();
            el.content = "Role or church".into();
            el.font_size = 32.0;
            el.color = "rgba(255,255,255,0.72)".into();
            el.align = TextAlign::Left;
            el.base.frame = SceneFrame::new(80.0, 950.0, 940.0, 50.0);
            el.base.z_index = 5;
        });
        scene.elements.push(SceneElement::Text(role));
        scenes.push(scene);
    }

    // 4. Live camera
    {
        let mut scene = create_scene("Live camera");
        scene.description = Some("Camera only, full frame.".into());
        scene.canvas.background.color = Some("#000000".into());
        let camera = create_camera_element(|el| {
            el.base.name = "Camera".into();
            el.base.frame = SceneFrame::new(0.0, 0.0, SCENE_WIDTH, SCENE_HEIGHT);
            el.radius = 0.0;
            el.base.z_index = 1;
        });
        scene.elements.push(SceneElement::Camera(camera));
        scenes.push(scene);
    }

    // 5. Scripture display
    {
        let mut scene = gradient_scene(
            "Scripture display",
            "Verse text with its reference.",
            "#0b1220",
            "#1e1b4b",
            200.0,
        );
        scene.elements.push(SceneElement::Text(full_text(
            TextBinding::SlideContent,
            80.0,
            "#ffffff",
        )));
        scene.elements.push(SceneElement::Text(reference_text()));
        scenes.push(scene);
    }

    // 6. Worship lyrics
    {
        let mut scene = create_scene("Worship lyrics");
        scene.description = Some("Large lyric text on a near-black stage.".into());
        scene.canvas.background.color = Some("#07070a".into());
        let lyrics = create_text_element(|el| {
            el.base.name = "Lyrics".into();
            el.binding = Some(TextBinding::SlideContent);
            el.content = "Lyric line".into();
            el.font_size = 104.0;
            el.font_weight = "700".into();
            el.base.frame = SceneFrame::new(180.0, 280.0, 1560.0, 520.0);
            el.base.z_index = 2;
        });
        scene.elements.push(SceneElement::Text(lyrics));
        scenes.push(scene);
    }

    // 7. Announcement
    {
        let mut scene = gradient_scene(
            "Announcement",
            "Event card with title and detail.",
            "#111827",
            "#0b1120",
            135.0,
        );
        let heading = create_text_element(|el| {
            el.base.name = "Heading".into();
            el.content = "Announcement".into();
            el.font_size = 96.0;
            el.font_weight = "700".into();
            el.base.frame = SceneFrame::new(200.0, 360.0, 1520.0, 160.0);
            el.base.z_index = 2;
        });
        scene.elements.push(SceneElement::Text(heading));
        let detail = create_text_element(|el| {
            el.base.name = "Detail".into();
            el.content = "Add the details the congregation needs.".into();
            el.font_size = 40.0;
            el.color = "rgba(255,255,255,0.78)".into();
            el.base.frame = SceneFrame::new(260.0, 560.0, 1400.0, 220.0);
            el.base.z_index = 2;
        });
        scene.elements.push(SceneElement::Text(detail));
        scenes.push(scene);
    }

    // 8. Countdown
    {
        let mut scene = gradient_scene(
            "Countdown",
            "Service starts in, with the time band.",
            "#020617",
            "#111827",
            90.0,
        );
        let label = create_text_element(|el| {
            el.base.name = "Label".into();
            el.content = "Service starts in".into();
            el.font_size = 44.0;
            el.color = "rgba(255,255,255,0.7)".into();
            el.base.frame = SceneFrame::new(560.0, 380.0, 800.0, 80.0);
            el.base.z_index = 2;
        });
        scene.elements.push(SceneElement::Text(label));
        let time = create_text_element(|el| {
            el.base.name = "Time".into();
            el.content = "10:00".into();
            el.font_size = 150.0;
            el.font_weight = "700".into();
            el.base.frame = SceneFrame::new(560.0, 470.0, 800.0, 200.0);
            el.base.z_index = 2;
        });
        scene.elements.push(SceneElement::Text(time));
        scenes.push(scene);
    }

    scenes
}
