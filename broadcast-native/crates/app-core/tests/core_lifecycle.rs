//! Integration tests for the application core: bootstrap, commands, events,
//! persistence across restarts, failure isolation and graceful shutdown.

use std::fs;
use std::sync::Arc;
use std::time::Duration;

use app_commands::{AppCommand, CommandOutcome};
use app_config::{CONFIG_FILE_NAME, ConfigSource, ConfigStore, NavigationSection, ThemePreference};
use app_core::{CoreHost, CoreOptions};
use app_events::{AppEvent, EventEnvelope};
use app_state::{LayerPatch, LifecycleState, SlidePatch};
use platform::{AppDirectories, PlatformAdapter};
use tempfile::TempDir;
use tokio::sync::broadcast;

fn platform_for(directory: &TempDir) -> (Arc<dyn PlatformAdapter>, AppDirectories) {
    let directories = AppDirectories {
        config_dir: directory.path().join("config"),
        data_dir: directory.path().join("data"),
        cache_dir: directory.path().join("cache"),
        log_dir: directory.path().join("logs"),
    };
    (platform::with_directories(directories.clone()), directories)
}

fn boot(directory: &TempDir) -> CoreHost {
    let (platform, _) = platform_for(directory);
    CoreHost::bootstrap(CoreOptions::new(platform)).expect("core bootstrap")
}

fn test_runtime() -> tokio::runtime::Runtime {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("test runtime")
}

fn next_event(
    runtime: &tokio::runtime::Runtime,
    receiver: &mut broadcast::Receiver<EventEnvelope>,
) -> EventEnvelope {
    runtime.block_on(async {
        loop {
            let envelope = tokio::time::timeout(Duration::from_secs(15), receiver.recv())
                .await
                .expect("event should arrive")
                .expect("event channel should stay open");
            if envelope.event.revision().is_some() {
                return envelope;
            }
        }
    })
}

#[test]
fn bootstrap_initializes_subsystems_storage_configuration_and_ready_state() {
    let directory = tempfile::tempdir().expect("temp directory");
    let host = boot(&directory);
    let handle = host.handle();

    let snapshot = handle.snapshot().expect("snapshot");
    assert_eq!(snapshot.lifecycle, LifecycleState::Ready);
    assert_eq!(snapshot.revision, 1);
    assert_eq!(snapshot.settings.theme, ThemePreference::Dark);
    assert_eq!(
        snapshot.settings.active_section,
        NavigationSection::Dashboard
    );
    assert_eq!(snapshot.config.version, app_config::CONFIG_VERSION);
    assert_eq!(snapshot.config.source, ConfigSource::Defaults);
    assert_eq!(snapshot.storage.schema_version, 3);
    assert_eq!(snapshot.storage.session_count, 1);
    assert_eq!(snapshot.storage.previous_session, None);
    assert!(snapshot.warnings.is_empty());

    let subsystem_ids: Vec<&str> = snapshot
        .subsystems
        .iter()
        .map(|subsystem| subsystem.id.as_str())
        .collect();
    assert_eq!(
        subsystem_ids,
        vec!["platform", "logging", "configuration", "storage", "content"]
    );
    for subsystem in &snapshot.subsystems {
        assert_eq!(
            subsystem.status,
            app_state::SubsystemStatus::Initialized,
            "{} must be initialized",
            subsystem.id
        );
        assert!(subsystem.detail.is_some());
    }

    assert!(std::path::Path::new(&snapshot.config.path).is_file());
    assert!(std::path::Path::new(&snapshot.storage.path).is_file());
    assert!(std::path::Path::new(&snapshot.log_directory).is_dir());
    assert!(
        ConfigStore::new(snapshot.config.path.as_str())
            .load()
            .expect("load")
            .config
            .validate()
            .is_ok()
    );

    let subscription = handle.subscribe_events();
    let boot_event = subscription
        .history
        .first()
        .expect("bootstrap lifecycle event is replayed");
    assert!(matches!(
        boot_event.event,
        AppEvent::LifecycleChanged {
            previous: LifecycleState::Initializing,
            current: LifecycleState::Ready,
            revision: 1
        }
    ));
    assert_eq!(boot_event.sequence, 1);
    assert_eq!(boot_event.correlation_id, None);

    let report = host.shutdown().expect("graceful shutdown");
    assert!(report.session_closed);
    assert_eq!(report.final_revision, 3);

    let stopped = handle
        .submit(AppCommand::RequestSnapshot)
        .expect_err("a stopped core must reject commands");
    assert!(matches!(stopped, app_core::CoreError::Stopped));

    let database_path = std::path::PathBuf::from(&snapshot.storage.path);
    let backup_dir = database_path
        .parent()
        .expect("database directory")
        .join("backups");
    let storage = storage::Storage::open(database_path, backup_dir).expect("reopen database");
    let session = storage
        .latest_session()
        .expect("latest session")
        .expect("session row");
    assert_eq!(session.id, snapshot.session.id);
    assert!(
        session.ended_at.is_some(),
        "shutdown must close the session"
    );
    assert_eq!(storage.session_count().expect("count"), 1);
}

#[test]
fn commands_publish_correlated_events_and_preferences_survive_restart() {
    let directory = tempfile::tempdir().expect("temp directory");
    let runtime = test_runtime();

    let host = boot(&directory);
    let handle = host.handle();
    let mut receiver = handle.subscribe_events().receiver;

    // Settings command through the fire-and-forget UI path.
    let theme_command = handle
        .submit(AppCommand::SetTheme {
            theme: ThemePreference::Light,
        })
        .expect("submit theme");
    let theme_event = next_event(&runtime, &mut receiver);
    assert_eq!(theme_event.correlation_id, Some(theme_command));
    match theme_event.event {
        AppEvent::SettingsChanged {
            settings,
            changed,
            revision,
        } => {
            assert_eq!(settings.theme, ThemePreference::Light);
            assert_eq!(changed, vec![app_state::SettingKey::Theme]);
            assert_eq!(revision, 2);
        }
        other => panic!("unexpected event: {other:?}"),
    }

    // Navigation command.
    let navigation_command = handle
        .submit(AppCommand::Navigate {
            section: NavigationSection::Activity,
        })
        .expect("submit navigation");
    let navigation_event = next_event(&runtime, &mut receiver);
    assert_eq!(navigation_event.correlation_id, Some(navigation_command));
    match navigation_event.event {
        AppEvent::SettingsChanged {
            settings,
            changed,
            revision,
        } => {
            assert_eq!(settings.active_section, NavigationSection::Activity);
            assert_eq!(changed, vec![app_state::SettingKey::ActiveSection]);
            assert_eq!(revision, 3);
        }
        other => panic!("unexpected event: {other:?}"),
    }

    // Typed result through the awaiting path; geometry is clamped and persisted.
    let geometry = runtime
        .block_on(handle.execute(AppCommand::SetWindowSize {
            width: 10,
            height: 60_000,
        }))
        .expect("window size command");
    assert_eq!(
        geometry,
        CommandOutcome::WindowSizeSet {
            width: 1024,
            height: 4320
        }
    );
    let geometry_event = next_event(&runtime, &mut receiver);
    match geometry_event.event {
        AppEvent::SettingsChanged {
            settings,
            changed,
            revision,
        } => {
            assert_eq!(settings.window_width, 1024);
            assert_eq!(settings.window_height, 4320);
            assert_eq!(changed, vec![app_state::SettingKey::WindowSize]);
            assert_eq!(revision, 4);
        }
        other => panic!("unexpected event: {other:?}"),
    }

    // Snapshot request returns a typed result and publishes a resync event.
    let snapshot_outcome = runtime
        .block_on(handle.execute(AppCommand::RequestSnapshot))
        .expect("snapshot command");
    match snapshot_outcome {
        CommandOutcome::Snapshot(snapshot) => {
            assert_eq!(snapshot.revision, 4);
            assert_eq!(snapshot.settings.theme, ThemePreference::Light);
            assert_eq!(
                snapshot.settings.active_section,
                NavigationSection::Activity
            );
        }
        other => panic!("unexpected outcome: {other:?}"),
    }
    let resync = next_event(&runtime, &mut receiver);
    assert!(matches!(resync.event, AppEvent::StateResynced { .. }));

    let on_disk = ConfigStore::new(directory.path().join("config").join(CONFIG_FILE_NAME))
        .load()
        .expect("load saved config");
    assert_eq!(on_disk.source, ConfigSource::File);
    assert_eq!(on_disk.config.appearance.theme, ThemePreference::Light);
    assert_eq!(
        on_disk.config.navigation.active_section,
        NavigationSection::Activity
    );
    assert_eq!(on_disk.config.window.width, 1024);
    assert_eq!(on_disk.config.window.height, 4320);

    let first_shutdown = host.shutdown().expect("first shutdown");
    assert!(first_shutdown.session_closed);
    assert_eq!(first_shutdown.final_revision, 6);
    let first_session_id = handle.snapshot().expect("snapshot").session.id;
    drop(handle);

    // Restart with the same directories.
    let host = boot(&directory);
    let handle = host.handle();
    let snapshot = handle.snapshot().expect("second snapshot");
    assert_eq!(snapshot.lifecycle, LifecycleState::Ready);
    assert_eq!(snapshot.settings.theme, ThemePreference::Light);
    assert_eq!(
        snapshot.settings.active_section,
        NavigationSection::Activity
    );
    assert_eq!(snapshot.settings.window_width, 1024);
    assert_eq!(snapshot.settings.window_height, 4320);
    assert_eq!(snapshot.config.source, ConfigSource::File);
    assert_eq!(snapshot.storage.session_count, 2);
    let previous = snapshot
        .storage
        .previous_session
        .expect("previous session recorded");
    assert_eq!(previous.id, first_session_id);
    assert!(previous.ended_at.is_some());
    assert!(snapshot.session.id > first_session_id);

    let report = host.shutdown().expect("second shutdown");
    assert!(report.session_closed);
}

#[test]
fn preview_workspace_commands_publish_events_and_locked_layers_reject_geometry() {
    let directory = tempfile::tempdir().expect("temp directory");
    let runtime = test_runtime();
    let host = boot(&directory);
    let handle = host.handle();
    let mut receiver = handle.subscribe_events().receiver;
    let initial = handle.snapshot().expect("startup snapshot");
    let slide_id = initial
        .workspace
        .presentations
        .iter()
        .find(|presentation| presentation.id == "pres-welcome")
        .and_then(|presentation| presentation.slides.get(1))
        .map(|slide| slide.id.clone())
        .expect("seed slide");

    let select = runtime
        .block_on(handle.execute(AppCommand::SelectSlide {
            presentation_id: "pres-welcome".to_owned(),
            slide_id: slide_id.clone(),
        }))
        .expect("select slide");
    assert!(matches!(select, CommandOutcome::ContentUpdated { .. }));
    let event = next_event(&runtime, &mut receiver);
    match event.event {
        AppEvent::ContentChanged {
            workspace, changed, ..
        } => {
            assert_eq!(
                workspace.selected_presentation_id.as_deref(),
                Some("pres-welcome")
            );
            assert_eq!(
                workspace.selected_slide_id.as_deref(),
                Some(slide_id.as_str())
            );
            assert!(matches!(
                changed,
                app_state::WorkspaceChange::ContentChanged { .. }
            ));
        }
        other => panic!("unexpected event: {other:?}"),
    }

    runtime
        .block_on(handle.execute(AppCommand::UpdateSlide {
            presentation_id: "pres-welcome".to_owned(),
            slide_id: slide_id.clone(),
            patch: SlidePatch {
                title: Some("Living Hope".to_owned()),
                font_size: Some(46),
                bold: Some(true),
                ..SlidePatch::default()
            },
        }))
        .expect("update slide");
    let _ = next_event(&runtime, &mut receiver);
    let snapshot = handle.snapshot().expect("snapshot");
    let (_, slide) = snapshot.workspace.selected_slide().expect("selected slide");
    assert_eq!(slide.title, "Living Hope");
    assert_eq!(slide.font_size, 46);
    assert!(slide.bold);

    runtime
        .block_on(handle.execute(AppCommand::SelectScene {
            id: "scene-lyrics".to_owned(),
        }))
        .expect("select scene");
    let _ = next_event(&runtime, &mut receiver);

    runtime
        .block_on(handle.execute(AppCommand::AddMediaLayer {
            scene_id: "scene-lyrics".to_owned(),
            media_id: "media-sunrise".to_owned(),
        }))
        .expect("add media layer");
    let event = next_event(&runtime, &mut receiver);
    let layer_id = match event.event {
        AppEvent::WorkspaceChanged {
            workspace, changed, ..
        } => {
            let layer_id = workspace
                .selected_layer_ids
                .first()
                .cloned()
                .expect("new layer selected");
            let (_, new_layer) = (
                &workspace,
                workspace
                    .selected_scene()
                    .expect("scene")
                    .layers
                    .iter()
                    .find(|layer| layer.id == layer_id)
                    .expect("new layer"),
            );
            assert_eq!(new_layer.kind, app_state::SceneLayerKind::Image);
            assert!(matches!(
                changed,
                app_state::WorkspaceChange::LayerAdded { .. }
            ));
            layer_id
        }
        other => panic!("unexpected event: {other:?}"),
    };

    runtime
        .block_on(handle.execute(AppCommand::UpdateLayer {
            scene_id: "scene-lyrics".to_owned(),
            layer_id: layer_id.clone(),
            patch: LayerPatch {
                locked: Some(true),
                ..LayerPatch::default()
            },
        }))
        .expect("lock layer");
    let _ = next_event(&runtime, &mut receiver);
    let revision_before = handle.snapshot().expect("snapshot").revision;

    let error = runtime
        .block_on(handle.execute(AppCommand::UpdateLayer {
            scene_id: "scene-lyrics".to_owned(),
            layer_id,
            patch: LayerPatch {
                x: Some(24),
                ..LayerPatch::default()
            },
        }))
        .expect_err("locked layer geometry must be rejected");
    assert!(error.to_string().contains("locked"));
    assert_eq!(
        handle.snapshot().expect("snapshot").revision,
        revision_before
    );

    runtime
        .block_on(handle.execute(AppCommand::SetMediaQuery {
            query: "sunrise".to_owned(),
        }))
        .expect("filter media");
    let _ = next_event(&runtime, &mut receiver);
    assert_eq!(
        handle.snapshot().expect("snapshot").workspace.media_query,
        "sunrise"
    );

    runtime
        .block_on(handle.execute(AppCommand::UpdateBibleSelection {
            translation_id: Some("bible-eng-asv".to_owned()),
            book: None,
            chapter: None,
            verse: None,
        }))
        .expect("select bible translation");
    let _ = next_event(&runtime, &mut receiver);
    assert_eq!(
        handle
            .snapshot()
            .expect("snapshot")
            .workspace
            .bible
            .reference_label(),
        "Genesis 1:1 · ASV"
    );

    let reset = runtime
        .block_on(handle.execute(AppCommand::ResetPreviewWorkspace))
        .expect("reset preview workspace");
    assert!(matches!(
        reset,
        CommandOutcome::WorkspaceUpdated {
            change: app_state::WorkspaceChange::WorkspaceReset
        }
    ));
    let _ = next_event(&runtime, &mut receiver);
    let snapshot = handle.snapshot().expect("snapshot");
    assert_eq!(
        snapshot
            .workspace
            .selected_slide()
            .map(|(_, slide)| slide.title.as_str()),
        Some("This Week at Church")
    );
    assert_eq!(snapshot.workspace.media_query, "");

    let report = host.shutdown().expect("shutdown");
    assert!(report.session_closed);
}

#[test]
fn failed_persistence_leaves_state_unchanged_and_publishes_a_correlated_failure() {
    let directory = tempfile::tempdir().expect("temp directory");
    let runtime = test_runtime();
    let host = boot(&directory);
    let handle = host.handle();
    let mut receiver = handle.subscribe_events().receiver;

    let config_path = std::path::PathBuf::from(handle.snapshot().expect("snapshot").config.path);
    fs::remove_file(&config_path).expect("remove config file");
    fs::create_dir(&config_path).expect("replace config file with a directory");

    let correlation = handle
        .submit(AppCommand::SetTheme {
            theme: ThemePreference::Light,
        })
        .expect("submit command");

    let failure = runtime.block_on(async {
        loop {
            let envelope = tokio::time::timeout(Duration::from_secs(15), receiver.recv())
                .await
                .expect("failure event should arrive")
                .expect("event channel should stay open");
            if matches!(envelope.event, AppEvent::CommandFailed { .. }) {
                return envelope;
            }
        }
    });

    assert_eq!(failure.correlation_id, Some(correlation));
    match failure.event {
        AppEvent::CommandFailed { command, error } => {
            assert_eq!(command, "set_theme");
            assert_eq!(error.code, "persistence");
            assert!(!error.message.is_empty());
        }
        other => panic!("unexpected event: {other:?}"),
    }

    let snapshot = handle.snapshot().expect("snapshot");
    assert_eq!(snapshot.settings.theme, ThemePreference::Dark);
    assert_eq!(snapshot.revision, 1);
    assert!(config_path.is_dir());

    let report = host.shutdown().expect("shutdown still succeeds");
    assert!(report.session_closed);
}

#[test]
fn corrupt_configuration_is_quarantined_with_a_boot_warning() {
    let directory = tempfile::tempdir().expect("temp directory");
    let (platform, directories) = platform_for(&directory);
    directories.ensure_created().expect("directories");
    fs::write(
        directories.config_dir.join(CONFIG_FILE_NAME),
        "this is not valid = [toml",
    )
    .expect("corrupt config");

    let host = CoreHost::bootstrap(CoreOptions::new(platform)).expect("bootstrap recovers");
    let snapshot = host.handle().snapshot().expect("snapshot");

    assert_eq!(snapshot.config.source, ConfigSource::Recovered);
    assert_eq!(snapshot.warnings.len(), 1);
    assert_eq!(snapshot.warnings[0].code, "config_recovered");
    assert!(snapshot.warnings[0].message.contains("preserved"));
    let config_path = directories.config_dir.join(CONFIG_FILE_NAME);
    assert!(
        config_path.is_file(),
        "a valid defaults file is written back"
    );
    let loaded = ConfigStore::new(&config_path)
        .load()
        .expect("new config loads");
    assert_eq!(loaded.source, ConfigSource::File);
    assert_eq!(loaded.config.appearance.theme, ThemePreference::Dark);

    let backups: Vec<_> = fs::read_dir(&directories.config_dir)
        .expect("config directory")
        .filter_map(Result::ok)
        .filter(|entry| entry.file_name().to_string_lossy().contains(".recovered."))
        .collect();
    assert_eq!(backups.len(), 1);

    let report = host.shutdown().expect("shutdown");
    assert!(report.session_closed);
}

#[test]
fn configuration_from_a_newer_build_stops_startup_without_overwriting_it() {
    let directory = tempfile::tempdir().expect("temp directory");
    let (platform, directories) = platform_for(&directory);
    directories.ensure_created().expect("directories");
    let config_path = directories.config_dir.join(CONFIG_FILE_NAME);
    let original = "config_version = 99\n\n[appearance]\ntheme = \"light\"\n";
    fs::write(&config_path, original).expect("future config");

    let error = CoreHost::bootstrap(CoreOptions::new(platform))
        .expect_err("future configuration must stop startup");

    assert!(matches!(
        error,
        app_core::CoreError::Config(app_config::ConfigError::UnsupportedVersion { found: 99, .. })
    ));
    assert_eq!(fs::read_to_string(&config_path).expect("file"), original);
}

#[test]
fn content_survives_a_core_restart() {
    let directory = tempfile::tempdir().expect("temp directory");
    {
        let host = boot(&directory);
        let handle = host.handle();
        let mut subscription = handle.subscribe_events().receiver;
        handle
            .submit(AppCommand::Content {
                action: Box::new(app_commands::ContentAction::CreatePresentation {
                    title: "Easter Sunday".to_owned(),
                }),
            })
            .expect("submit create");
        let boot = next_event(&test_runtime(), &mut subscription);
        assert!(matches!(boot.event, AppEvent::ContentChanged { .. }));
        // Add a slide and a text object through the editor command boundary.
        handle
            .submit(AppCommand::Content {
                action: Box::new(app_commands::ContentAction::EditPresentation {
                    edit: app_commands::PresentationEdit::AddSlide,
                }),
            })
            .expect("submit add slide");
        let _ = next_event(&test_runtime(), &mut subscription);
        let snapshot = handle.snapshot().expect("snapshot");
        let created = snapshot
            .content
            .presentations
            .iter()
            .find(|presentation| presentation.metadata.title == "Easter Sunday")
            .expect("created presentation");
        assert_eq!(created.slides.len(), 2);
        let report = host.shutdown_with_window_size(1280, 800).expect("shutdown");
        assert!(report.session_closed);
    }
    let restarted = boot(&directory);
    let snapshot = restarted.handle().snapshot().expect("snapshot");
    let restored = snapshot
        .content
        .presentations
        .iter()
        .find(|presentation| presentation.metadata.title == "Easter Sunday")
        .expect("presentation must survive restart");
    assert_eq!(restored.slides.len(), 2);
    assert!(
        snapshot
            .content
            .presentations
            .iter()
            .any(|presentation| presentation.metadata.title == "Welcome")
    );
    // The legacy studio projection is rebuilt from durable content.
    assert!(
        snapshot
            .workspace
            .presentations
            .iter()
            .any(|presentation| presentation.title == "Easter Sunday")
    );
    assert_eq!(snapshot.storage.schema_version, 3);
    let _ = restarted.shutdown();
}
#[test]
fn phase3_metadata_and_bible_state_survive_restart() {
    let directory = tempfile::tempdir().expect("temp directory");
    let runtime = test_runtime();
    let profile = r#"{"name":"Grace Church","tagline":"Welcome","logoUrl":""}"#;
    {
        let host = boot(&directory);
        let handle = host.handle();
        let mut receiver = handle.subscribe_events().receiver;
        handle
            .submit(AppCommand::SetMetadata {
                key: "church.profile".to_owned(),
                value: profile.to_owned(),
            })
            .expect("submit metadata");
        let event = next_event(&runtime, &mut receiver);
        match event.event {
            AppEvent::MetadataChanged { key, value, .. } => {
                assert_eq!(key, "church.profile");
                assert_eq!(value, profile);
            }
            other => panic!("unexpected event: {other:?}"),
        }
        let snapshot = handle.snapshot().expect("snapshot");
        assert_eq!(
            snapshot.metadata.get("church.profile").map(String::as_str),
            Some(profile)
        );
        assert_eq!(snapshot.content.bible.catalog.len(), 14);
        assert_eq!(snapshot.content.bible.translations.len(), 14);

        // Secrets are rejected at the core command boundary.
        let error = runtime
            .block_on(handle.execute(AppCommand::SetMetadata {
                key: "stream_key".to_owned(),
                value: "must-not-store".to_owned(),
            }))
            .expect_err("secret metadata must be rejected");
        assert!(error.to_string().contains("secret"));
        assert!(!handle
            .snapshot()
            .expect("snapshot")
            .metadata
            .contains_key("stream_key"));

        // Uninstall a bundled translation before shutdown.
        handle
            .submit(AppCommand::Content {
                action: Box::new(app_commands::ContentAction::UninstallBibleTranslation {
                    id: "bible-eng-esv".to_owned(),
                }),
            })
            .expect("submit uninstall");
        let _ = next_event(&runtime, &mut receiver);
        assert_eq!(
            handle
                .snapshot()
                .expect("snapshot")
                .content
                .bible
                .translations
                .len(),
            13
        );
        let report = host.shutdown().expect("shutdown");
        assert!(report.session_closed);
    }

    let restarted = boot(&directory);
    let handle = restarted.handle();
    let mut receiver = handle.subscribe_events().receiver;
    let snapshot = handle.snapshot().expect("restarted snapshot");
    assert_eq!(
        snapshot.metadata.get("church.profile").map(String::as_str),
        Some(profile),
        "metadata must survive restart"
    );
    assert_eq!(
        snapshot.content.bible.catalog.len(),
        14,
        "manifest catalogue is always present"
    );
    assert_eq!(
        snapshot.content.bible.translations.len(),
        13,
        "uninstalled bundled translation stays uninstalled"
    );
    assert!(snapshot
        .content
        .bible
        .translations
        .iter()
        .any(|translation| translation.id == "bible-eng-asv"));
    assert!(!snapshot
        .content
        .bible
        .translations
        .iter()
        .any(|translation| translation.id == "bible-eng-esv"));

    // The bundled installer restores the removed verification text.
    handle
        .submit(AppCommand::Content {
            action: Box::new(app_commands::ContentAction::InstallBundledBibleTranslation {
                id: "bible-eng-esv".to_owned(),
            }),
        })
        .expect("submit restore");
    let _ = next_event(&runtime, &mut receiver);
    let restored = handle
        .snapshot()
        .expect("snapshot")
        .content
        .bible
        .translations
        .into_iter()
        .find(|translation| translation.id == "bible-eng-esv")
        .expect("ESV restored");
    assert!(restored.bundled);
    assert!(restored.complete);
    let report = restarted.shutdown().expect("shutdown");
    assert!(report.session_closed);
}
