//! Core bootstrap: directories, logging, configuration, storage and initial state.

use std::sync::{Arc, Mutex};

use app_commands::CommandDispatcher;
use app_config::{AppConfig, CONFIG_FILE_NAME, CONFIG_VERSION, ConfigSource, ConfigStore};
use app_events::{AppEvent, DEFAULT_EVENT_CAPACITY, EventBus};
use app_state::{
    AppInfo, AppSnapshot, AppState, BootWarning, ConfigSummary, PlatformSummary, SessionInfo,
    SessionSummary, StorageSummary, SubsystemState,
};
use platform::{OsFamily, PlatformAdapter};
use storage::{SessionRecord, Storage};

use crate::CoreError;
use crate::command::{CoreRequest, CoreShared, command_channel};
use crate::host::CoreOptions;
use crate::subsystem::SubsystemRegistry;

pub(crate) struct BootParts {
    pub(crate) shared: Arc<CoreShared>,
    pub(crate) sender: tokio::sync::mpsc::Sender<CoreRequest>,
    pub(crate) requests: tokio::sync::mpsc::Receiver<CoreRequest>,
    pub(crate) logging: Option<app_logging::LoggingGuard>,
}

struct ServicesParts {
    shared: Arc<CoreShared>,
    sender: tokio::sync::mpsc::Sender<CoreRequest>,
    requests: tokio::sync::mpsc::Receiver<CoreRequest>,
}

/// Initialize the core. Directory creation and file logging happen first so
/// every later failure can be written to the diagnostic log.
pub(crate) async fn bootstrap(options: CoreOptions) -> Result<BootParts, CoreError> {
    let directories = options.platform.directories().clone();
    directories.ensure_created()?;

    let logging = if options.file_logging {
        Some(app_logging::init_file_logging(
            &directories.log_dir,
            options.log_filter.as_deref(),
        )?)
    } else {
        None
    };

    match initialize_services(&options) {
        Ok(services) => Ok(BootParts {
            shared: services.shared,
            sender: services.sender,
            requests: services.requests,
            logging,
        }),
        Err(error) => {
            tracing::error!(error = %error, "application startup failed");
            drop(logging);
            Err(error)
        }
    }
}

fn initialize_services(options: &CoreOptions) -> Result<ServicesParts, CoreError> {
    let platform = &options.platform;
    let directories = platform.directories();
    let platform_info = platform.info();
    let platform_capabilities = platform.capabilities();
    let app_version = env!("CARGO_PKG_VERSION");

    tracing::info!(
        app_version,
        operating_system = %platform_info.operating_system,
        os_version = platform_info.version.as_deref().unwrap_or(""),
        architecture = %platform_info.architecture,
        os_family = platform_info.family.as_str(),
        "starting Live Psalm"
    );

    let mut registry = SubsystemRegistry::new();
    registry.register(
        "platform",
        "Platform",
        "Operating-system identity, application directories and lifecycle",
        "Native adapter",
    )?;
    registry.initialize(
        "platform",
        Some(format!(
            "{} · {}",
            platform_info.operating_system, platform_info.architecture
        )),
    )?;

    registry.register(
        "logging",
        "Logging",
        "Structured diagnostics with a daily JSONL file",
        "tracing",
    )?;
    registry.initialize(
        "logging",
        Some(if options.file_logging {
            format!("JSONL files in {}", directories.log_dir.display())
        } else {
            "Host-provided logging subscriber".to_owned()
        }),
    )?;

    // ---- Configuration -------------------------------------------------
    let config_store = ConfigStore::new(directories.config_dir.join(CONFIG_FILE_NAME));
    let config_load = config_store.load()?;
    if matches!(
        config_load.source,
        ConfigSource::Defaults | ConfigSource::Recovered
    ) {
        config_store.save(&config_load.config)?;
    }
    let mut warnings = Vec::new();
    if let Some(message) = &config_load.warning {
        tracing::warn!(
            source = ?config_load.source,
            backup = config_load
                .backup_path
                .as_ref()
                .map(|path| path.display().to_string()),
            "configuration required attention: {message}"
        );
        warnings.push(BootWarning {
            code: config_warning_code(config_load.source).to_owned(),
            message: message.clone(),
        });
    }
    tracing::info!(
        path = %config_store.path().display(),
        source = ?config_load.source,
        config_version = config_load.config.config_version,
        "configuration ready"
    );

    registry.register(
        "configuration",
        "Configuration",
        "Versioned preferences with atomic saves and migration backups",
        &format!("Config v{CONFIG_VERSION}"),
    )?;
    registry.initialize(
        "configuration",
        Some(format!(
            "{} · {}",
            config_load.source.label(),
            config_store.path().display()
        )),
    )?;

    // ---- Storage -------------------------------------------------------
    let database_path = directories.data_dir.join("live-psalm.db");
    let backup_directory = directories.data_dir.join("backups");
    let storage = Storage::open(&database_path, &backup_directory)?;
    let schema_version = storage.schema_version();
    let previous_session = storage.latest_session()?.map(session_summary);
    let platform_descriptor = format!(
        "{} {} · {} {}",
        platform_info.family.as_str(),
        platform_info.architecture,
        platform_info.operating_system,
        platform_info.version.as_deref().unwrap_or("")
    );
    let session = storage.begin_session(app_version, platform_descriptor.trim())?;
    let session_count = storage.session_count()?;
    let migration_backup_path = storage
        .migration_report()
        .backup_path
        .as_ref()
        .map(|path| path.display().to_string());
    tracing::info!(
        database = %database_path.display(),
        schema_version,
        session_id = session.id,
        session_count,
        "storage ready"
    );

    registry.register(
        "storage",
        "Storage",
        "SQLite session journal, migrations and pre-migration backups",
        &format!("SQLite schema v{schema_version}"),
    )?;
    registry.initialize(
        "storage",
        Some(format!(
            "Schema v{schema_version} · session #{}",
            session.id
        )),
    )?;

    // ---- Durable content ------------------------------------------------
    let stored_documents = storage.list_content_documents()?;
    let content_records: Vec<content::ContentRecord> = stored_documents
        .iter()
        .map(|document| content::ContentRecord {
            kind: document.kind.clone(),
            id: document.id.clone(),
            schema_version: u32::try_from(document.schema_version).unwrap_or(u32::MAX),
            data: document.data.clone(),
            updated_at: document.updated_at.clone(),
        })
        .collect();
    let fresh_content = content_records.is_empty();
    let mut content_workspace = if fresh_content {
        content::ContentWorkspace::seed()
    } else {
        match content::ContentWorkspace::from_records(&content_records) {
            Ok(workspace) => workspace,
            Err(error) => {
                tracing::error!(
                    error = %error,
                    "stored content could not be loaded; starting with seed content and leaving stored records untouched"
                );
                warnings.push(BootWarning {
                    code: "content_load_failed".to_owned(),
                    message: format!(
                        "Saved presentations and libraries could not be loaded: {error}"
                    ),
                });
                content::ContentWorkspace::seed()
            }
        }
    };
    // Persist the first-run seed or any one-time workspace migrations (such
    // as newly preinstalled bundled Bible translations) immediately.
    let changes = content_workspace.take_pending_changes()?;
    if !changes.upserts.is_empty() || !changes.deletes.is_empty() {
        let upserts: Vec<storage::StoredDocument> = changes
            .upserts
            .iter()
            .map(|record| storage::StoredDocument {
                kind: record.kind.clone(),
                id: record.id.clone(),
                schema_version: i64::from(record.schema_version),
                data: record.data.clone(),
                updated_at: record.updated_at.clone(),
            })
            .collect();
        storage.apply_content_changes(&upserts, &changes.deletes)?;
    }
    registry.register(
        "content",
        "Content",
        "Presentations, songs, Bible, service planning, Preview/Program and outputs",
        "Format v1",
    )?;
    registry.initialize(
        "content",
        Some(format!(
            "{} presentations · {} songs · {} services",
            content_workspace.presentations().len(),
            content_workspace.songs().len(),
            content_workspace.services().len()
        )),
    )?;

    // ---- Immutable boot facts and initial state -------------------------
    let config_summary = ConfigSummary {
        version: config_load.config.config_version,
        path: config_store.path().display().to_string(),
        source: config_load.source,
        backup_path: config_load
            .backup_path
            .as_ref()
            .map(|path| path.display().to_string()),
    };
    let platform_summary = PlatformSummary {
        operating_system: platform_info.operating_system.clone(),
        version: platform_info.version.clone(),
        architecture: platform_info.architecture.clone(),
        display_enumeration: platform_capabilities.display_enumeration,
        device_enumeration: platform_capabilities.device_enumeration,
        system_notifications: platform_capabilities.system_notifications,
    };
    let storage_summary = StorageSummary {
        schema_version,
        path: database_path.display().to_string(),
        migration_backup_path,
        previous_session,
        session_count,
    };
    let info = AppInfo {
        app_version: app_version.to_owned(),
        platform: platform_summary,
        config: config_summary,
        storage: storage_summary,
        log_directory: directories.log_dir.display().to_string(),
        session: SessionInfo {
            id: session.id,
            started_at: session.started_at,
        },
    };

    let events = EventBus::new(DEFAULT_EVENT_CAPACITY, DEFAULT_EVENT_CAPACITY);
    let metadata = storage
        .list_metadata()?
        .into_iter()
        .map(|entry| (entry.key, entry.value))
        .collect::<std::collections::BTreeMap<_, _>>();
    let mut state = AppState::new(config_load.config, info, registry.finish(), warnings);
    state.hydrate_metadata(metadata);
    state.hydrate_content(content_workspace);
    let ready = state.mark_ready()?;
    events.emit(
        AppEvent::LifecycleChanged {
            previous: ready.previous,
            current: ready.current,
            revision: ready.revision,
        },
        None,
    )?;

    tracing::info!(
        revision = ready.revision,
        session_id = session.id,
        schema_version,
        "application ready"
    );
    if !platform_capabilities.display_enumeration {
        tracing::debug!("display enumeration is not enabled in this phase");
    }
    if !platform_capabilities.device_enumeration {
        tracing::debug!("device enumeration is not enabled in this phase");
    }
    if !platform_capabilities.system_notifications {
        tracing::debug!("system notifications are not enabled in this phase");
    }

    let (sender, requests) = command_channel();
    let shared = Arc::new(CoreShared {
        state: Mutex::new(state),
        config: config_store,
        storage,
        events,
        dispatcher: CommandDispatcher::with_default_handlers(),
    });

    Ok(ServicesParts {
        shared,
        sender,
        requests,
    })
}

fn config_warning_code(source: ConfigSource) -> &'static str {
    match source {
        ConfigSource::Recovered => "config_recovered",
        ConfigSource::Migrated => "config_migrated",
        ConfigSource::Defaults | ConfigSource::File => "config_notice",
    }
}

fn session_summary(record: SessionRecord) -> SessionSummary {
    SessionSummary {
        id: record.id,
        started_at: record.started_at,
        ended_at: record.ended_at,
    }
}

/// Assert that the public snapshot type stays serializable and cloneable for
/// the UI boundary. This is a compile-time check, not a runtime operation.
#[allow(dead_code)]
fn _snapshot_is_send_sync() {
    fn assert_send_sync<T: Send + Sync>() {}
    assert_send_sync::<AppSnapshot>();
    assert_send_sync::<AppConfig>();
    assert_send_sync::<SubsystemState>();
    assert_send_sync::<OsFamily>();
    assert_send_sync::<Arc<dyn PlatformAdapter>>();
}
