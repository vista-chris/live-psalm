//! Electron parity tests for Theme presets and per-theme Bible/song slide
//! settings (themeSlideOverrides semantics).

use content::{
    BandPlacement, Color, ContentRecord, ContentWorkspace, LyricAfterMotion,
    LyricMotionEffect, LyricMotionSettings, LyricRevealDirection, SafeAreaMargins, Song,
    SongUsageAction, SlideSettingsScope, SlideStyleOverrides, VerticalAlign, builtin_themes,
};

#[test]
fn builtin_theme_catalog_matches_the_eighteen_electron_presets() {
    let themes = builtin_themes();
    assert_eq!(themes.len(), 18);
    let expected = [
        "Modern Worship",
        "Classic Church",
        "Minimal Dark",
        "Youth Electric",
        "Gold Royalty",
        "Lower Third Badge",
        "Bold Auditorium",
        "Upper Room Warmth",
        "Scripture Editorial",
        "Broadcast Lower 3rd (Sky)",
        "Broadcast Lower 3rd (Gold)",
        "LED Wall Neon",
        "Sermon Teaching Slate",
        "Cathedral Hymn",
        "Sunrise Grace",
        "Acoustic Night",
        "Midnight Prayer",
        "Pure Black (Clean Key)",
    ];
    for name in expected {
        assert!(
            themes.iter().any(|theme| theme.name == name && theme.builtin),
            "missing preset {name}"
        );
    }
    let editorial = themes
        .iter()
        .find(|theme| theme.name == "Scripture Editorial")
        .unwrap();
    assert_eq!(editorial.font_family, "Playfair Display");
    assert_eq!(editorial.font_weight, 600);
    assert!(editorial.background_url.is_some());
}

#[test]
fn section_overrides_are_per_theme_and_switching_restores_them() {
    let mut workspace = ContentWorkspace::seed();
    let modern = workspace.read_model().active_theme_id;
    let classic = workspace
        .read_model()
        .themes
        .iter()
        .find(|theme| theme.name == "Classic Church")
        .unwrap()
        .id
        .clone();

    workspace
        .update_slide_settings(
            SlideSettingsScope::Songs,
            &SlideStyleOverrides {
                main_size: Some(150.0),
                ..SlideStyleOverrides::default()
            },
        )
        .unwrap();
    workspace
        .update_slide_settings(
            SlideSettingsScope::Bible,
            &SlideStyleOverrides {
                main_size: Some(90.0),
                ..SlideStyleOverrides::default()
            },
        )
        .unwrap();
    let model = workspace.read_model();
    assert_eq!(model.slide_styles.songs.main_size, 150.0);
    assert_eq!(model.slide_styles.bible.main_size, 90.0);
    assert!(model.slide_settings.has_override(&modern, SlideSettingsScope::Songs));

    // Another theme has its own defaults and no leaked overrides.
    workspace.set_active_theme(&classic).unwrap();
    let model = workspace.read_model();
    assert_eq!(model.slide_styles.songs.main_size, 100.0);
    assert_eq!(model.slide_styles.bible.main_size, 108.0);
    assert!(!model.slide_settings.has_override(&classic, SlideSettingsScope::Songs));

    // Overrides on Classic are independent from Modern.
    workspace
        .update_slide_settings(
            SlideSettingsScope::Songs,
            &SlideStyleOverrides {
                main_size: Some(130.0),
                ..SlideStyleOverrides::default()
            },
        )
        .unwrap();
    workspace.set_active_theme(&modern).unwrap();
    let model = workspace.read_model();
    assert_eq!(model.slide_styles.songs.main_size, 150.0);
    assert_eq!(model.slide_styles.bible.main_size, 90.0);

    // Reset only the active theme's song override.
    workspace.reset_slide_settings(SlideSettingsScope::Songs);
    let model = workspace.read_model();
    assert_eq!(model.slide_styles.songs.main_size, 100.0);
    assert_eq!(model.slide_styles.bible.main_size, 90.0);
}

#[test]
fn global_slide_settings_edit_the_active_theme_itself() {
    let mut workspace = ContentWorkspace::seed();
    let modern = workspace.read_model().active_theme_id;
    let classic = workspace
        .read_model()
        .themes
        .iter()
        .find(|theme| theme.name == "Classic Church")
        .unwrap()
        .id
        .clone();
    workspace
        .update_slide_settings(
            SlideSettingsScope::Global,
            &SlideStyleOverrides {
                main_size: Some(136.0),
                font_weight: Some(800),
                scrim_opacity: Some(0.7),
                safe_margins: Some(SafeAreaMargins {
                    top: 6.0,
                    right: 7.0,
                    bottom: 8.0,
                    left: 9.0,
                }),
                lyric_motion: Some(LyricMotionSettings {
                    effect: LyricMotionEffect::Words,
                    duration_ms: Some(1440),
                    direction: LyricRevealDirection::Start,
                    after_motion: LyricAfterMotion::None,
                    amount: content::LyricMotionAmount::Subtle,
                    adaptive: true,
                    around_opacity: 35.0,
                }),
                ..SlideStyleOverrides::default()
            },
        )
        .unwrap();
    let model = workspace.read_model();
    let theme = model.themes.iter().find(|theme| theme.id == modern).unwrap();
    assert_eq!(theme.body_size, 136.0);
    assert_eq!(theme.font_weight, 800);
    assert_eq!(theme.scrim_opacity, 0.7);
    assert_eq!(theme.safe_margins.left, 9.0);
    assert_eq!(theme.lyric_motion.effect, LyricMotionEffect::Words);
    assert_eq!(model.slide_styles.global.main_size, 136.0);
    assert_eq!(model.slide_styles.bible.main_size, 108.0);
    assert_eq!(model.slide_styles.bible.font_weight, 800);
    assert_eq!(model.slide_styles.bible.safe_margins.left, 9.0);

    // Switching to another theme selects that theme's defaults; switching back
    // restores the modified Modern Worship theme.
    workspace.set_active_theme(&classic).unwrap();
    let model = workspace.read_model();
    assert_eq!(model.slide_styles.global.main_size, 120.0);
    workspace.set_active_theme(&modern).unwrap();
    assert_eq!(workspace.read_model().slide_styles.global.main_size, 136.0);
}

#[test]
fn song_slide_settings_restyle_live_generated_slides_and_safe_area() {
    use content::{Song, SongUsageAction};

    let raw = "Verse 1\nline one\nline two\nline three\nline four\n\nChorus\npraise one\npraise two\npraise three\npraise four";
    let song = Song::from_plain_lyrics("Restyle Song", "Artist", "Author", raw);
    let mut workspace = ContentWorkspace::seed();
    workspace
        .save_song_with_usage(song.clone(), SongUsageAction::Service)
        .unwrap();
    workspace
        .use_song(&song.id, SongUsageAction::GoLive)
        .unwrap();
    let program_presentation_id = workspace
        .read_model()
        .runtime
        .program_state()
        .presentation_id
        .clone()
        .expect("program presentation");
    workspace
        .update_slide_settings(
            SlideSettingsScope::Songs,
            &SlideStyleOverrides {
                main_size: Some(150.0),
                text_color: Some(Color::rgb(250, 230, 120)),
                safe_margins: Some(SafeAreaMargins {
                    top: 6.0,
                    right: 7.0,
                    bottom: 8.0,
                    left: 10.0,
                }),
                ..SlideStyleOverrides::default()
            },
        )
        .unwrap();
    let model = workspace.read_model();
    let presentation = model
        .presentations
        .iter()
        .find(|presentation| presentation.id == program_presentation_id)
        .expect("generated song presentation");
    let main = presentation
        .slides
        .iter()
        .flat_map(|slide| slide.elements.iter())
        .find(|element| element.name == "Chorus")
        .expect("main lyric band");
    assert!((main.bounds.x - 192.0).abs() < 0.1, "safe area left 10% of 1920");
    assert_eq!(main.bounds.width, 1920.0 - 192.0 - 134.4);
    let content::ElementKind::Text(text) = &main.kind else {
        panic!("main band is text");
    };
    assert_eq!(text.style.font_size, 150.0);
    assert!(text.style.auto_fit, "generated song text must auto-fit long lyrics");
    assert!(text.style.wrap);
    assert_eq!(text.style.color, Color::rgb(250, 230, 120));
    assert_eq!(model.slide_styles.songs.main_size, 150.0);
    // The live Program snapshot and effective theme follow the song scope.
    let program = model.runtime.program_presentation().expect("live snapshot");
    let live_main = program
        .slides
        .iter()
        .flat_map(|slide| slide.elements.iter())
        .find(|element| element.name == "Chorus")
        .expect("live main band");
    assert!((live_main.bounds.x - 192.0).abs() < 0.1);
    assert_eq!(model.runtime.program_theme().safe_margins.left, 10.0);
}

#[test]
fn background_and_safe_area_resets_follow_theme_vs_scope_semantics() {
    use content::{Background, ImageFit};

    let mut workspace = ContentWorkspace::seed();
    let active = workspace.read_model().active_theme_id;
    let original_url = workspace
        .read_model()
        .themes
        .iter()
        .find(|theme| theme.id == active)
        .and_then(|theme| theme.background_url.clone())
        .expect("built-in theme URL");

    // Global background edits mutate the theme and clear the URL when no
    // background is chosen.
    workspace
        .update_slide_settings(
            SlideSettingsScope::Global,
            &SlideStyleOverrides {
                background: Some(Background::Image {
                    source: "/tmp/operator-bg.png".to_owned(),
                    fit: ImageFit::Cover,
                    overlay: None,
                }),
                ..SlideStyleOverrides::default()
            },
        )
        .unwrap();
    let theme = workspace
        .read_model()
        .themes
        .iter()
        .find(|theme| theme.id == active)
        .unwrap()
        .clone();
    assert_eq!(theme.background_url.as_deref(), Some("/tmp/operator-bg.png"));
    assert_eq!(theme.background_type.as_deref(), Some("image"));
    workspace
        .update_slide_settings(
            SlideSettingsScope::Global,
            &SlideStyleOverrides {
                background: Some(Background::Solid {
                    color: Color::rgb(10, 10, 10),
                }),
                ..SlideStyleOverrides::default()
            },
        )
        .unwrap();
    let theme = workspace
        .read_model()
        .themes
        .iter()
        .find(|theme| theme.id == active)
        .unwrap()
        .clone();
    assert!(theme.background_url.is_none());
    assert!(matches!(theme.background, Background::Solid { .. }));

    // A fresh scope override layers onto the theme, and clearing it removes
    // only that theme's scope override without touching the base theme.
    workspace
        .update_slide_settings(
            SlideSettingsScope::Songs,
            &SlideStyleOverrides {
                background: Some(Background::Image {
                    source: "/tmp/song-bg.png".to_owned(),
                    fit: ImageFit::Cover,
                    overlay: None,
                }),
                safe_margins: Some(SafeAreaMargins {
                    top: 8.0,
                    right: 9.0,
                    bottom: 10.0,
                    left: 11.0,
                }),
                ..SlideStyleOverrides::default()
            },
        )
        .unwrap();
    assert!(workspace
        .read_model()
        .slide_settings
        .has_override(&active, SlideSettingsScope::Songs));
    let base_before = workspace
        .read_model()
        .themes
        .iter()
        .find(|theme| theme.id == active)
        .unwrap()
        .clone();
    let songs = workspace.resolved_slide_style(SlideSettingsScope::Songs);
    assert!(matches!(
        songs.background,
        Some(Background::Image { ref source, .. }) if source == "/tmp/song-bg.png"
    ));
    assert_eq!(songs.safe_margins.left, 11.0);
    assert_eq!(base_before.safe_margins.left, 5.0);

    workspace
        .update_slide_settings(
            SlideSettingsScope::Songs,
            &SlideStyleOverrides {
                clear_background: true,
                reset_safe_margins: true,
                ..SlideStyleOverrides::default()
            },
        )
        .unwrap();
    assert!(!workspace
        .read_model()
        .slide_settings
        .has_override(&active, SlideSettingsScope::Songs));
    let songs = workspace.resolved_slide_style(SlideSettingsScope::Songs);
    assert_eq!(songs.safe_margins.left, 5.0);
    assert!(songs.background.is_some());
    let _ = original_url;
}

#[test]
fn speaker_notes_update_active_service_item_and_slides() {
    use content::{Song, SongUsageAction};

    let song = Song::from_plain_lyrics(
        "Notes Song",
        "Artist",
        "Author",
        "Verse 1\nline one\nline two\nline three\nline four",
    );
    let mut workspace = ContentWorkspace::seed();
    workspace
        .save_song_with_usage(song.clone(), SongUsageAction::Service)
        .unwrap();
    workspace
        .use_song(&song.id, SongUsageAction::GoLive)
        .unwrap();
    workspace
        .update_preview_slide_content(None, None, None, Some("Cue the second verse".to_owned()))
        .unwrap();
    let model = workspace.read_model();
    let service = model
        .services
        .iter()
        .find(|service| Some(&service.id) == model.selected_service_id.as_ref())
        .unwrap();
    let item = service
        .items
        .iter()
        .find(|item| Some(&item.id) == model.selected_item_id.as_ref())
        .unwrap();
    assert_eq!(item.notes, "Cue the second verse");
    let presentation_id = model
        .runtime
        .program_state()
        .presentation_id
        .clone()
        .expect("program presentation");
    let presentation = model
        .presentations
        .iter()
        .find(|presentation| presentation.id == presentation_id)
        .unwrap();
    assert!(presentation
        .slides
        .iter()
        .all(|slide| slide.notes == "Cue the second verse"));
}

#[test]
fn grouped_band_placement_clusters_bands_around_main_and_honours_vertical_align() {
    use content::{BandPlacement, Song, SongUsageAction, VerticalAlign};

    let song = Song::from_plain_lyrics(
        "Grouped Bands",
        "Artist",
        "Author",
        "Verse 1\nline one\nline two\n\nChorus\npraise one\npraise two",
    );
    let mut workspace = ContentWorkspace::seed();
    workspace
        .save_song_with_usage(song.clone(), SongUsageAction::Service)
        .unwrap();
    workspace
        .use_song(&song.id, SongUsageAction::GoLive)
        .unwrap();
    let presentation_id = workspace
        .read_model()
        .runtime
        .program_state()
        .presentation_id
        .clone()
        .expect("program presentation");

    let bounds_for = |workspace: &ContentWorkspace, name: &str| {
        let model = workspace.read_model();
        let presentation = model
            .presentations
            .iter()
            .find(|presentation| presentation.id == presentation_id)
            .expect("generated song presentation");
        presentation
            .slides
            .iter()
            .flat_map(|slide| slide.elements.iter())
            .find(|element| element.name == name)
            .map(|element| element.bounds.clone())
            .expect("named band")
    };

    // Edges (default): top band sits at the safe top, main fills the middle.
    workspace
        .update_slide_settings(
            SlideSettingsScope::Songs,
            &SlideStyleOverrides {
                band_placement: Some(BandPlacement::Edges),
                vertical_align: Some(VerticalAlign::Middle),
                ..SlideStyleOverrides::default()
            },
        )
        .unwrap();
    let edge_top = bounds_for(&workspace, "Song title");
    let edge_bottom = bounds_for(&workspace, "Song footer");
    let edge_main = bounds_for(&workspace, "Chorus");
    assert!((edge_top.y - 54.0).abs() < 0.1, "edge top y = {}", edge_top.y);
    assert!((edge_top.y + edge_top.height + 8.0 - edge_main.y).abs() < 0.1);
    assert!(
        (edge_main.y + edge_main.height + 8.0 - edge_bottom.y).abs() < 0.1,
        "screen-edge layout should hug the main box with a small gap"
    );
    assert!(
        edge_main.height > 700.0,
        "main section should use most of the safe height, got {}",
        edge_main.height
    );

    workspace
        .update_slide_settings(
            SlideSettingsScope::Songs,
            &SlideStyleOverrides {
                band_placement: Some(BandPlacement::Grouped),
                vertical_align: Some(VerticalAlign::Middle),
                ..SlideStyleOverrides::default()
            },
        )
        .unwrap();
    let grouped_top = bounds_for(&workspace, "Song title");
    let grouped_main = bounds_for(&workspace, "Chorus");
    let grouped_bottom = bounds_for(&workspace, "Song footer");
    assert!(
        grouped_top.y > edge_top.y + 100.0,
        "grouped top band should move in from the safe-area edge toward the main text"
    );
    assert!((grouped_main.y - (grouped_top.y + grouped_top.height + 18.0)).abs() < 0.1);
    assert!(
        (grouped_bottom.y - (grouped_main.y + grouped_main.height + 18.0)).abs() < 0.1
    );

    // Grouped stack alignment follows mainVerticalAlign (top/center/bottom).
    workspace
        .update_slide_settings(
            SlideSettingsScope::Songs,
            &SlideStyleOverrides {
                vertical_align: Some(VerticalAlign::Top),
                ..SlideStyleOverrides::default()
            },
        )
        .unwrap();
    let top_aligned = bounds_for(&workspace, "Song title");
    assert!((top_aligned.y - 54.0).abs() < 0.1, "top aligned y = {}", top_aligned.y);

    workspace
        .update_slide_settings(
            SlideSettingsScope::Songs,
            &SlideStyleOverrides {
                vertical_align: Some(VerticalAlign::Bottom),
                ..SlideStyleOverrides::default()
            },
        )
        .unwrap();
    let bottom_aligned = bounds_for(&workspace, "Song footer");
    assert!((bottom_aligned.y + bottom_aligned.height - (1080.0 - 54.0)).abs() < 0.1);
}

#[test]
fn generated_content_styles_enable_auto_fit_for_every_band() {
    let workspace = ContentWorkspace::seed();
    let model = workspace.read_model();
    for style in [
        &model.slide_styles.global,
        &model.slide_styles.bible,
        &model.slide_styles.songs,
    ] {
        for text_style in [
            style.main_text_style(),
            style.top_band_style(),
            style.bottom_band_style(),
        ] {
            assert!(text_style.auto_fit);
            assert!(text_style.wrap);
        }
    }
}

#[test]
fn grouped_band_placement_applies_to_new_generated_content_and_survives_reload() {
    let mut workspace = ContentWorkspace::seed();
    let mut records: Vec<ContentRecord> = workspace
        .take_pending_changes()
        .expect("seed records")
        .upserts;
    workspace
        .update_slide_settings(
            SlideSettingsScope::Songs,
            &SlideStyleOverrides {
                band_placement: Some(BandPlacement::Grouped),
                vertical_align: Some(VerticalAlign::Middle),
                ..SlideStyleOverrides::default()
            },
        )
        .unwrap();
    workspace
        .update_slide_settings(
            SlideSettingsScope::Bible,
            &SlideStyleOverrides {
                band_placement: Some(BandPlacement::Grouped),
                vertical_align: Some(VerticalAlign::Middle),
                ..SlideStyleOverrides::default()
            },
        )
        .unwrap();

    let song = Song::from_plain_lyrics(
        "Grouped New Song",
        "Artist",
        "Author",
        "Verse 1\nline one\nline two\n\nChorus\npraise one\npraise two",
    );
    workspace
        .save_song_with_usage(song.clone(), SongUsageAction::Library)
        .unwrap();
    let song_presentation = workspace
        .convert_song_to_presentation(&song.id, None)
        .expect("new song presentation");
    let bible_presentation = workspace
        .create_bible_presentation_for_passage("John", 3, 16, Some(16))
        .expect("new bible presentation");

    let grouped_bounds = |workspace: &ContentWorkspace, presentation_id: &str, main_name: &str| {
        let model = workspace.read_model();
        let presentation = model
            .presentations
            .iter()
            .find(|presentation| presentation.id == presentation_id)
            .expect("generated presentation");
        let slide = presentation
            .slides
            .iter()
            .find(|slide| slide.elements.iter().any(|element| element.name == main_name))
            .expect("slide containing main band");
        let top = slide
            .elements
            .iter()
            .find(|element| {
                matches!(
                    element.name.to_ascii_lowercase().as_str(),
                    "song title" | "scripture reference"
                )
            })
            .expect("top band");
        let main = slide
            .elements
            .iter()
            .find(|element| element.name == main_name)
            .expect("main band");
        let bottom = slide
            .elements
            .iter()
            .find(|element| {
                matches!(
                    element.name.to_ascii_lowercase().as_str(),
                    "song footer" | "translation"
                )
            })
            .expect("bottom band");
        (top.bounds.clone(), main.bounds.clone(), bottom.bounds.clone())
    };

    let song_bounds = grouped_bounds(&workspace, &song_presentation, "Chorus");
    assert!(
        song_bounds.0.y > 154.0,
        "newly generated song top band should be grouped, y={}",
        song_bounds.0.y
    );
    assert!((song_bounds.1.y - (song_bounds.0.y + song_bounds.0.height + 18.0)).abs() < 0.1);
    assert!((song_bounds.2.y - (song_bounds.1.y + song_bounds.1.height + 18.0)).abs() < 0.1);

    let bible_bounds = grouped_bounds(&workspace, &bible_presentation, "John 3:16");
    assert!(
        bible_bounds.0.y > 100.0,
        "newly generated Bible top band should be grouped, y={}",
        bible_bounds.0.y
    );
    assert!((bible_bounds.1.y - (bible_bounds.0.y + bible_bounds.0.height + 18.0)).abs() < 0.1);

    // Persist and reload: generated slide geometry and scoped placement survive.
    let delta = workspace.take_pending_changes().expect("pending changes");
    for (kind, id) in delta.deletes {
        records.retain(|record| !(record.kind == kind && record.id == id));
    }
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
    let mut reloaded = ContentWorkspace::from_records(&records).expect("reload");
    let reloaded_song = grouped_bounds(&reloaded, &song_presentation, "Chorus");
    assert!((reloaded_song.0.y - song_bounds.0.y).abs() < 0.1);
    let model = reloaded.read_model();
    assert_eq!(
        model.slide_styles.songs.band_placement,
        BandPlacement::Grouped
    );
    assert_eq!(
        model.slide_styles.bible.band_placement,
        BandPlacement::Grouped
    );
    // Switching themes keeps each theme's settings independent: Classic
    // Church has no custom placement yet, so generated slides return to the
    // default screen-edge bands.
    let classic = model
        .themes
        .iter()
        .find(|theme| theme.name == "Classic Church")
        .expect("classic theme")
        .id
        .clone();
    reloaded.set_active_theme(&classic).unwrap();
    let classic_model = reloaded.read_model();
    assert_eq!(
        classic_model.slide_styles.songs.band_placement,
        BandPlacement::Edges
    );
    let switched_song = grouped_bounds(&reloaded, &song_presentation, "Chorus");
    assert!(
        (switched_song.0.y - 54.0).abs() < 0.1,
        "unconfigured theme should use edge placement, y={}",
        switched_song.0.y
    );
}


#[test]
fn global_font_family_and_italic_apply_to_existing_presentations() {
    let mut workspace = ContentWorkspace::seed();
    workspace
        .update_slide_settings(
            SlideSettingsScope::Global,
            &SlideStyleOverrides {
                font_family: Some("Playfair Display".to_owned()),
                italic: Some(true),
                ..SlideStyleOverrides::default()
            },
        )
        .unwrap();
    let model = workspace.read_model();
    let theme = model
        .themes
        .iter()
        .find(|theme| theme.id == model.active_theme_id)
        .expect("active theme");
    assert_eq!(theme.font_family, "Playfair Display");
    assert!(theme.italic);
    let welcome = model
        .presentations
        .iter()
        .find(|presentation| presentation.id == "pres-welcome")
        .expect("seed presentation");
    let text_elements: Vec<_> = welcome
        .slides
        .iter()
        .flat_map(|slide| slide.elements.iter())
        .filter(|element| element.is_text())
        .collect();
    assert!(!text_elements.is_empty());
    for element in text_elements {
        let content::ElementKind::Text(text) = &element.kind else {
            continue;
        };
        assert_eq!(
            text.style.font_family, "Playfair Display",
            "global font change should update existing standard slides"
        );
        assert!(text.style.italic, "global italic toggle should update existing standard slides");
    }
}
