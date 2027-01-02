//! Phase 3 worship-management workflow tests: manifest-driven Bible
//! packaging, local package import/export/uninstall, service scheduling,
//! theme editing and native presentation transfer, including persistence.

use content::{
    BibleCatalogStatus, BibleTranslation, Color, ContentError, ContentRecord, ContentWorkspace,
    ServiceItemKind, SlideSettingsScope, SlideStyleOverrides, Theme, Background,
    bible_catalog,
};
use content::bible::{
    BIBLE_FORMAT, BIBLE_FORMAT_VERSION, BibleBook, BibleChapter, BibleTranslationFile, BibleVerse,
    TranslationLicense,
};
use content::service::{ServiceTemplate, ServiceTemplateItem};

fn seed_records(workspace: &mut ContentWorkspace) -> Vec<ContentRecord> {
    workspace.take_pending_changes().expect("seed records").upserts
}

fn merge_records(initial: &[ContentRecord], workspace: &mut ContentWorkspace) -> Vec<ContentRecord> {
    let delta = workspace.take_pending_changes().expect("pending changes");
    let mut records = initial.to_vec();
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
    records
}

fn reload_with(initial: &[ContentRecord], workspace: &mut ContentWorkspace) -> ContentWorkspace {
    let records = merge_records(initial, workspace);
    ContentWorkspace::from_records(&records).expect("reload records")
}

fn local_package_json(id: &str, abbreviation: &str, name: &str, redistributable: bool) -> String {
    let translation = BibleTranslation {
        id: id.to_owned(),
        abbreviation: abbreviation.to_owned(),
        name: name.to_owned(),
        language: "English".to_owned(),
        license: TranslationLicense {
            name: if redistributable {
                "Public Domain".to_owned()
            } else {
                "Local licensed copy".to_owned()
            },
            public_domain: redistributable,
            redistribution_allowed: redistributable,
            attribution: "Test rights holder".to_owned(),
            source_url: String::new(),
            notes: if redistributable {
                String::new()
            } else {
                "Not for redistribution.".to_owned()
            },
        },
        complete: false,
        books: vec![BibleBook {
            name: "John".to_owned(),
            chapters: vec![BibleChapter {
                number: 3,
                verses: vec![BibleVerse {
                    number: 16,
                    text: "For God so loved the world.".to_owned(),
                }],
            }],
        }],
    };
    serde_json::to_string(&BibleTranslationFile {
        format: BIBLE_FORMAT.to_owned(),
        format_version: BIBLE_FORMAT_VERSION,
        exported_at: "2026-12-31T00:00:00Z".to_owned(),
        translation,
    })
    .expect("package json")
}

#[test]
fn bible_catalog_packaging_and_local_package_lifecycle_survive_reload() {
    let directory = tempfile::tempdir().expect("tempdir");
    let mut workspace = ContentWorkspace::seed();
    let initial = seed_records(&mut workspace);

    let model = workspace.read_model();
    assert_eq!(model.bible.catalog.len(), 14);
    assert_eq!(bible_catalog().len(), 14);
    let catalog_ids: Vec<&str> = model
        .bible
        .catalog
        .iter()
        .map(|entry| entry.id.as_str())
        .collect();
    for id in [
        "bible-swahili-suv",
        "bible-swahili-rsuv",
        "bible-eng-amp",
        "bible-eng-niv",
        "bible-eng-nkjv",
        "bible-eng-esv",
        "bible-eng-nlt",
        "bible-eng-kjv",
        "bible-eng-nasb",
        "bible-eng-tpt",
        "bible-eng-gnt",
        "bible-eng-asv",
        "bible-eng-rsv",
        "bible-eng-tlb",
    ] {
        assert!(catalog_ids.contains(&id), "missing catalogue entry {id}");
    }
    let asv = model
        .bible
        .catalog
        .iter()
        .find(|entry| entry.id == "bible-eng-asv")
        .expect("ASV catalogue entry");
    assert_eq!(asv.status, BibleCatalogStatus::Bundled);
    assert!(asv.bundled());
    assert!(asv.redistributable());
    let niv = model
        .bible
        .catalog
        .iter()
        .find(|entry| entry.id == "bible-eng-niv")
        .expect("NIV catalogue entry");
    assert_eq!(niv.status, BibleCatalogStatus::Bundled);
    assert!(niv.bundled());
    assert!(!niv.redistributable());
    assert!(!niv.license.attribution.is_empty());

    // Seed preinstalls the complete 14-translation Electron manifest set
    // (12 English plus 2 Swahili), all available offline by default.
    assert_eq!(model.bible.translations.len(), 14);
    let summaries: Vec<_> = model
        .bible
        .translations
        .iter()
        .map(|translation| (translation.id.as_str(), translation))
        .collect();
    for (id, summary) in &summaries {
        assert!(summary.bundled, "{id} must be marked bundled");
        assert!(summary.complete);
        if *id == "bible-eng-asv" {
            assert!(summary.redistributable);
            assert!(summary.public_domain);
        } else {
            assert!(!summary.redistributable, "{id} export must stay licence-gated");
        }
    }
    for id in [
        "bible-swahili-suv",
        "bible-swahili-rsuv",
        "bible-eng-amp",
        "bible-eng-niv",
        "bible-eng-nkjv",
        "bible-eng-esv",
        "bible-eng-nlt",
        "bible-eng-kjv",
        "bible-eng-nasb",
        "bible-eng-tpt",
        "bible-eng-gnt",
        "bible-eng-asv",
        "bible-eng-rsv",
        "bible-eng-tlb",
    ] {
        assert!(summaries.iter().any(|(summary_id, _)| *summary_id == id));
    }
    assert_eq!(model.bible.active_abbreviation, "NKJV");

    // Restricted bundled translations gate project/package export while
    // remaining fully usable offline.
    assert!(matches!(
        workspace.export_bible_translation("bible-eng-niv"),
        Err(ContentError::License(_))
    ));
    let blocked_path = directory.path().join("blocked-niv.json");
    assert!(matches!(
        workspace.export_bible_translation_to_path("bible-eng-niv", &blocked_path),
        Err(ContentError::License(_))
    ));
    assert!(!blocked_path.exists());

    // Reinstalling an already installed bundled translation reports a conflict.
    assert!(matches!(
        workspace.install_bundled_bible_translation("bible-eng-amp"),
        Err(ContentError::Conflict(_))
    ));

    // Select NIV and verify passage selection uses it.
    workspace
        .select_bible_translation("bible-eng-niv")
        .expect("select NIV");
    workspace
        .select_bible_passage(None, Some("John"), Some(3), Some(16), Some(16))
        .expect("select John 3:16");
    let model = workspace.read_model();
    assert_eq!(model.bible.active_abbreviation, "NIV");
    assert!(!model.bible.redistributable);
    assert_eq!(model.bible.verses.len(), 1);

    // Uninstalling a bundled translation is allowed while others remain, and
    // the bundled restore path reinstalls it with the same id.
    workspace
        .uninstall_bible_translation("bible-eng-asv")
        .expect("uninstall ASV");
    assert_eq!(workspace.read_model().bible.translations.len(), 13);
    assert!(
        workspace
            .read_model()
            .bible
            .translations
            .iter()
            .all(|translation| translation.id != "bible-eng-asv")
    );
    workspace
        .install_bundled_bible_translation("bible-eng-asv")
        .expect("restore bundled ASV");
    let restored = workspace
        .read_model()
        .bible
        .translations
        .into_iter()
        .find(|translation| translation.id == "bible-eng-asv")
        .expect("ASV restored");
    assert!(restored.bundled);
    assert!(restored.complete);
    assert!(restored.redistributable);

    // Export the redistributable ASV package to disk; a custom redistributable
    // package can be installed and exported as well.
    let asv_path = directory.path().join("asv.json");
    workspace
        .export_bible_translation_to_path("bible-eng-asv", &asv_path)
        .expect("export ASV");
    assert!(asv_path.is_file());
    let custom_json = local_package_json(
        "bible-eng-custom",
        "CUS",
        "Custom Open Bible",
        true,
    );
    workspace
        .install_bible_translation(&custom_json)
        .expect("install custom");
    let custom_path = directory.path().join("custom.json");
    workspace
        .export_bible_translation_to_path("bible-eng-custom", &custom_path)
        .expect("export custom");
    assert!(custom_path.is_file());
    assert!(matches!(
        workspace.install_bible_translation(&custom_json),
        Err(ContentError::Conflict(_))
    ));

    workspace
        .select_bible_translation("bible-eng-niv")
        .expect("select NIV again");
    workspace
        .select_bible_passage(None, Some("John"), Some(3), Some(16), Some(16))
        .expect("select NIV John 3:16");

    // Reloading from persisted records keeps the custom translations, active
    // selection and catalogue status without duplicating entries.
    let mut reloaded = reload_with(&initial, &mut workspace);
    let model = reloaded.read_model();
    assert_eq!(model.bible.catalog.len(), 14);
    assert_eq!(model.bible.translations.len(), 15);
    assert_eq!(model.bible.active_translation_id.as_deref(), Some("bible-eng-niv"));
    assert_eq!(model.bible.verses.len(), 1);
    let reloaded_niv = model
        .bible
        .translations
        .iter()
        .find(|translation| translation.id == "bible-eng-niv")
        .expect("reloaded NIV");
    assert!(reloaded_niv.bundled);
    assert!(!reloaded_niv.redistributable);
    let reloaded_asv = model
        .bible
        .translations
        .iter()
        .find(|translation| translation.id == "bible-eng-asv")
        .expect("reloaded ASV");
    assert!(reloaded_asv.bundled);
    // Uninstalling the imported custom package removes it durably as well.
    reloaded
        .uninstall_bible_translation("bible-eng-custom")
        .expect("uninstall custom");
    let after_uninstall = reload_with(&initial, &mut reloaded);
    assert!(after_uninstall
        .read_model()
        .bible
        .translations
        .iter()
        .all(|translation| translation.id != "bible-eng-custom"));
}

#[test]
fn service_scheduling_templates_notes_and_theme_edits_survive_reload() {
    let mut workspace = ContentWorkspace::seed();
    let initial = seed_records(&mut workspace);

    // Create a service from a template and update its schedule, title and
    // notes the way the Service manager persists them.
    let service_id = workspace
        .create_service("Midweek Prayer", Some("template-sunday"))
        .expect("create service");
    workspace
        .update_service_meta(
            "Midweek Prayer".to_owned(),
            Some("2026-12-31 19:00".to_owned()),
        )
        .expect("set schedule");
    workspace
        .update_service_meta(
            "Midweek Prayer & Praise".to_owned(),
            Some("2026-12-31 19:00".to_owned()),
        )
        .expect("rename preserving schedule");
    workspace
        .set_service_notes("Doors open at 18:30 · Prayer room upstairs")
        .expect("notes");
    assert!(matches!(
        workspace.update_service_meta("   ".to_owned(), None),
        Err(ContentError::Invalid(_))
    ));

    // Custom service template is durable and usable for a new service.
    let template = ServiceTemplate {
        id: "template-test-prayer".to_owned(),
        name: "Test Prayer Night".to_owned(),
        description: "Worship, teaching and prayer".to_owned(),
        items: vec![
            ServiceTemplateItem::new(ServiceItemKind::Header, "Welcome", 2),
            ServiceTemplateItem::new(ServiceItemKind::Prayer, "Prayer", 20),
        ],
        builtin: false,
    };
    workspace
        .add_service_template(template.clone())
        .expect("add template");
    assert!(workspace.add_service_template(template).is_err());
    let templated_id = workspace
        .create_service("Test Prayer Service", Some("template-test-prayer"))
        .expect("instantiate template");
    let templated = workspace
        .read_model()
        .services
        .into_iter()
        .find(|service| service.id == templated_id)
        .expect("templated service");
    assert_eq!(templated.template_id.as_deref(), Some("template-test-prayer"));
    assert_eq!(templated.items.len(), 2);
    assert_eq!(templated.items[0].title, "Welcome");
    assert_eq!(templated.items[1].title, "Prayer");

    // Duplicate and delete services without losing the earlier one.
    let copy_id = workspace
        .duplicate_service(&service_id)
        .expect("duplicate service");
    assert_eq!(workspace.selected_service_id(), Some(copy_id.as_str()));
    workspace.delete_service(&copy_id).expect("delete copy");
    let selected = workspace.selected_service().expect("selection falls back");
    assert_ne!(selected.id, copy_id);

    // Theme editor path: create a custom theme, update its colours, sizes and
    // background, then verify it survives reload and built-ins stay immutable.
    let theme_id = workspace
        .create_theme("Easter Sunrise", "theme-modern-worship")
        .expect("create theme");
    let mut theme: Theme = workspace
        .read_model()
        .themes
        .into_iter()
        .find(|theme| theme.id == theme_id)
        .expect("created theme");
    theme.foreground = Color::from_hex("#FFF4D6").expect("colour");
    theme.accent = Color::from_hex("#F97316").expect("accent");
    theme.body_size = 64.0;
    theme.title_size = 92.0;
    theme.background = Background::Gradient {
        start: Color::from_hex("#1F2937").expect("start"),
        end: Color::from_hex("#0B1120").expect("end"),
        angle_degrees: 160.0,
    };
    workspace
        .update_theme(theme.clone())
        .expect("update custom theme");
    let builtin = workspace
        .read_model()
        .themes
        .into_iter()
        .find(|theme| theme.builtin)
        .expect("builtin theme");
    assert!(matches!(
        workspace.update_theme(builtin),
        Err(ContentError::Conflict(_))
    ));
    workspace
        .set_active_theme(&theme_id)
        .expect("activate custom theme");

    // Scoped slide settings still layer over the custom active theme.
    workspace
        .update_slide_settings(
            SlideSettingsScope::Global,
            &SlideStyleOverrides {
                main_size: Some(72.0),
                ..SlideStyleOverrides::default()
            },
        )
        .expect("global slide settings");

    let reloaded = reload_with(&initial, &mut workspace);
    let model = reloaded.read_model();
    let persisted_service = model
        .services
        .iter()
        .find(|service| service.id == service_id)
        .expect("persisted service");
    assert_eq!(persisted_service.title, "Midweek Prayer & Praise");
    assert_eq!(
        persisted_service.scheduled_for.as_deref(),
        Some("2026-12-31 19:00")
    );
    assert_eq!(persisted_service.notes, "Doors open at 18:30 · Prayer room upstairs");
    assert!(model
        .service_templates
        .iter()
        .any(|template| template.id == "template-test-prayer"
            && template.items.len() == 2));
    let persisted_theme = model
        .themes
        .iter()
        .find(|theme| theme.id == theme_id)
        .expect("persisted theme");
    assert_eq!(persisted_theme.foreground, Color::from_hex("#FFF4D6").expect("colour"));
    // Global Slide settings edits mutate the active theme itself.
    assert_eq!(persisted_theme.body_size, 72.0);
    assert_eq!(persisted_theme.title_size, 92.0);
    match &persisted_theme.background {
        Background::Gradient { angle_degrees, .. } => assert_eq!(*angle_degrees, 160.0),
        other => panic!("expected gradient background, got {other:?}"),
    }
    assert_eq!(model.slide_styles.global.main_size, 72.0);
    assert_eq!(reloaded.read_model().active_theme_id, theme_id);
}

#[test]
fn bible_reference_search_parallel_toggle_and_custom_import_workflows() {
    let directory = tempfile::tempdir().expect("tempdir");
    let mut workspace = ContentWorkspace::seed();
    assert!(workspace.read_model().bible.whole_chapter, "original default is whole chapter");

    // Reference searches resolve book aliases and ranges like the legacy
    // StorageService.searchBibleVerses implementation.
    workspace
        .set_bible_search("John 3:16")
        .expect("reference search");
    let hits = workspace.read_model().bible.search_hits;
    assert_eq!(hits.len(), 1);
    assert_eq!((hits[0].book.as_str(), hits[0].chapter, hits[0].verse), ("John", 3, 16));
    workspace
        .set_bible_search("Psalm 23:1-2")
        .expect("range reference search");
    let hits = workspace.read_model().bible.search_hits;
    assert_eq!(hits.len(), 2);
    assert_eq!(hits[0].book, "Psalms");
    assert_eq!(hits[0].chapter, 23);
    assert_eq!(hits[0].verse, 1);
    assert_eq!(hits[1].verse, 2);

    // Keyword search still works and is capped like the original 35 result list.
    workspace
        .set_bible_search("For God so loved")
        .expect("keyword search");
    let keyword_hits = workspace.read_model().bible.search_hits;
    assert!(!keyword_hits.is_empty());
    assert!(keyword_hits.len() <= 35);

    // Parallel selection can be chosen while off, toggled with Translate to X,
    // and cleared with Clear.
    let model = workspace.read_model();
    let active = model.bible.active_translation_id.clone().expect("active");
    let other = model
        .bible
        .translations
        .iter()
        .find(|translation| translation.id != active)
        .expect("second translation")
        .id
        .clone();
    workspace
        .set_bible_parallel(false, Some(&other))
        .expect("choose parallel");
    let model = workspace.read_model();
    assert!(!model.bible.parallel_enabled);
    assert_eq!(model.bible.parallel_translation_id.as_deref(), Some(other.as_str()));
    workspace
        .translate_bible_to_parallel()
        .expect("translate toggle");
    let model = workspace.read_model();
    assert_eq!(model.bible.active_translation_id.as_deref(), Some(other.as_str()));
    assert_eq!(model.bible.parallel_translation_id.as_deref(), Some(active.as_str()));
    workspace
        .translate_bible_to_parallel()
        .expect("translate back");
    let model = workspace.read_model();
    assert_eq!(model.bible.active_translation_id.as_deref(), Some(active.as_str()));
    workspace.clear_bible_parallel().expect("clear parallel");
    let model = workspace.read_model();
    assert!(model.bible.parallel_translation_id.is_none());
    assert!(!model.bible.parallel_enabled);

    // Legacy custom JSON import supports raw book maps, keeps local-only
    // metadata, becomes active and persists.
    let custom_path = directory.path().join("My_Custom-Bible.json");
    std::fs::write(
        &custom_path,
        r#"{
            "translation": "Original JSON Name",
            "abbreviation": "OJN",
            "books": {
                "John": { "3": { "16": "Custom text for John three sixteen." } }
            }
        }"#,
    )
    .expect("write custom json");
    let imported_id = workspace
        .import_bible_translation_file(&custom_path, "Custom Local Bible", "CLB")
        .expect("import legacy json");
    let model = workspace.read_model();
    assert!(model
        .bible
        .translations
        .iter()
        .any(|translation| translation.id == imported_id
            && translation.name == "Custom Local Bible"
            && translation.abbreviation == "CLB"));
    assert_eq!(model.bible.active_translation_id.as_deref(), Some(imported_id.as_str()));
    assert_eq!(model.bible.active_name, "Custom Local Bible");
    assert!(!model.bible.redistributable);
    assert!(matches!(
        workspace.export_bible_translation(&imported_id),
        Err(ContentError::License(_))
    ));
    workspace
        .select_bible_passage(None, Some("John"), Some(3), Some(16), Some(16))
        .expect("custom passage");
    assert_eq!(workspace.read_model().bible.verses.len(), 1);

    // Zefania-style XML with book/chapter/verse container nodes.
    let zefania_path = directory.path().join("zefania-bible.xml");
    std::fs::write(
        &zefania_path,
        r#"<?xml version="1.0" encoding="UTF-8"?>
<XMLBIBLE biblename="XML Root Bible" abbreviation="XRB">
  <BIBLEBOOK bname="John" bnumber="43">
    <CHAPTER cnumber="3">
      <VERS vnumber="16">For God so loved the world &amp; gave his Son.</VERS>
      <VERS vnumber="17">A second XML verse.</VERS>
    </CHAPTER>
  </BIBLEBOOK>
</XMLBIBLE>"#,
    )
    .expect("write zefania xml");
    let xml_id = workspace
        .import_bible_translation_file(&zefania_path, "Local XML Bible", "LXML")
        .expect("import zefania xml");
    let model = workspace.read_model();
    let xml_translation = model
        .bible
        .translations
        .iter()
        .find(|translation| translation.id == xml_id)
        .expect("xml translation summary");
    assert_eq!(xml_translation.name, "Local XML Bible");
    assert_eq!(xml_translation.abbreviation, "LXML");
    assert!(!xml_translation.redistributable);
    assert_eq!(model.bible.active_translation_id.as_deref(), Some(xml_id.as_str()));
    workspace
        .select_bible_passage(None, Some("John"), Some(3), Some(16), Some(16))
        .expect("xml verse");
    let verses = workspace.read_model().bible.verses;
    assert_eq!(verses.len(), 1);
    assert!(verses[0].text.contains("loved the world & gave his Son"));

    // Flat OSIS-style XML fallback (no book container nodes).
    let osis_path = directory.path().join("flat-osis.xml");
    std::fs::write(
        &osis_path,
        r#"<osis><verse osisID="Ps.23.1">The Lord is my shepherd.</verse><verse osisID="Ps.23.2">He makes me rest.</verse></osis>"#,
    )
    .expect("write flat xml");
    let osis_id = workspace
        .import_bible_translation_file(&osis_path, "", "")
        .expect("import flat osis xml");
    let model = workspace.read_model();
    let osis_summary = model
        .bible
        .translations
        .iter()
        .find(|translation| translation.id == osis_id)
        .expect("osis summary");
    assert_eq!(osis_summary.name, "flat osis");
    assert_eq!(osis_summary.abbreviation, "FLAT");
    workspace
        .select_bible_passage(None, Some("Psalms"), Some(23), Some(1), Some(2))
        .expect("osis passage");
    assert_eq!(workspace.read_model().bible.verses.len(), 2);

    // Imported custom translations survive reload without duplicating the
    // manifest catalogue.
    let initial = seed_records(&mut workspace);
    let reloaded = reload_with(&initial, &mut workspace);
    let model = reloaded.read_model();
    assert_eq!(model.bible.catalog.len(), 14);
    assert!(model.bible.translations.iter().any(|translation| translation.id == xml_id));
    assert!(model.bible.translations.iter().any(|translation| translation.id == osis_id));
}

#[test]
fn bible_browser_add_preview_append_and_make_presentation_workflows() {
    let mut workspace = ContentWorkspace::seed();
    let initial_presentations = workspace.presentations().len();

    // Whole-chapter add creates a Bible service item and previews it without
    // adding a presentation to the library.
    workspace
        .select_bible_passage(None, Some("John"), Some(3), None, None)
        .expect("select chapter");
    workspace.set_bible_whole_chapter(true).expect("whole chapter mode");
    let item_id = workspace
        .add_bible_chapter_to_service("John", 3)
        .expect("add chapter");
    let model = workspace.read_model();
    let service = model
        .services
        .iter()
        .find(|service| Some(&service.id) == model.selected_service_id.as_ref())
        .expect("service");
    let item_count_after_chapter = service.items.len();
    let item = service
        .items
        .iter()
        .find(|item| item.id == item_id)
        .expect("bible item");
    assert!(matches!(
        &item.source,
        Some(content::ServiceItemSource::Bible { passage })
            if passage.book == "John" && passage.chapter == 3
                && passage.start_verse == 1 && passage.end_verse == 36
    ));
    assert_eq!(model.runtime.preview_state().slide_count, 36);
    assert_eq!(workspace.presentations().len(), initial_presentations);

    // Re-adding the same chapter replaces the existing item rather than
    // duplicating it.
    workspace
        .add_bible_chapter_to_service("John", 3)
        .expect("re-add chapter");
    let service = workspace.selected_service().expect("selected service");
    assert_eq!(service.items.len(), item_count_after_chapter);

    // Single verse add creates its own item.
    let verse_item = workspace
        .add_bible_verse_to_service("John", 3, 16)
        .expect("add verse");
    assert!(workspace
        .selected_service()
        .expect("service")
        .items
        .iter()
        .any(|item| item.id == verse_item));

    // Previewing and taking a search hit live does not pollute the library.
    workspace
        .preview_bible_verse("John", 3, 16)
        .expect("preview verse");
    let model = workspace.read_model();
    assert_eq!(model.runtime.preview_state().slide_count, 1);
    assert_eq!(workspace.presentations().len(), initial_presentations);
    workspace
        .take_bible_verse_live("John", 3, 17)
        .expect("take verse live");
    let model = workspace.read_model();
    assert!(model.runtime.program_state().slide_id.is_some());
    assert_eq!(workspace.presentations().len(), initial_presentations);

    // Append a search hit to the active item produces a combined presentation
    // and updates the service item to point at it.
    workspace
        .select_service_item(&verse_item)
        .expect("select verse item");
    let appended_item = workspace
        .append_bible_verse_to_active_item("John", 3, 18)
        .expect("append verse");
    assert_eq!(appended_item, verse_item);
    let model = workspace.read_model();
    let service = model
        .services
        .iter()
        .find(|service| Some(&service.id) == model.selected_service_id.as_ref())
        .expect("service");
    let item = service
        .items
        .iter()
        .find(|item| item.id == verse_item)
        .expect("appended item");
    assert!(item.title.contains("John 3:18"));
    assert!(matches!(
        &item.source,
        Some(content::ServiceItemSource::Presentation { .. })
    ));
    assert!(workspace.presentations().len() > initial_presentations);
    assert!(workspace
        .read_model()
        .runtime
        .preview_slide()
        .is_some());

    // Generic/announcement service items also accept appended Bible slides by
    // generating a presentation from their existing title slide.
    let announcement_id = workspace
        .selected_service()
        .expect("service")
        .items
        .first()
        .expect("first service item")
        .id
        .clone();
    workspace
        .select_service_item(&announcement_id)
        .expect("select announcement item");
    workspace
        .append_bible_verse_to_active_item("John", 3, 16)
        .expect("append to generic item");
    let service = workspace.selected_service().expect("service");
    let announcement = service
        .items
        .iter()
        .find(|item| item.id == announcement_id)
        .expect("announcement item");
    assert!(announcement.title.contains("John 3:16"));
    assert!(matches!(
        &announcement.source,
        Some(content::ServiceItemSource::Presentation { presentation_id })
            if workspace
                .presentations()
                .iter()
                .find(|presentation| &presentation.id == presentation_id)
                .is_some_and(|presentation| presentation.slides.len() == 2)
    ));

    // Make presentation from a chapter and from a single verse both open the
    // saved presentation with the original-style title.
    let chapter_presentation = workspace
        .create_bible_presentation_for_passage("John", 3, 1, None)
        .expect("chapter presentation");
    let presentation = workspace
        .presentations()
        .iter()
        .find(|presentation| presentation.id == chapter_presentation)
        .expect("saved chapter presentation");
    assert_eq!(presentation.metadata.title, "John 3");
    assert_eq!(presentation.slides.len(), 36);

    let verse_presentation = workspace
        .create_bible_presentation_for_passage("John", 3, 16, Some(16))
        .expect("verse presentation");
    let presentation = workspace
        .presentations()
        .iter()
        .find(|presentation| presentation.id == verse_presentation)
        .expect("saved verse presentation");
    assert_eq!(presentation.metadata.title, "John 3:16");
    assert_eq!(presentation.slides.len(), 1);
    assert_eq!(
        workspace.read_model().runtime.preview_state().presentation_id.as_deref(),
        Some(verse_presentation.as_str())
    );
}


#[test]
fn workspace_upgrade_preinstalls_missing_default_manifest_translations_once() {
    let mut workspace = ContentWorkspace::seed();
    let mut records = seed_records(&mut workspace);
    // Simulate an older workspace that only installed ASV plus the legacy BSB
    // extra and still has a pre-upgrade seed version.
    records.retain(|record| {
        !(record.kind == "bible_translation"
            && !matches!(record.id.as_str(), "bible-eng-asv" | "bible-eng-bsb"))
    });
    for record in &mut records {
        if record.kind == "meta" && record.id == "workspace" {
            let mut meta: serde_json::Value =
                serde_json::from_str(&record.data).expect("meta json");
            meta["bundled_bible_seed_version"] = serde_json::json!(1);
            record.data = serde_json::to_string(&meta).expect("meta encode");
        }
    }
    let mut migrated = ContentWorkspace::from_records(&records).expect("migrate workspace");
    let model = migrated.read_model();
    assert_eq!(model.bible.translations.len(), 14);
    for id in [
        "bible-swahili-suv",
        "bible-swahili-rsuv",
        "bible-eng-amp",
        "bible-eng-niv",
        "bible-eng-nkjv",
        "bible-eng-esv",
        "bible-eng-nlt",
        "bible-eng-kjv",
        "bible-eng-nasb",
        "bible-eng-tpt",
        "bible-eng-gnt",
        "bible-eng-asv",
        "bible-eng-rsv",
        "bible-eng-tlb",
    ] {
        assert!(
            model.bible.translations.iter().any(|entry| entry.id == id),
            "upgrade should preinstall {id}"
        );
    }
    let migration_records = migrated
        .take_pending_changes()
        .expect("migration changes")
        .upserts;
    assert_eq!(
        migration_records
            .iter()
            .filter(|record| record.kind == "bible_translation")
            .count(),
        13
    );
    assert!(migration_records
        .iter()
        .any(|record| record.kind == "meta" && record.id == "workspace"));
    for record in migration_records {
        if let Some(position) = records
            .iter()
            .position(|existing| existing.kind == record.kind && existing.id == record.id)
        {
            records[position] = record;
        } else {
            records.push(record);
        }
    }

    // Uninstalling a bundled translation after the upgrade is durable and is
    // not resurrected on the next load with the current seed version.
    migrated
        .uninstall_bible_translation("bible-eng-niv")
        .expect("uninstall niv");
    let after_uninstall = reload_with(&records, &mut migrated);
    assert!(!after_uninstall
        .read_model()
        .bible
        .translations
        .iter()
        .any(|entry| entry.id == "bible-eng-niv"));
    assert_eq!(after_uninstall.read_model().bible.translations.len(), 13);
}

#[test]
fn workspace_upgrade_adds_manifest_set_without_resurrecting_legacy_extras() {
    let mut workspace = ContentWorkspace::seed();
    let mut records = seed_records(&mut workspace);
    records.retain(|record| {
        !(record.kind == "bible_translation"
            && matches!(
                record.id.as_str(),
                "bible-eng-asv" | "bible-eng-bsb" | "bible-eng-darby"
            ))
    });
    for record in &mut records {
        if record.kind == "meta" && record.id == "workspace" {
            let mut meta: serde_json::Value =
                serde_json::from_str(&record.data).expect("meta json");
            meta["bundled_bible_seed_version"] = serde_json::json!(0);
            record.data = serde_json::to_string(&meta).expect("meta encode");
        }
    }
    let migrated = ContentWorkspace::from_records(&records).expect("migrate workspace");
    let model = migrated.read_model();
    assert_eq!(model.bible.translations.len(), 14);
    assert!(model
        .bible
        .translations
        .iter()
        .any(|entry| entry.id == "bible-eng-asv"));
    assert!(
        !model
            .bible
            .translations
            .iter()
            .any(|entry| entry.id == "bible-eng-bsb" || entry.id == "bible-eng-darby"),
        "legacy extra translations outside the manifest set are not re-seeded"
    );
}
