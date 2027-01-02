//! Phase 4 presentation editor, layout, shape/effect model and export tests.

use content::{
    Background, BorderStyle, Bounds, Color, ContentWorkspace, ElementAlignment, ElementKind,
    ImageCrop, ImageEffectsPatch, ImageFit, ShapeGradient, ShapeKind, ShapePatch, ShadowStyle,
    TextStylePatch, VideoEffectsPatch,
};

fn reload(workspace: &mut ContentWorkspace) -> ContentWorkspace {
    let changes = workspace.take_pending_changes().expect("pending changes");
    ContentWorkspace::from_records(&changes.upserts).expect("reload workspace")
}

#[test]
fn layouts_shapes_effects_transforms_groups_align_and_reload() {
    let mut workspace = ContentWorkspace::seed();
    workspace
        .create_presentation("Phase 4 editor")
        .expect("create presentation");
    workspace
        .edit_open(|editor| {
            let theme = content::builtin_themes()[0].clone();
            // Apply a layout replacing the initial slide contents.
            let count = editor.apply_layout("title", &theme, true)?;
            assert_eq!(count, 3);
            let slide = editor.active_slide().expect("slide").clone();
            assert_eq!(slide.elements.len(), 3);
            assert!(slide.elements.iter().any(|el| matches!(el.kind, ElementKind::Shape(_))));

            let text_id = slide
                .elements
                .iter()
                .find(|el| matches!(el.kind, ElementKind::Text(_)))
                .expect("layout text")
                .id
                .clone();
            editor.update_text_style(
                &text_id,
                TextStylePatch {
                    strikethrough: Some(true),
                    background_color: Some(Some(Color::rgb(10, 20, 30))),
                    background_opacity: Some(0.75),
                    padding: Some(24.0),
                    auto_fit: Some(true),
                    radius: Some(12.0),
                    text_transform: Some(content::slide_settings::TextTransform::Uppercase),
                    ..TextStylePatch::default()
                },
            )?;

            let shape_id = editor.add_shape(
                ShapeKind::Ellipse,
                Bounds::new(300.0, 200.0, 500.0, 400.0),
                Color::rgb(220, 40, 80),
                Some("Badge".to_owned()),
            )?;
            editor.update_shape(
                &shape_id,
                ShapePatch {
                    shape: Some(ShapeKind::Star),
                    fill: Some(Color::rgb(250, 190, 40)),
                    gradient: Some(ShapeGradient {
                        enabled: true,
                        from: Color::rgb(250, 190, 40),
                        to: Color::rgb(240, 80, 40),
                        angle_degrees: 45.0,
                    }),
                    border_color: Some(Color::rgb(255, 255, 255)),
                    border_width: Some(6.0),
                    border_style: Some(BorderStyle::Dashed),
                    radius: Some(20.0),
                    shadow: Some(ShadowStyle {
                        enabled: true,
                        color: Color::rgba(0, 0, 0, 180),
                        blur: 24.0,
                        offset_x: 6.0,
                        offset_y: 10.0,
                    }),
                },
            )?;

            let image_id = editor.add_image(
                "media/photo.jpg",
                Bounds::new(700.0, 200.0, 600.0, 500.0),
                ImageFit::Cover,
                "Photo",
            )?;
            editor.update_image_effects(
                &image_id,
                ImageEffectsPatch {
                    crop: Some(ImageCrop {
                        top: 5.0,
                        right: 10.0,
                        bottom: 15.0,
                        left: 20.0,
                    }),
                    radius: Some(30.0),
                    border_color: Some(Color::rgb(255, 255, 0)),
                    border_width: Some(4.0),
                    border_style: Some(BorderStyle::Dotted),
                    shadow: Some(ShadowStyle {
                        enabled: true,
                        ..ShadowStyle::default()
                    }),
                    lock_aspect: Some(false),
                },
            )?;

            let video_id = editor.add_video(
                "media/clip.mp4",
                Bounds::new(100.0, 600.0, 500.0, 280.0),
                Some("media/poster.jpg".to_owned()),
            )?;
            editor.update_video_effects(
                &video_id,
                VideoEffectsPatch {
                    fit: Some(ImageFit::Contain),
                    radius: Some(18.0),
                    border_width: Some(3.0),
                    border_style: Some(BorderStyle::Dashed),
                    volume: Some(0.5),
                    start_ms: Some(1200),
                    ..VideoEffectsPatch::default()
                },
            )?;

            // Geometry, rotation, opacity, ordering, grouping, alignment,
            // duplication and renaming.
            editor.set_element_transform(
                &shape_id,
                Some(Bounds::new(1200.0, 520.0, 300.0, 300.0)),
                Some(25.0),
                Some(0.85),
            )?;
            editor.set_element_name(&shape_id, "Star badge")?;
            editor.select_element(&shape_id, false)?;
            editor.select_element(&image_id, true)?;
            assert!(editor.group_selected_elements()?.starts_with("group-"));
            editor.align_selected_elements(ElementAlignment::Top)?;
            editor.reorder_element(&shape_id, 0)?;
            assert_eq!(editor.active_slide().expect("slide").elements[0].id, shape_id);
            let before_dup = editor.active_slide().expect("slide").elements.len();
            assert_eq!(editor.duplicate_selected_elements()?.len(), 2);
            assert_eq!(
                editor.active_slide().expect("slide").elements.len(),
                before_dup + 2
            );
            assert_eq!(editor.ungroup_selected_elements()?, 2);

            // Slide background variety.
            let slide_id = editor.active_slide_id().expect("slide").to_owned();
            editor.set_slide_background(
                &slide_id,
                Background::Gradient {
                    start: Color::rgb(15, 23, 42),
                    end: Color::rgb(2, 6, 23),
                    angle_degrees: 135.0,
                },
            )?;
            Ok(())
        })
        .expect("edit presentation");
    let id = workspace
        .read_model()
        .editor
        .presentation_id
        .expect("editor id");
    let exported = workspace.export_presentation(&id).expect("export json");
    assert!(exported.contains("\"star\""));
    assert!(exported.contains("\"group_id\""));

    let reloaded = reload(&mut workspace);
    let model = reloaded.read_model();
    let presentation = model
        .presentations
        .iter()
        .find(|presentation| presentation.id == id)
        .expect("reloaded presentation");
    let slide = &presentation.slides[0];
    assert!(matches!(
        slide.background,
        Background::Gradient { .. }
    ));
    assert!(slide.elements.iter().any(|element| {
        matches!(
            &element.kind,
            ElementKind::Shape(shape)
                if shape.shape == ShapeKind::Star
                    && shape.gradient.enabled
                    && shape.border_style == BorderStyle::Dashed
                    && shape.shadow.enabled
        ) && element.name == "Star badge"
            && (element.rotation_degrees - 25.0).abs() < 0.01
            && (element.opacity - 0.85).abs() < 0.01
    }));
    assert!(slide.elements.iter().any(|element| {
        matches!(
            &element.kind,
            ElementKind::Image(image)
                if image.crop.left == 20.0
                    && image.radius == 30.0
                    && image.border_style == BorderStyle::Dotted
                    && !image.lock_aspect
        )
    }));
    assert!(slide.elements.iter().any(|element| {
        matches!(
            &element.kind,
            ElementKind::Text(text)
                if text.style.strikethrough
                    && text.style.auto_fit
                    && text.style.background_color == Some(Color::rgb(10, 20, 30))
                    && text.style.background_opacity == 0.75
        )
    }));
    assert!(slide.elements.iter().any(|element| {
        matches!(
            &element.kind,
            ElementKind::Video(video)
                if video.fit == ImageFit::Contain
                    && video.volume == 0.5
                    && video.start_ms == 1200
        )
    }));
}

#[test]
fn presentation_json_export_import_round_trips_shape_and_group_fields() {
    let directory = tempfile::tempdir().expect("tempdir");
    let mut workspace = ContentWorkspace::seed();
    workspace
        .create_presentation("Round trip")
        .expect("create presentation");
    let id = workspace
        .edit_open(|editor| {
            let first = editor.add_shape(
                ShapeKind::Arrow,
                Bounds::new(100.0, 100.0, 400.0, 100.0),
                Color::rgb(30, 200, 120),
                Some("Arrow".to_owned()),
            )?;
            let second = editor.add_text(
                "Grouped text",
                Bounds::new(100.0, 240.0, 600.0, 120.0),
                content::TextStyle::default(),
                Some("Caption".to_owned()),
            )?;
            editor.select_element(&first, false)?;
            editor.select_element(&second, true)?;
            editor.group_selected_elements()?;
            Ok(editor.presentation().id.clone())
        })
        .expect("edit");
    let path = directory.path().join("presentation.json");
    workspace
        .export_presentation_to_path(&id, &path)
        .expect("export json");

    let mut fresh = ContentWorkspace::seed();
    let imported_id = fresh
        .import_presentation_from_path(&path)
        .expect("import json");
    let presentation = fresh
        .presentations()
        .iter()
        .find(|presentation| presentation.id == imported_id)
        .expect("imported presentation");
    let slide = &presentation.slides[0];
    let arrow = slide
        .elements
        .iter()
        .find(|element| element.name == "Arrow")
        .expect("arrow");
    assert!(matches!(
        &arrow.kind,
        ElementKind::Shape(shape) if shape.shape == ShapeKind::Arrow
    ));
    let grouped: Vec<_> = slide
        .elements
        .iter()
        .filter(|element| element.group_id.is_some())
        .collect();
    assert_eq!(grouped.len(), 2);
}
