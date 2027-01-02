use content::{
    BibleFormatOptions, Color, ContentRecord, ContentWorkspace, HorizontalAlign, ImportPolicy,
    SlideSettingsScope, SlideStyleOverrides, Song, SongUsageAction, TextTransform, VerticalAlign,
};

fn merge_records(
    initial: &[ContentRecord],
    workspace: &mut ContentWorkspace,
) -> Vec<ContentRecord> {
    let delta = workspace.take_pending_changes().expect("pending changes");
    let mut records = initial.to_vec();
    for record in delta.upserts {
        if let Some(position) = records
            .iter()
            .position(|existing| existing.kind == record.kind && existing.id == record.id)
        {
            records[position] = record;
        } else {
            records.push(record);
        }
    }
    records
}

fn reload_with(initial: &[ContentRecord], workspace: &mut ContentWorkspace) -> ContentWorkspace {
    let records = merge_records(initial, workspace);
    ContentWorkspace::from_records(&records).expect("reload records")
}

#[test]
fn slide_settings_are_scoped_and_survive_reload() {
    let mut workspace = ContentWorkspace::seed();
    let initial = workspace
        .take_pending_changes()
        .expect("seed records")
        .upserts;
    let theme_id = workspace.read_model().active_theme_id;
    assert!(!theme_id.is_empty());

    workspace
        .update_slide_settings(
            SlideSettingsScope::Global,
            &SlideStyleOverrides {
                align: Some(HorizontalAlign::Left),
                text_color: Some(Color::rgb(250, 240, 200)),
                ..SlideStyleOverrides::default()
            },
        )
        .expect("global");
    workspace
        .update_slide_settings(
            SlideSettingsScope::Bible,
            &SlideStyleOverrides {
                main_size: Some(150.0),
                vertical_align: Some(VerticalAlign::Top),
                text_transform: Some(TextTransform::Uppercase),
                ..SlideStyleOverrides::default()
            },
        )
        .expect("bible");
    workspace
        .update_slide_settings(
            SlideSettingsScope::Songs,
            &SlideStyleOverrides {
                bold: Some(false),
                ..SlideStyleOverrides::default()
            },
        )
        .expect("songs");

    let model = workspace.read_model();
    assert_eq!(model.slide_styles.global.align, HorizontalAlign::Left);
    assert_eq!(model.slide_styles.bible.main_size, 150.0);
    assert_eq!(model.slide_styles.songs.main_size, 100.0);
    assert!(!model.slide_styles.songs.bold);
    assert_eq!(
        model.slide_styles.bible.text_color,
        Color::rgb(250, 240, 200)
    );
    assert_eq!(model.slide_styles.bible.vertical_align, VerticalAlign::Top);

    let reloaded = reload_with(&initial, &mut workspace);
    let model = reloaded.read_model();
    assert_eq!(model.active_theme_id, theme_id);
    assert_eq!(model.slide_styles.global.align, HorizontalAlign::Left);
    assert_eq!(model.slide_styles.bible.main_size, 150.0);
    assert_eq!(
        model.slide_styles.bible.text_transform,
        TextTransform::Uppercase
    );
    assert!(!model.slide_styles.songs.bold);
}

#[test]
fn song_editor_parser_and_usage_actions_preserve_original_workflow() {
    let raw = "Verse 1\nline one\nline two\nline three\nline four\n\nVerse 2\nline five\nline six\n\nChorus\npraise one\npraise two\npraise three\npraise four";
    let mut song = Song::from_plain_lyrics("Draft Song", "Test Artist", "Test Author", raw);
    assert_eq!(song.artist, "Test Artist");
    assert_eq!(song.authors, vec!["Test Author".to_owned()]);
    assert_eq!(
        song.sections
            .iter()
            .map(|section| section.label.as_str())
            .collect::<Vec<_>>(),
        vec!["Verse 1", "Verse 2", "Chorus"]
    );
    let old_chorus_id = song
        .sections
        .iter()
        .find(|section| section.label == "Chorus")
        .expect("chorus")
        .id
        .clone();
    // Reordering by label preserves section ids and named arrangements.
    song.set_plain_lyrics(
        "Chorus\npraise one\npraise two\npraise three\npraise four\n\nVerse 1\nline one\nline two\nline three\nline four\n\nVerse 2\nline five\nline six",
    )
    .expect("replace lyrics");
    assert_eq!(song.sections[0].label, "Chorus");
    assert_eq!(song.sections[0].id, old_chorus_id);

    let mut workspace = ContentWorkspace::seed();
    workspace
        .save_song_with_usage(song.clone(), SongUsageAction::Service)
        .expect("save and add");
    let model = workspace.read_model();
    let service = model
        .services
        .iter()
        .find(|service| Some(&service.id) == model.selected_service_id.as_ref())
        .expect("selected service");
    assert!(service.items.iter().any(|item| matches!(
        &item.source,
        Some(content::ServiceItemSource::Song { song_id, .. }) if song_id == &song.id
    )));

    workspace
        .use_song(&song.id, SongUsageAction::GoLive)
        .expect("go live");
    assert!(
        workspace
            .read_model()
            .runtime
            .program_state()
            .slide_id
            .is_some()
    );
    let program = workspace
        .presentations()
        .iter()
        .find(|presentation| {
            Some(&presentation.id)
                == workspace
                    .read_model()
                    .runtime
                    .program_state()
                    .presentation_id
                    .as_ref()
        })
        .expect("program presentation");
    // No title slide: top/main/footer band slides only.
    assert_eq!(program.slides.len(), 3);
    let main = program.slides[0]
        .elements
        .iter()
        .find(|element| element.name == "Chorus")
        .expect("main band");
    assert!(matches!(main.kind, content::ElementKind::Text(_)));
}

#[test]
fn bible_search_whole_chapter_parallel_and_live_workflow() {
    let mut workspace = ContentWorkspace::seed();
    workspace
        .select_bible_passage(None, Some("John"), Some(3), None, None)
        .expect("chapter selection");
    workspace
        .set_bible_whole_chapter(true)
        .expect("whole chapter");
    let model = workspace.read_model();
    let verse_count = model.bible.verses.len();
    assert_eq!(verse_count, 36);
    assert!(model.bible.whole_chapter);
    assert_eq!(model.bible.selected_verse, Some(1));
    assert_eq!(model.bible.selected_end_verse, Some(36));

    let other_translation = model
        .bible
        .translations
        .iter()
        .find(|translation| {
            Some(translation.id.as_str()) != model.bible.active_translation_id.as_deref()
        })
        .expect("second translation")
        .id
        .clone();
    workspace
        .set_bible_parallel(true, Some(&other_translation))
        .expect("parallel");
    let model = workspace.read_model();
    assert!(model.bible.parallel_enabled);
    assert_eq!(model.bible.parallel_verses.len(), verse_count);

    workspace
        .set_bible_search("For God so loved")
        .expect("search");
    let model = workspace.read_model();
    assert!(
        model
            .bible
            .search_hits
            .iter()
            .any(|hit| hit.book == "John" && hit.chapter == 3 && hit.verse == 16)
    );

    let presentation_id = workspace
        .use_selected_bible_passage(&BibleFormatOptions::default(), true, true)
        .expect("use passage");
    let presentation = workspace
        .presentations()
        .iter()
        .find(|presentation| presentation.id == presentation_id)
        .expect("bible presentation");
    assert_eq!(presentation.slides.len(), verse_count);
    let model = workspace.read_model();
    let program_state = model.runtime.program_state();
    assert_eq!(
        program_state.presentation_id.as_deref(),
        Some(presentation_id.as_str())
    );
    assert!(program_state.slide_id.is_some());
    let selected_service = workspace
        .read_model()
        .selected_service_id
        .and_then(|id| {
            workspace
                .read_model()
                .services
                .into_iter()
                .find(|service| service.id == id)
        })
        .expect("selected service");
    assert!(selected_service.items.iter().any(|item| matches!(
        &item.source,
        Some(content::ServiceItemSource::Bible { passage })
            if passage.book == "John" && passage.start_verse == 1 && passage.end_verse == 36
    )));

    // Whole-chapter mode can collapse back to a single verse.
    workspace
        .select_bible_passage(None, None, None, Some(16), Some(16))
        .expect("single verse");
    let model = workspace.read_model();
    assert!(!model.bible.whole_chapter);
    assert_eq!(model.bible.verses.len(), 1);
}

#[test]
fn service_templates_hydrate_sources_and_service_operations_work() {
    let mut workspace = ContentWorkspace::seed();
    workspace
        .apply_service_template("template-sunday")
        .expect("apply template");
    let model = workspace.read_model();
    let service = model
        .services
        .iter()
        .find(|service| Some(&service.id) == model.selected_service_id.as_ref())
        .expect("service");
    assert!(
        service
            .items
            .iter()
            .filter(|item| item.kind == content::ServiceItemKind::Song)
            .all(|item| matches!(item.source, Some(content::ServiceItemSource::Song { .. })))
    );
    assert!(
        service
            .items
            .iter()
            .filter(|item| item.kind == content::ServiceItemKind::BiblePassage)
            .all(|item| matches!(item.source, Some(content::ServiceItemSource::Bible { .. })))
    );

    let launchable = service
        .items
        .iter()
        .find(|item| item.kind == content::ServiceItemKind::Song)
        .expect("song item")
        .id
        .clone();
    workspace
        .launch_service_item(Some(&launchable))
        .expect("launch linked song");
    assert!(
        workspace
            .read_model()
            .runtime
            .preview_state()
            .slide_id
            .is_some()
    );

    let item_count = workspace
        .read_model()
        .selected_service_id
        .and_then(|id| {
            workspace
                .read_model()
                .services
                .into_iter()
                .find(|service| service.id == id)
        })
        .expect("service")
        .items
        .len();
    workspace
        .duplicate_service_item(&launchable)
        .expect("duplicate item");
    assert_eq!(
        workspace
            .read_model()
            .selected_service_id
            .and_then(|id| {
                workspace
                    .read_model()
                    .services
                    .into_iter()
                    .find(|service| service.id == id)
            })
            .expect("service")
            .items
            .len(),
        item_count + 1
    );
    let service_count = workspace.read_model().services.len();
    let copy = workspace
        .duplicate_service(
            &workspace
                .read_model()
                .selected_service_id
                .clone()
                .expect("selected"),
        )
        .expect("duplicate service");
    assert_eq!(workspace.read_model().services.len(), service_count + 1);
    assert_eq!(
        workspace.read_model().selected_service_id.as_deref(),
        Some(copy.as_str())
    );
    workspace.clear_service_items().expect("clear");
    let selected = workspace
        .read_model()
        .selected_service_id
        .and_then(|id| {
            workspace
                .read_model()
                .services
                .into_iter()
                .find(|service| service.id == id)
        })
        .expect("service");
    assert!(selected.items.is_empty());
}

#[test]
fn library_file_transfers_round_trip_through_disk() {
    let directory = tempfile::tempdir().expect("tempdir");
    let mut workspace = ContentWorkspace::seed();

    // Native presentation JSON export and import (id collision gets a new id).
    let presentation_count = workspace.read_model().presentations.len();
    let path = directory.path().join("presentation.json");
    workspace
        .export_presentation_to_path("pres-welcome", &path)
        .expect("export presentation");
    assert!(path.exists());
    let imported = workspace
        .import_presentation_from_path(&path)
        .expect("import presentation");
    assert_ne!(imported, "pres-welcome");
    assert_eq!(
        workspace.read_model().presentations.len(),
        presentation_count + 1
    );

    // Song collection.
    let mut song = Song::from_plain_lyrics(
        "Backup Song",
        "Artist",
        "Author",
        "Verse 1\none line\ntwo lines\nthree lines\nfour lines",
    );
    song.id = "song-backup-roundtrip".to_owned();
    workspace.create_song(song).expect("create song");
    let songs_path = directory.path().join("songs.json");
    workspace
        .export_songs_to_path(&songs_path)
        .expect("export songs");
    let mut fresh = ContentWorkspace::seed();
    let (imported, skipped) = fresh
        .import_songs_from_path(&songs_path, ImportPolicy::SkipExisting)
        .expect("import songs");
    assert!(imported >= 1);
    assert!(skipped >= 2);

    // Bible package export and re-install after uninstalling the active one.
    workspace
        .select_bible_translation("bible-eng-asv")
        .expect("select redistributable ASV");
    let active = workspace
        .read_model()
        .bible
        .active_translation_id
        .expect("active translation");
    let bible_path = directory.path().join("bible.json");
    workspace
        .export_bible_translation_to_path(&active, &bible_path)
        .expect("export bible");
    let before = workspace.read_model().bible.translations.len();
    workspace
        .uninstall_bible_translation(&active)
        .expect("uninstall");
    assert_eq!(workspace.read_model().bible.translations.len(), before - 1);
    workspace
        .install_bible_translation_from_path(&bible_path)
        .expect("import bible");
    assert_eq!(workspace.read_model().bible.translations.len(), before);
}
