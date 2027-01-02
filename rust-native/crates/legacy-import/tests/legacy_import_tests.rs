#![recursion_limit = "512"]

use std::collections::BTreeMap;
use std::fs;
use std::path::Path;

use base64::Engine as _;
use content::{ContentRecord, ContentWorkspace};
use legacy_import::{
    ImportOutcome, LegacyImportOptions, LegacyImportStatus, import_legacy_electron,
};
use serde_json::{Value, json};
use storage::{LegacyImportRunStatus, Storage};
use tempfile::tempdir;

fn write(path: &Path, bytes: &[u8]) {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).expect("create parent");
    }
    fs::write(path, bytes).expect("write fixture");
}

fn snapshot_tree(root: &Path) -> BTreeMap<String, Vec<u8>> {
    fn visit(root: &Path, directory: &Path, output: &mut BTreeMap<String, Vec<u8>>) {
        for entry in fs::read_dir(directory).expect("read dir") {
            let entry = entry.expect("entry");
            let path = entry.path();
            if path.is_dir() {
                visit(root, &path, output);
            } else {
                output.insert(
                    path.strip_prefix(root)
                        .expect("relative")
                        .to_string_lossy()
                        .replace('\\', "/"),
                    fs::read(&path).expect("read file"),
                );
            }
        }
    }
    let mut output = BTreeMap::new();
    visit(root, root, &mut output);
    output
}

fn legacy_fixture(root: &Path) {
    // Real media file referenced by saved data/theme.
    write(&root.join("media/background.png"), b"PNG-FIXTURE-BYTES");

    let saved_data = json!({
        "playlist": [
            {"id": "item-header", "title": "Worship", "type": "header", "slides": []},
            {
                "id": "item-video",
                "title": "Welcome Clip",
                "type": "media",
                "slides": [
                    {"id": "slide-video", "title": "Welcome", "content": "Welcome to church", "backgroundType": "image", "backgroundUrl": "/media/background.png"}
                ]
            },
            {
                "id": "item-song",
                "title": "Legacy Grace",
                "type": "song",
                "songId": "song-1",
                "speakerNotes": "Softly",
                "slides": [
                    {"id": "slide-song-1", "title": "Legacy Grace", "content": "Amazing grace how sweet the sound", "subtitle": "Verse 1"}
                ]
            }
        ],
        "songs": [
            {
                "id": "song-1",
                "title": "Amazing Grace Legacy",
                "artist": "Legacy Artist",
                "author": "John Newton",
                "copyright": "Public Domain",
                "ccli": "12345",
                "key": "G",
                "tags": ["grace"],
                "sections": [
                    {"id": "sec-1", "label": "Verse 1", "lyrics": "Amazing grace\nHow sweet the sound"}
                ]
            }
        ],
        "themes": [
            {
                "id": "theme-legacy",
                "name": "Legacy Theme",
                "fontFamily": "Inter",
                "fontSize": 120,
                "textColor": "#ffffff",
                "align": "center",
                "scrimOpacity": 0.5,
                "blurAmount": 0,
                "shadowColor": "rgba(0,0,0,0.8)",
                "lowerThirdStyle": false,
                "accentColor": "#123456",
                "backgroundType": "image",
                "backgroundUrl": "/media/background.png"
            }
        ],
        "media": [
            {"id": "media-1", "name": "Background", "type": "image", "category": "Backgrounds", "url": "/media/background.png"},
            {"id": "media-remote", "name": "Remote", "type": "image", "category": "Backgrounds", "url": "https://example.invalid/remote.jpg"}
        ],
        "activeThemeId": "theme-legacy"
    });
    let presentation_library = json!({
        "presentations": [
            {
                "id": "deck-1",
                "title": "Legacy Deck",
                "createdAt": 1700000000000u64,
                "updatedAt": 1700000001000u64,
                "canvas": {"width": 1920, "height": 1080},
                "themeId": "midnight",
                "theme": {
                    "id": "midnight",
                    "name": "Midnight",
                    "background": {"type": "gradient", "gradientFrom": "#0f172a", "gradientTo": "#020617", "gradientAngle": 135, "color": "#000000", "src": "", "opacity": 1, "fit": "cover", "blur": 0},
                    "textColor": "#f8fafc",
                    "mutedColor": "#94a3b8",
                    "accentColor": "#6366f1",
                    "accentAltColor": "#22d3ee",
                    "headingFont": "Inter",
                    "bodyFont": "Inter",
                    "headingSize": 96,
                    "bodySize": 52
                },
                "metadata": {"author": "Legacy Author", "description": "Imported deck", "tags": ["legacy", "deck"]},
                "slides": [
                    {
                        "id": "deck-slide-1",
                        "name": "Title Slide",
                        "background": {"type": "image", "src": "media-1", "assetId": "media-1", "color": "#000000", "gradientFrom": "#000000", "gradientTo": "#000000", "gradientAngle": 0, "opacity": 1, "fit": "cover", "blur": 0},
                        "objects": [
                            {"id": "obj-text", "type": "text", "name": "Title", "x": 100, "y": 200, "width": 1700, "height": 300, "rotation": 0, "opacity": 1, "visible": true, "locked": false, "zIndex": 2, "content": "Legacy Deck", "fontFamily": "Inter", "fontSize": 96, "fontWeight": 700, "italic": false, "underline": false, "color": "#ffffff", "align": "center", "verticalAlign": "middle", "lineHeight": 1.2, "letterSpacing": 0},
                            {"id": "obj-image", "type": "image", "name": "Photo", "x": 0, "y": 0, "width": 1920, "height": 1080, "rotation": 0, "opacity": 1, "visible": true, "locked": false, "zIndex": 1, "src": "media-1", "assetId": "media-1", "fit": "cover"},
                            {"id": "obj-shape", "type": "shape", "name": "Decorative", "x": 0, "y": 0, "width": 100, "height": 100, "rotation": 0, "opacity": 1, "visible": true, "locked": false, "zIndex": 3, "shape": "rect", "fill": "#ff0000"}
                        ],
                        "transition": "zoom",
                        "transitionMs": 450,
                        "autoAdvanceSeconds": 0,
                        "notes": "Presenter note"
                    }
                ]
            }
        ],
        "activePresentationId": "deck-1",
        "recentIds": ["deck-1"]
    });
    let broadcast_studio = json!({
        "scenes": [],
        "outputConfig": {"resolution": "1920x1080", "fps": 30},
        "destinations": [
            {"id": "dest-1", "name": "Primary", "platform": "youtube", "protocol": "rtmp", "serverUrl": "rtmp://example.invalid/live", "streamKey": "SUPER_SECRET_STREAM_KEY"}
        ]
    });
    let app_settings = json!({
        "apiBibleEnabled": false,
        "networkServerPort": 8098,
        "uiTheme": "light",
        "defaultTransition": "dissolve",
        "transitionDurationMs": 350,
        "churchProfile": {"name": "Fixture Church", "tagline": "Welcome"}
    });
    let local_storage = json!({
        "live_psalms_data_v1": serde_json::to_string(&saved_data).unwrap(),
        "live_psalms_presentation_library_v1": serde_json::to_string(&presentation_library).unwrap(),
        "live_psalms_broadcast_studio_v3": serde_json::to_string(&broadcast_studio).unwrap(),
        "live_psalms_app_settings_v1": serde_json::to_string(&app_settings).unwrap(),
        "live_psalms_church_profile_v1": serde_json::to_string(&json!({"name": "Fixture Church", "tagline": "Welcome", "logoUrl": ""})).unwrap(),
        "live_psalms_announcements_v1": serde_json::to_string(&json!([{"id":"ann-1","title":"Welcome","content":"Hello guests"}])).unwrap(),
        "live_psalms_stream_keys_v1": serde_json::to_string(&json!({"youtube": "SECRET_KEY_DO_NOT_IMPORT"})).unwrap(),
        "live_psalms_custom_bibles_v1": serde_json::to_string(&json!([{"id":"custom-1","name":"Custom Bible"}])).unwrap(),
        "live_psalms_stage_message_v1": serde_json::to_string("Please silence phones").unwrap()
    });
    write(
        &root.join("localStorage.json"),
        serde_json::to_string_pretty(&local_storage)
            .unwrap()
            .as_bytes(),
    );

    let service_package = json!({
        "version": "1.0.0",
        "serviceTitle": "Sunday Legacy",
        "dateCreated": "2026-01-01T00:00:00.000Z",
        "songs": [
            {
                "id": "pkg-song",
                "title": "Package Song",
                "author": "Package Author",
                "sections": [{"id": "pkg-sec", "label": "Chorus", "lyrics": "Package lyrics"}]
            }
        ],
        "themes": [],
        "media": [],
        "playlist": [
            {"id": "pkg-header", "title": "Opening", "type": "header", "slides": []},
            {"id": "pkg-item", "title": "Package Song", "type": "song", "songId": "pkg-song", "slides": [
                {"id": "pkg-slide", "title": "Package Song", "content": "Package lyrics"}
            ]}
        ]
    });
    write(
        &root.join("service.worshipflow"),
        serde_json::to_string_pretty(&service_package)
            .unwrap()
            .as_bytes(),
    );

    let native_project = json!({
        "format": "live-psalm-project",
        "format_version": 1,
        "exported_at": "2026-01-01T00:00:00.000Z",
        "app_version": "1.0.0",
        "project": {
            "presentations": [],
            "songs": [],
            "services": [],
            "themes": [],
            "service_templates": [],
            "media": [],
            "bible_references": [],
            "bible_translations": [],
            "omitted_translations": []
        }
    });
    write(
        &root.join("projects/portable.livepsalm-project.json"),
        serde_json::to_string_pretty(&native_project)
            .unwrap()
            .as_bytes(),
    );

    let font_bytes = b"FONT-FIXTURE-BYTES";
    let font_url = format!(
        "data:font/ttf;base64,{}",
        base64::engine::general_purpose::STANDARD.encode(font_bytes)
    );
    write(
        &root.join("font-vault/manifest.json"),
        serde_json::to_string_pretty(&json!({
            "fonts": [
                {"id": "font-1", "family": "Legacy Font", "fileName": "LegacyFont.ttf", "dataUrl": font_url}
            ]
        }))
        .unwrap()
        .as_bytes(),
    );
    write(
        &root.join("media-vault/manifest.json"),
        serde_json::to_string_pretty(&json!({
            "items": [
                {"id": "vault-media-1", "name": "Vault Image", "type": "image", "category": "Images", "file": "vault.png"}
            ]
        }))
        .unwrap()
        .as_bytes(),
    );
    write(&root.join("media-vault/files/vault.png"), b"VAULT-IMAGE-BYTES");

    // Invalid legacy project: must be reported as corrupt while others import.
    write(&root.join("broken.worshipflow"), b"{ not valid json");
    // Direct IndexedDB files are detected and reported, never modified.
    write(
        &root.join("IndexedDB/file__0.indexeddb.leveldb/CURRENT"),
        b"MANIFEST-000001\n",
    );

    // A direct Chromium Local Storage log record.
    let log = leveldb_log_record(
        b"_https://localhost\x00\x01live_psalms_stage_message_v1",
        b"\x01\"Please silence phones\"",
    );
    write(&root.join("Local Storage/leveldb/000003.log"), &log);
}

fn varint(mut value: u32, output: &mut Vec<u8>) {
    loop {
        let mut byte = (value & 0x7f) as u8;
        value >>= 7;
        if value != 0 {
            byte |= 0x80;
        }
        output.push(byte);
        if value == 0 {
            break;
        }
    }
}

fn leveldb_log_record(key: &[u8], value: &[u8]) -> Vec<u8> {
    let mut payload = vec![0u8; 12];
    payload[8..12].copy_from_slice(&1u32.to_le_bytes());
    payload.push(1);
    varint(key.len() as u32, &mut payload);
    payload.extend_from_slice(key);
    varint(value.len() as u32, &mut payload);
    payload.extend_from_slice(value);
    let mut record = vec![0u8; 7];
    record[4..6].copy_from_slice(&(payload.len() as u16).to_le_bytes());
    record[6] = 1;
    record.extend_from_slice(&payload);
    record
}

fn test_storage(directory: &Path) -> Storage {
    Storage::open(
        directory.join("native/data/live-psalm.db"),
        directory.join("native/data/backups"),
    )
    .expect("storage")
}

#[test]
fn dry_run_reports_actions_without_writing_anything() {
    let fixture = tempdir().expect("fixture dir");
    let native = tempdir().expect("native dir");
    legacy_fixture(fixture.path());
    let before = snapshot_tree(fixture.path());
    let storage = test_storage(native.path());
    let options = LegacyImportOptions {
        dry_run: true,
        ..Default::default()
    };

    let report = import_legacy_electron(fixture.path(), &storage, &options).expect("dry run");

    assert_eq!(report.status, LegacyImportStatus::DryRun);
    assert!(report.dry_run);
    assert!(report.run_id.is_none());
    assert_eq!(report.counts.total, report.items.len());
    assert!(report.counts.imported > 0);
    assert!(report.counts.unsupported > 0, "remote media/custom bible/stream keys/indexeddb/unknown setting should be reported");
    assert!(report.counts.corrupt > 0, "broken.worshipflow should be reported corrupt");
    assert!(storage.list_content_documents().expect("docs").is_empty());
    assert!(storage.list_metadata().expect("metadata").is_empty());
    assert_eq!(storage.latest_legacy_import_run(&report.source_root).expect("run"), None);
    assert!(!native.path().join("native/data/media/legacy").exists());
    assert!(!native.path().join("native/data/fonts/legacy").exists());
    assert_eq!(snapshot_tree(fixture.path()), before);
    let serialized = serde_json::to_string(&report).expect("serialize report");
    assert!(!serialized.contains("SUPER_SECRET_STREAM_KEY"));
    assert!(!serialized.contains("SECRET_KEY_DO_NOT_IMPORT"));
}

#[test]
fn import_is_resumable_idempotent_redacted_and_never_touches_electron_data() {
    let fixture = tempdir().expect("fixture dir");
    let native = tempdir().expect("native dir");
    legacy_fixture(fixture.path());
    let before = snapshot_tree(fixture.path());
    let storage = test_storage(native.path());
    let options = LegacyImportOptions::default();

    let report = import_legacy_electron(fixture.path(), &storage, &options).expect("import");

    assert!(matches!(
        report.status,
        LegacyImportStatus::CompletedWithWarnings | LegacyImportStatus::Completed
    ));
    assert!(!report.dry_run);
    let run_id = report.run_id.expect("run id");
    let run = storage
        .legacy_import_run(run_id)
        .expect("run query")
        .expect("run");
    assert!(matches!(
        run.status,
        LegacyImportRunStatus::Completed | LegacyImportRunStatus::CompletedWithWarnings
    ));
    assert!(run.completed_at.is_some());
    assert!(!report.items.is_empty());
    assert_eq!(report.items.len(), storage.list_legacy_import_items(run_id).expect("items").len());

    // Content documents are valid native content records and load in the workspace.
    let documents = storage.list_content_documents().expect("content docs");
    let records = documents
        .iter()
        .map(|document| ContentRecord {
            kind: document.kind.clone(),
            id: document.id.clone(),
            schema_version: document.schema_version as u32,
            data: document.data.clone(),
            updated_at: document.updated_at.clone(),
        })
        .collect::<Vec<_>>();
    let workspace = ContentWorkspace::from_records(&records).expect("native workspace loads");
    assert!(workspace.songs().iter().any(|song| song.title == "Amazing Grace Legacy"));
    assert!(workspace.songs().iter().any(|song| song.title == "Package Song"));
    assert!(workspace.themes().iter().any(|theme| theme.name.contains("Legacy Theme")));
    let presentation = workspace
        .presentations()
        .iter()
        .find(|presentation| presentation.metadata.title == "Legacy Deck")
        .expect("imported presentation");
    assert_eq!(presentation.slides.len(), 1);
    assert_eq!(presentation.slides[0].notes, "Presenter note");
    let has_media_element = presentation.slides[0].elements.iter().any(|element| {
        matches!(
            &element.kind,
            content::ElementKind::Image(image) if image.source.contains("media/legacy")
        )
    });
    assert!(has_media_element, "media vault reference rewritten to native path");
    assert!(workspace.services().iter().any(|service| service.title == "Sunday Legacy"));
    assert!(workspace.services().iter().any(|service| service.title == "Legacy Service"));

    let metadata = storage
        .list_metadata()
        .expect("metadata")
        .into_iter()
        .map(|entry| (entry.key, entry.value))
        .collect::<BTreeMap<_, _>>();
    for key in [
        "legacy.broadcast_studio",
        "legacy.app_settings",
        "legacy.church_profile",
        "legacy.announcements",
        "legacy.media_index",
        "legacy.font_index",
        "legacy.config_hints",
        "legacy.custom_bibles",
        "legacy.local_storage",
    ] {
        assert!(metadata.contains_key(key), "missing metadata {key}");
    }
    let all_metadata = metadata.values().cloned().collect::<Vec<_>>().join("\n");
    assert!(!all_metadata.contains("SUPER_SECRET_STREAM_KEY"));
    assert!(!all_metadata.contains("SECRET_KEY_DO_NOT_IMPORT"));
    assert!(metadata["legacy.broadcast_studio"].contains("[redacted]"));
    assert!(metadata["legacy.local_storage"].contains("live_psalms_stage_message_v1"));
    let hints = report.config_hints.clone();
    assert_eq!(hints.ui_theme.as_deref(), Some("light"));
    assert_eq!(hints.network_server_port, Some(8098));
    assert_eq!(hints.church_name.as_deref(), Some("Fixture Church"));

    // Media/font files were copied into native storage directories.
    let media_files = fs::read_dir(native.path().join("native/data/media/legacy"))
        .expect("media dir")
        .filter_map(Result::ok)
        .collect::<Vec<_>>();
    assert!(media_files.len() >= 2);
    assert!(media_files
        .iter()
        .any(|entry| fs::read(entry.path()).expect("read") == b"PNG-FIXTURE-BYTES"));
    let font_files = fs::read_dir(native.path().join("native/data/fonts/legacy"))
        .expect("font dir")
        .filter_map(Result::ok)
        .collect::<Vec<_>>();
    assert_eq!(font_files.len(), 1);
    assert_eq!(fs::read(font_files[0].path()).expect("font"), b"FONT-FIXTURE-BYTES");

    // Corrupt / unsupported entries are explicitly reported.
    assert!(report.items.iter().any(|item| {
        item.outcome == ImportOutcome::Corrupt && item.source_path == "broken.worshipflow"
    }));
    assert!(report.items.iter().any(|item| {
        item.kind == "credential" && item.outcome == ImportOutcome::Unsupported
    }));
    assert!(report.items.iter().any(|item| {
        item.kind == "indexeddb" && item.outcome == ImportOutcome::Unsupported
    }));
    assert!(report.items.iter().any(|item| {
        item.kind == "presentation" && item.outcome == ImportOutcome::Imported
    }));

    // Legacy source is byte-for-byte untouched.
    assert_eq!(snapshot_tree(fixture.path()), before);

    // Re-running the same source is idempotent (no records/files duplicated and
    // all journaled items are skipped).
    let second = import_legacy_electron(fixture.path(), &storage, &options).expect("second run");
    assert_ne!(second.run_id, Some(run_id));
    assert!(matches!(
        second.status,
        LegacyImportStatus::CompletedWithWarnings | LegacyImportStatus::Completed
    ));
    assert!(second.items.iter().all(|item| {
        matches!(item.outcome, ImportOutcome::Skipped | ImportOutcome::Unsupported | ImportOutcome::Corrupt)
    }));
    assert!(second.items.iter().any(|item| item.item_key.starts_with("content:song:") && item.outcome == ImportOutcome::Skipped));
    assert_eq!(storage.list_content_documents().expect("docs").len(), documents.len());
    assert_eq!(snapshot_tree(fixture.path()), before);
}

#[test]
fn interrupted_run_resumes_from_journal_and_updates_changed_content() {
    let fixture = tempdir().expect("fixture dir");
    let native = tempdir().expect("native dir");
    legacy_fixture(fixture.path());
    let storage = test_storage(native.path());
    let options = LegacyImportOptions::default();

    let initial = import_legacy_electron(fixture.path(), &storage, &options).expect("initial");
    let initial_docs = storage.list_content_documents().expect("docs");

    // Simulate an interrupted run for the same source fingerprint: begin the
    // run and journal one item, then rerun the importer. It must resume the
    // same run id and reuse the journaled item while completing the rest.
    let source_root = initial.source_root.clone();
    let run = storage
        .begin_legacy_import(
            legacy_import::IMPORTER_VERSION,
            &source_root,
            &initial.source_fingerprint,
            &serde_json::to_string(&options).expect("options json"),
        )
        .expect("begin interrupted run");
    let first = initial
        .items
        .iter()
        .find(|item| item.item_key.starts_with("content:song:"))
        .expect("song item");
    storage
        .record_legacy_import_item(&storage::LegacyImportItem {
            run_id: run.id,
            item_key: first.item_key.clone(),
            kind: first.kind.clone(),
            source_path: first.source_path.clone(),
            content_hash: first.content_hash.clone(),
            outcome: first.outcome.to_storage_for_test(),
            target_kind: first.target_kind.clone(),
            target_id: first.target_id.clone(),
            message: first.message.clone(),
            recorded_at: chrono::Utc::now(),
        })
        .expect("journal first item");
    storage
        .update_legacy_import_cursor(run.id, r#"{"completed":1}"#)
        .expect("cursor");
    let resumed = import_legacy_electron(fixture.path(), &storage, &options).expect("resumed run");
    assert!(resumed.resumed);
    assert_eq!(resumed.run_id, Some(run.id));
    assert_eq!(storage.list_legacy_import_items(run.id).expect("items").len(), resumed.items.len());

    // Modify one song in the legacy source and verify a new fingerprint run
    // updates the same native record rather than creating a duplicate.
    let path = fixture.path().join("localStorage.json");
    let mut map: Value = serde_json::from_str(&fs::read_to_string(&path).expect("read")).expect("map");
    let mut saved: Value = serde_json::from_str(
        map.get("live_psalms_data_v1")
            .and_then(Value::as_str)
            .expect("saved data"),
    )
    .expect("saved json");
    saved["songs"][0]["title"] = json!("Amazing Grace Legacy Updated");
    map["live_psalms_data_v1"] = Value::String(saved.to_string());
    fs::write(&path, serde_json::to_string_pretty(&map).unwrap()).expect("write changed");
    let updated = import_legacy_electron(fixture.path(), &storage, &options).expect("updated run");
    assert_ne!(updated.source_fingerprint, initial.source_fingerprint);
    assert!(updated.items.iter().any(|item| {
        item.item_key == "content:song:legacy-song-song-1"
            && item.outcome == ImportOutcome::Updated
    }));
    let updated_docs = storage.list_content_documents().expect("docs");
    assert_eq!(updated_docs.len(), initial_docs.len());
    assert!(updated_docs.iter().any(|doc| doc.data.contains("Amazing Grace Legacy Updated")));
}

trait OutcomeTestExt {
    fn to_storage_for_test(self) -> storage::LegacyImportOutcome;
}

impl OutcomeTestExt for ImportOutcome {
    fn to_storage_for_test(self) -> storage::LegacyImportOutcome {
        match self {
            ImportOutcome::Imported => storage::LegacyImportOutcome::Imported,
            ImportOutcome::Updated => storage::LegacyImportOutcome::Updated,
            ImportOutcome::Skipped => storage::LegacyImportOutcome::Skipped,
            ImportOutcome::Unsupported => storage::LegacyImportOutcome::Unsupported,
            ImportOutcome::Corrupt => storage::LegacyImportOutcome::Corrupt,
        }
    }
}


#[test]
fn config_hints_apply_to_native_config_and_validate() {
    let mut config = app_config::AppConfig::default();
    let hints = legacy_import::LegacyConfigHints {
        ui_theme: Some("light".to_owned()),
        network_server_port: Some(8098),
        default_transition: Some("dissolve".to_owned()),
        transition_duration_ms: Some(350),
        church_name: Some("Fixture Church".to_owned()),
    };
    let changes = legacy_import::apply_config_hints(&hints, &mut config).expect("apply hints");
    assert_eq!(config.appearance.theme, app_config::ThemePreference::Light);
    assert_eq!(config.network.port, 8098);
    assert_eq!(config.scene.default_transition, "dissolve");
    assert_eq!(config.scene.default_transition_ms, 350);
    assert!(changes.len() >= 4);
    config.validate().expect("valid after hints");
}
