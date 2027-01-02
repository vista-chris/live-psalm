//! Cross-module Phase 3 workflow tests.

use content::{
    AspectRatio, Background, BibleFormatOptions, Bounds, Color, ContentWorkspace, Display,
    EditorReadModel, ImageFit, ImportPolicy, OutputResolution, OutputRole, SectionKind,
    ServiceItem, Song, SongFilter, TextStyle, Transition, TransitionKind, builtin_themes,
    presentation::HorizontalAlign,
};

fn save_and_reload(workspace: &mut ContentWorkspace) -> ContentWorkspace {
    let changes = workspace.take_pending_changes().expect("changes");
    assert!(changes.deletes.is_empty());
    ContentWorkspace::from_records(&changes.upserts).expect("reload")
}

#[test]
fn editor_workflow_round_trips_through_persistence_records() {
    let mut workspace = ContentWorkspace::seed();
    workspace.create_presentation("Easter").expect("create");
    let id = workspace
        .runtime()
        .preview_state()
        .presentation_id
        .clone()
        .expect("preview");
    // Add elements and formatting.
    workspace
        .edit_open(|editor| {
            let slide_id = editor.active_slide_id().expect("slide").to_owned();
            editor.add_text(
                "He is risen",
                Bounds::new(120.0, 400.0, 1680.0, 300.0),
                TextStyle {
                    font_family: "Inter".to_owned(),
                    font_size: 110.0,
                    color: Color::from_hex("#FFD166").expect("color"),
                    bold: true,
                    align: HorizontalAlign::Center,
                    ..TextStyle::default()
                },
                Some("Headline".to_owned()),
            )?;
            let image = editor.add_image(
                "media/empty-tomb.jpg",
                Bounds::new(600.0, 80.0, 720.0, 300.0),
                ImageFit::Cover,
                "Empty tomb",
            )?;
            let video = editor.add_video(
                "media/easter-loop.mp4",
                Bounds::new(1000.0, 760.0, 500.0, 281.0),
                Some("media/easter-poster.jpg".to_owned()),
            )?;
            editor.select_element(&image, false)?;
            editor.select_element(&video, true)?;
            editor.copy()?;
            editor.paste()?;
            editor.set_slide_background(
                &slide_id,
                Background::Gradient {
                    start: Color::rgb(20, 40, 90),
                    end: Color::rgb(4, 8, 20),
                    angle_degrees: 120.0,
                },
            )?;
            editor.set_slide_transition(
                &slide_id,
                Transition {
                    kind: TransitionKind::SlideLeft,
                    duration_ms: 550,
                },
            )?;
            editor.set_slide_notes(&slide_id, "Pause after the reading.")?;
            editor.duplicate_selected_slides()?;
            editor.undo()?;
            editor.redo()?;
            Ok(())
        })
        .expect("edit");
    let editor_state: EditorReadModel = workspace.read_model().editor;
    assert!(editor_state.undo_len > 0);
    let edited = workspace
        .presentations()
        .iter()
        .find(|presentation| presentation.id == id)
        .expect("presentation")
        .clone();
    assert_eq!(edited.slides.len(), 2);
    assert_eq!(edited.slides[0].elements.len(), 6);
    assert_eq!(edited.slides[1].elements.len(), 6);
    assert_eq!(edited.slides[0].transition.kind, TransitionKind::SlideLeft);

    // Add a second slide through the editor and reorder.
    workspace
        .edit_open(|editor| {
            let first = editor.presentation().slides[0].id.clone();
            let copy = editor.presentation().slides[1].id.clone();
            let second = editor.add_slide()?;
            editor.add_text(
                "Second",
                Bounds::new(160.0, 300.0, 1600.0, 300.0),
                TextStyle::default(),
                None,
            )?;
            editor.reorder_slides(&[second, first, copy])?;
            Ok(())
        })
        .expect("second slide");
    let edited = workspace
        .presentations()
        .iter()
        .find(|presentation| presentation.id == id)
        .expect("presentation")
        .clone();
    assert_eq!(edited.slides.len(), 3);
    assert_eq!(
        edited.slides[0].first_text().expect("text").content,
        "Second"
    );

    // Simulate persistence and reload.
    let restored = save_and_reload(&mut workspace);
    let reloaded = restored
        .presentations()
        .iter()
        .find(|presentation| presentation.id == id)
        .expect("restored presentation");
    assert_eq!(reloaded, &edited);
    assert!(reloaded.slides.iter().any(|slide| {
        slide.elements.iter().any(|element| {
            matches!(
                &element.kind,
                content::ElementKind::Video(video)
                    if video.source == "media/easter-loop.mp4"
                        && video.poster.as_deref() == Some("media/easter-poster.jpg")
            )
        })
    }));
}

#[test]
fn song_bible_service_workflow_launches_into_presentation_workflow() {
    let mut workspace = ContentWorkspace::seed();
    // Song searches and filters.
    workspace.set_song_query("grace");
    let model = workspace.read_model();
    assert_eq!(model.filtered_song_ids.len(), 1);
    assert_eq!(model.filtered_song_ids[0], "song-amazing-grace");
    let filter = SongFilter {
        category: Some("adoration".to_owned()),
        ..SongFilter::default()
    };
    assert_eq!(workspace.find_songs(&filter).len(), 1);
    workspace.set_song_filter(SongFilter::default());

    // Song conversion creates a real presentation and opens it.
    let song_id = "song-amazing-grace".to_owned();
    let converted = workspace
        .convert_song_to_presentation(&song_id, None)
        .expect("convert");
    let presentation = workspace
        .presentations()
        .iter()
        .find(|presentation| presentation.id == converted)
        .expect("converted presentation");
    assert!(presentation.slides.len() > 1);
    assert_eq!(presentation.metadata.title, "Amazing Grace");
    assert_eq!(
        workspace
            .runtime()
            .preview_state()
            .presentation_id
            .as_deref(),
        Some(converted.as_str())
    );

    // Bible passage selection and conversion.
    workspace
        .select_bible_passage(None, Some("John"), Some(3), Some(16), Some(18))
        .expect("select passage");
    assert_eq!(
        workspace.bible().selected_reference().as_deref(),
        Some("John 3:16-18")
    );
    let content = workspace.bible().selected_content().expect("passage");
    assert_eq!(content.verses.len(), 3);
    let options = BibleFormatOptions::default();
    let bible_presentation_id = workspace
        .add_bible_passage_to_presentation(&options)
        .expect("bible presentation");
    let bible_presentation = workspace
        .presentations()
        .iter()
        .find(|presentation| presentation.id == bible_presentation_id)
        .expect("presentation");
    assert!(bible_presentation.metadata.title.contains("John 3:16-18"));
    assert!(
        bible_presentation
            .slides
            .iter()
            .any(|slide| slide.first_text().is_some())
    );

    // Service planning: create, add, reorder, launch.
    let service_id = workspace
        .create_service("Evening Service", Some("template-sunday"))
        .expect("service");
    assert_eq!(workspace.selected_service_id(), Some(service_id.as_str()));
    let service_items = workspace.selected_service().expect("service").items.clone();
    let second = service_items[1].id.clone();
    workspace.move_service_item(&second, 0).expect("move");
    let reordered = workspace.selected_service().expect("service");
    assert_eq!(reordered.items[0].id, second);
    let song_item = ServiceItem::song(song_id.clone(), "Amazing Grace", None);
    let item_id = workspace
        .add_service_item(song_item, None)
        .expect("add item");
    workspace
        .update_service_item(ServiceItem {
            cue: "Worship team".to_owned(),
            duration_minutes: 6,
            ..workspace
                .selected_service()
                .expect("service")
                .items
                .iter()
                .find(|item| item.id == item_id)
                .expect("added item")
                .clone()
        })
        .expect("update item");
    let before = workspace.runtime().preview_state().presentation_id.clone();
    let launch = workspace
        .launch_service_item(Some(&item_id))
        .expect("launch");
    assert!(launch.generated);
    assert_ne!(workspace.runtime().preview_state().presentation_id, before);
    assert!(launch.presentation_id.is_some());

    // Launching an announcement generates a title card.
    let announcement = ServiceItem::new(content::ServiceItemKind::Announcement, "Welcome");
    let announcement_id = workspace
        .add_service_item(announcement, None)
        .expect("announcement");
    let launch = workspace
        .launch_service_item(Some(&announcement_id))
        .expect("launch announcement");
    assert!(launch.generated);
    let generated_id = launch.presentation_id.expect("generated presentation");
    assert!(
        workspace
            .presentations()
            .iter()
            .any(|presentation| presentation.id == generated_id)
    );

    // Service notes are persisted and reload.
    workspace
        .set_service_notes("Doors open at 18:00")
        .expect("notes");
    let restored = save_and_reload(&mut workspace);
    assert_eq!(
        restored
            .services()
            .iter()
            .find(|service| service.id == service_id)
            .expect("service")
            .notes,
        "Doors open at 18:00"
    );
    assert!(
        restored
            .services()
            .iter()
            .find(|service| service.id == service_id)
            .expect("service")
            .items
            .iter()
            .any(|item| item.id == item_id)
    );
}

#[test]
fn preview_program_and_outputs_are_independent_and_consistent() {
    let mut workspace = ContentWorkspace::seed();
    workspace
        .open_presentation("pres-welcome")
        .expect("open welcome");
    workspace.send_preview_to_program().expect("send");
    let program_revision = workspace.runtime().program_state().revision;
    assert_eq!(workspace.runtime().program_state().slide_index, Some(0));
    workspace
        .select_preview_slide(&workspace.presentations()[0].slides[2].id.clone())
        .expect("preview third slide");
    workspace.program_next().expect("next");
    let snapshot = workspace.read_model();
    assert_eq!(snapshot.runtime.program_state().slide_index, Some(1));
    assert_eq!(snapshot.runtime.preview_state().slide_index, Some(2));
    assert!(snapshot.runtime.program_state().revision > program_revision);

    // Two displays: audience fullscreen, stage windowed.
    let audience = Display {
        id: "display-audience".to_owned(),
        name: "Projector".to_owned(),
        width: 1920,
        height: 1080,
        x: 0,
        y: 0,
        scale_factor: Some(1.0),
        primary: true,
        connected: true,
    };
    let stage = Display {
        id: "display-stage".to_owned(),
        name: "Stage monitor".to_owned(),
        width: 1280,
        height: 800,
        x: 1920,
        y: 0,
        scale_factor: Some(1.0),
        primary: false,
        connected: true,
    };
    let events = workspace.refresh_displays(vec![audience.clone(), stage.clone()]);
    assert_eq!(events.len(), 2);
    let audience_assignment = workspace
        .assign_output(
            &audience.id,
            OutputRole::Audience,
            Some(OutputResolution::FULL_HD),
            AspectRatio::Ratio16x9,
            true,
        )
        .expect("assign audience");
    let stage_assignment = workspace
        .assign_output(
            &stage.id,
            OutputRole::Stage,
            None,
            AspectRatio::Native,
            false,
        )
        .expect("assign stage");
    let plans = workspace.output_plans();
    assert_eq!(plans.len(), 2);
    assert!(
        plans
            .iter()
            .all(|plan| { plan.program_revision == workspace.runtime().program_state().revision })
    );
    let stage_plan = plans
        .iter()
        .find(|plan| plan.surface.assignment_id == stage_assignment)
        .expect("stage plan");
    assert_eq!(stage_plan.surface.resolution.width, 1280);
    assert!(matches!(
        &stage_plan.content,
        content::OutputContent::Stage {
            current: Some(_),
            next: Some(_),
            ..
        }
    ));

    // Blackout only changes audience content; stage stays available and is
    // notified that the audience is black.
    workspace.set_program_black(true);
    let plans = workspace.output_plans();
    let audience_plan = plans
        .iter()
        .find(|plan| plan.surface.assignment_id == audience_assignment)
        .expect("audience plan");
    assert!(matches!(
        &audience_plan.content,
        content::OutputContent::Audience {
            black: true,
            slide: Some(_),
            ..
        }
    ));
    assert!(matches!(
        &plans
            .iter()
            .find(|plan| plan.surface.assignment_id == stage_assignment)
            .expect("stage")
            .content,
        content::OutputContent::Stage {
            audience_black: true,
            ..
        }
    ));
    workspace.set_program_black(false);

    // Disconnect the stage display: its plan disappears but the assignment is
    // retained. Reconnecting restores it automatically.
    let events = workspace.refresh_displays(vec![audience.clone()]);
    assert!(
        events
            .iter()
            .any(|event| matches!(event, content::OutputEvent::DisplayDisconnected { .. }))
    );
    assert_eq!(workspace.output_plans().len(), 1);
    let events = workspace.refresh_displays(vec![audience, stage]);
    assert!(
        events
            .iter()
            .any(|event| matches!(event, content::OutputEvent::DisplayRecovered { .. }))
    );
    assert_eq!(workspace.output_plans().len(), 2);
}

#[test]
fn portable_project_import_into_a_fresh_workspace_preserves_content() {
    let mut source = ContentWorkspace::seed();
    source.create_presentation("Portable Deck").expect("create");
    source
        .edit_open(|editor| {
            editor.add_slide()?;
            editor.add_text(
                "Portable text",
                Bounds::new(160.0, 300.0, 1600.0, 300.0),
                TextStyle::default(),
                None,
            )?;
            Ok(())
        })
        .expect("edit");
    // Service references are included and remain valid in the package.
    source
        .select_bible_passage(None, Some("Psalms"), Some(23), Some(1), Some(2))
        .expect("passage");
    let service_id = source
        .create_service("Portable Service", None)
        .expect("service");
    source
        .add_selected_bible_to_service(None)
        .expect("add passage");
    let source_json = source.export_project().expect("export");
    let project: serde_json::Value = serde_json::from_str(&source_json).expect("json");
    assert_eq!(project["format"], "live-psalm-project");
    assert!(
        project["project"]["presentations"]
            .as_array()
            .expect("presentations")
            .iter()
            .any(|presentation| presentation["metadata"]["title"] == "Portable Deck")
    );
    assert!(project["project"]["media"].as_array().is_some());
    assert!(
        project["project"]["bible_references"]
            .as_array()
            .expect("references")
            .iter()
            .any(|reference| reference["passage"]["book"] == "Psalms")
    );

    let mut target = ContentWorkspace::seed();
    let report = target
        .import_project(&source_json, ImportPolicy::SkipExisting)
        .expect("import");
    assert!(report.presentations_imported >= 1);
    assert!(report.services_imported >= 1);
    assert!(
        target
            .presentations()
            .iter()
            .any(|presentation| presentation.metadata.title == "Portable Deck")
    );
    let imported_service = target
        .services()
        .iter()
        .find(|service| service.id == service_id)
        .expect("imported service");
    assert_eq!(imported_service.title, "Portable Service");
    assert!(imported_service.items.iter().any(|item| {
        matches!(
            &item.source,
            Some(content::ServiceItemSource::Bible { passage })
                if passage.book == "Psalms" && passage.start_verse == 1 && passage.end_verse == 2
        )
    }));
    // Importing the same package again with SkipExisting adds nothing twice.
    let count = target.presentations().len();
    let report = target
        .import_project(&source_json, ImportPolicy::SkipExisting)
        .expect("re-import");
    assert_eq!(report.presentations_imported, 0);
    assert_eq!(target.presentations().len(), count);
}

#[test]
fn theme_and_song_import_export_round_trip() {
    let mut workspace = ContentWorkspace::seed();
    let theme_id = workspace
        .create_theme("Easter Gold", "theme-modern-worship")
        .expect("theme");
    let theme = workspace
        .themes()
        .iter()
        .find(|theme| theme.id == theme_id)
        .expect("theme")
        .clone();
    assert!(!theme.builtin);
    let mut song = Song::new("Test Song", vec!["Test Author".to_owned()]);
    song.add_section(SectionKind::Verse, None, "Line one\nLine two");
    workspace.create_song(song.clone()).expect("song");
    let exported = workspace.export_songs().expect("export songs");
    let mut fresh = ContentWorkspace::seed();
    let (imported, skipped) = fresh
        .import_songs(&exported, ImportPolicy::SkipExisting)
        .expect("import songs");
    assert!(imported >= 1);
    // Seed songs already exist by id.
    assert!(skipped >= 2);
    assert!(
        fresh
            .songs()
            .iter()
            .any(|candidate| candidate.id == song.id)
    );
    let presentation = song.to_presentation(&builtin_themes()[0]).expect("convert");
    assert!(!presentation.slides.is_empty());
    let _ = theme;
}
