//! Authoritative application state and its serializable read model.
//!
//! Only the application core mutates [`AppState`]. UI code receives immutable
//! [`AppSnapshot`] values and event notifications; it never owns a second
//! mutable copy of these fields.

use std::collections::BTreeMap;
use std::fmt;

use app_config::{AppConfig, ConfigSource, NavigationSection, ThemePreference};
use chrono::{DateTime, Utc};
use content::{ContentReadModel, ContentWorkspace};
use serde::{Deserialize, Serialize};
use thiserror::Error;

pub mod workspace;
pub use workspace::*;

/// Lifecycle of the application core.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LifecycleState {
    /// The core is assembling subsystems and has not opened its command loop.
    Initializing,
    /// All core subsystems are initialized and commands are accepted.
    Ready,
    /// A graceful shutdown is ending the active session.
    ShuttingDown,
    /// All shutdown work is complete.
    Stopped,
}

impl LifecycleState {
    /// Operator-facing label.
    pub const fn label(self) -> &'static str {
        match self {
            Self::Initializing => "Starting",
            Self::Ready => "Ready",
            Self::ShuttingDown => "Shutting down",
            Self::Stopped => "Stopped",
        }
    }

    /// Stable identifier for diagnostics and accessibility labels.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Initializing => "initializing",
            Self::Ready => "ready",
            Self::ShuttingDown => "shutting_down",
            Self::Stopped => "stopped",
        }
    }
}

impl fmt::Display for LifecycleState {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.as_str())
    }
}

/// Registration and initialization state of a core subsystem.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SubsystemStatus {
    /// Registered but not yet initialized.
    Pending,
    /// Initialized successfully.
    Initialized,
    /// Initialization failed.
    Failed,
    /// Shut down as part of graceful termination.
    Stopped,
}

impl SubsystemStatus {
    /// Operator-facing label.
    pub const fn label(self) -> &'static str {
        match self {
            Self::Pending => "Pending",
            Self::Initialized => "Ready",
            Self::Failed => "Failed",
            Self::Stopped => "Stopped",
        }
    }

    /// Stable identifier used by the UI.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Pending => "pending",
            Self::Initialized => "initialized",
            Self::Failed => "failed",
            Self::Stopped => "stopped",
        }
    }
}

/// One registered subsystem.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SubsystemState {
    /// Stable machine identifier.
    pub id: String,
    /// Operator-facing name.
    pub name: String,
    /// One-line purpose.
    pub description: String,
    /// Version or schema descriptor.
    pub version: String,
    /// Current status.
    pub status: SubsystemStatus,
    /// Human-readable initialization detail.
    pub detail: Option<String>,
}

impl SubsystemState {
    /// Create a registered subsystem in the pending state.
    #[must_use]
    pub fn pending(
        id: impl Into<String>,
        name: impl Into<String>,
        description: impl Into<String>,
        version: impl Into<String>,
    ) -> Self {
        Self {
            id: id.into(),
            name: name.into(),
            description: description.into(),
            version: version.into(),
            status: SubsystemStatus::Pending,
            detail: None,
        }
    }

    /// Create an initialized subsystem.
    #[must_use]
    pub fn initialized(
        id: impl Into<String>,
        name: impl Into<String>,
        description: impl Into<String>,
        version: impl Into<String>,
        detail: Option<String>,
    ) -> Self {
        Self {
            status: SubsystemStatus::Initialized,
            detail,
            ..Self::pending(id, name, description, version)
        }
    }
}

/// Settings that can change while the application is running.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct SettingsSnapshot {
    /// Active interface theme.
    pub theme: ThemePreference,
    /// Section that receives navigation input.
    pub active_section: NavigationSection,
    /// Persisted outer window width in logical pixels.
    pub window_width: u16,
    /// Persisted outer window height in logical pixels.
    pub window_height: u16,
}

/// Which part of the configuration changed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SettingKey {
    /// Theme preference.
    Theme,
    /// Active navigation section.
    ActiveSection,
    /// Persisted window geometry.
    WindowSize,
}

impl SettingKey {
    /// Operator-facing label.
    pub const fn label(self) -> &'static str {
        match self {
            Self::Theme => "Theme",
            Self::ActiveSection => "Current section",
            Self::WindowSize => "Window size",
        }
    }
}

/// Platform identity captured during bootstrap.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlatformSummary {
    /// Operating system name.
    pub operating_system: String,
    /// Operating system version, when reported.
    pub version: Option<String>,
    /// CPU architecture.
    pub architecture: String,
    /// Whether the platform adapter can enumerate physical displays in this phase.
    pub display_enumeration: bool,
    /// Whether the platform adapter can enumerate media devices in this phase.
    pub device_enumeration: bool,
    /// Whether the platform adapter can send native notifications in this phase.
    pub system_notifications: bool,
}

/// Configuration facts captured during bootstrap and after each save.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConfigSummary {
    /// Schema version of the loaded configuration.
    pub version: u32,
    /// Absolute location of the configuration file.
    pub path: String,
    /// Where the loaded configuration came from.
    pub source: ConfigSource,
    /// Backup created while migrating or recovering, when applicable.
    pub backup_path: Option<String>,
}

/// A persisted application session.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SessionSummary {
    /// Database row identifier.
    pub id: i64,
    /// Time the session started.
    pub started_at: DateTime<Utc>,
    /// Time the session ended, or `None` while it is active.
    pub ended_at: Option<DateTime<Utc>>,
}

/// The session owned by this process.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SessionInfo {
    /// Database row identifier.
    pub id: i64,
    /// Time the session started.
    pub started_at: DateTime<Utc>,
}

/// Persistent storage facts.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StorageSummary {
    /// Migrated SQLite schema version.
    pub schema_version: i64,
    /// Absolute path of the SQLite database.
    pub path: String,
    /// Backup created before applying pending migrations, when applicable.
    pub migration_backup_path: Option<String>,
    /// Most recent session that existed before this launch.
    pub previous_session: Option<SessionSummary>,
    /// Number of session rows, including the active one.
    pub session_count: u64,
}

/// A warning raised while starting the application.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BootWarning {
    /// Stable warning code.
    pub code: String,
    /// Operator-facing explanation.
    pub message: String,
}

/// Immutable facts captured by the core during bootstrap.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AppInfo {
    /// Application version.
    pub app_version: String,
    /// Platform identity.
    pub platform: PlatformSummary,
    /// Configuration summary.
    pub config: ConfigSummary,
    /// Storage summary.
    pub storage: StorageSummary,
    /// Directory containing structured log files.
    pub log_directory: String,
    /// Active session.
    pub session: SessionInfo,
}

/// Complete read model delivered to the UI and diagnostic tools.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AppSnapshot {
    /// Application version.
    pub app_version: String,
    /// Current lifecycle state.
    pub lifecycle: LifecycleState,
    /// Monotonic state revision. Every state change increments it.
    pub revision: u64,
    /// Current settings.
    pub settings: SettingsSnapshot,
    /// Configuration facts.
    pub config: ConfigSummary,
    /// Platform identity.
    pub platform: PlatformSummary,
    /// Persistent storage facts.
    pub storage: StorageSummary,
    /// Active session.
    pub session: SessionInfo,
    /// Directory containing structured log files.
    pub log_directory: String,
    /// Registered subsystems and their status.
    pub subsystems: Vec<SubsystemState>,
    /// Warnings raised during bootstrap.
    pub warnings: Vec<BootWarning>,
    /// Legacy studio preview workspace projected from the durable content
    /// workspace for the restored Live Psalms shell.
    pub workspace: WorkspaceState,
    /// Durable Phase 3 presentations, songs, Bible, services, Preview/Program
    /// and outputs.
    pub content: ContentReadModel,
    /// Versioned application metadata (church profile, ticker announcements,
    /// stage message, legacy import indices and operator tool state).
    #[serde(default)]
    pub metadata: BTreeMap<String, String>,
}

/// The single authoritative state owned by the application core.
#[derive(Debug, Clone)]
pub struct AppState {
    lifecycle: LifecycleState,
    revision: u64,
    config: AppConfig,
    info: AppInfo,
    subsystems: Vec<SubsystemState>,
    warnings: Vec<BootWarning>,
    workspace: WorkspaceState,
    content: ContentWorkspace,
    metadata: BTreeMap<String, String>,
}

/// Result of a successful lifecycle transition.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LifecycleChange {
    /// State before the transition.
    pub previous: LifecycleState,
    /// State after the transition.
    pub current: LifecycleState,
    /// State revision after the transition.
    pub revision: u64,
}

/// Invalid state operation.
#[derive(Debug, Error, PartialEq, Eq)]
pub enum StateError {
    /// A lifecycle transition was requested that violates the state machine.
    #[error("invalid lifecycle transition from {from} to {to}")]
    InvalidTransition {
        /// Current state.
        from: LifecycleState,
        /// Requested state.
        to: LifecycleState,
    },
    /// Configuration being applied failed validation.
    #[error("configuration is invalid: {0}")]
    InvalidConfig(String),
    /// A preview-workspace operation was invalid or not allowed.
    #[error("invalid workspace operation: {0}")]
    InvalidWorkspaceOperation(String),
}

impl AppState {
    /// Create the initial state. Subsystems are already registered (and may be
    /// initialized) before this value is published to the UI.
    #[must_use]
    pub fn new(
        config: AppConfig,
        info: AppInfo,
        subsystems: Vec<SubsystemState>,
        warnings: Vec<BootWarning>,
    ) -> Self {
        let mut state = Self {
            lifecycle: LifecycleState::Initializing,
            revision: 0,
            config,
            info,
            subsystems,
            warnings,
            workspace: WorkspaceState::starter(),
            content: ContentWorkspace::seed(),
            metadata: BTreeMap::new(),
        };
        state.project_content_workspace();
        state
    }

    /// Current lifecycle state.
    #[must_use]
    pub const fn lifecycle(&self) -> LifecycleState {
        self.lifecycle
    }

    /// Current state revision.
    #[must_use]
    pub const fn revision(&self) -> u64 {
        self.revision
    }

    /// Current configuration document.
    #[must_use]
    pub const fn config(&self) -> &AppConfig {
        &self.config
    }

    /// Current settings projection.
    #[must_use]
    pub fn settings(&self) -> SettingsSnapshot {
        SettingsSnapshot::from(&self.config)
    }

    /// Mark initialization complete and publish the first ready revision.
    ///
    /// # Errors
    ///
    /// Returns [`StateError::InvalidTransition`] unless the state is
    /// [`LifecycleState::Initializing`].
    pub fn mark_ready(&mut self) -> Result<LifecycleChange, StateError> {
        self.transition(LifecycleState::Ready)
    }

    /// Move to the next lifecycle state, enforcing the state machine.
    ///
    /// # Errors
    ///
    /// Returns [`StateError::InvalidTransition`] for any transition not in the
    /// startup/shutdown path.
    pub fn transition(&mut self, next: LifecycleState) -> Result<LifecycleChange, StateError> {
        let allowed = matches!(
            (self.lifecycle, next),
            (LifecycleState::Initializing, LifecycleState::Ready)
                | (LifecycleState::Ready, LifecycleState::ShuttingDown)
                | (LifecycleState::ShuttingDown, LifecycleState::Stopped)
        );
        if !allowed {
            return Err(StateError::InvalidTransition {
                from: self.lifecycle,
                to: next,
            });
        }
        let previous = self.lifecycle;
        self.lifecycle = next;
        self.revision = self.revision.saturating_add(1);
        Ok(LifecycleChange {
            previous,
            current: next,
            revision: self.revision,
        })
    }

    /// Replace the configuration after validating it, returning the changed
    /// setting keys and the new revision.
    ///
    /// # Errors
    ///
    /// Returns [`StateError::InvalidConfig`] when the supplied document does
    /// not pass [`AppConfig::validate`]. The existing configuration remains.
    pub fn apply_config(&mut self, next: AppConfig) -> Result<(Vec<SettingKey>, u64), StateError> {
        next.validate()
            .map_err(|error| StateError::InvalidConfig(error.to_string()))?;
        let changed = changed_settings(&self.config, &next);
        if changed.is_empty() {
            return Ok((changed, self.revision));
        }
        self.config = next;
        self.revision = self.revision.saturating_add(1);
        Ok((changed, self.revision))
    }

    /// Whether any settings differ from `next`.
    #[must_use]
    pub fn settings_differ(&self, next: &AppConfig) -> bool {
        !changed_settings(&self.config, next).is_empty()
    }

    /// Current preview workspace.
    #[must_use]
    pub const fn workspace(&self) -> &WorkspaceState {
        &self.workspace
    }

    /// Apply one validated workspace mutation, increment the state revision
    /// and return the new workspace, the change description and the revision
    /// that the caller must publish in a `WorkspaceChanged` event.
    ///
    /// # Errors
    ///
    /// Returns the workspace validation error and leaves state untouched.
    pub fn update_workspace(
        &mut self,
        change: impl FnOnce(&mut WorkspaceState) -> Result<WorkspaceChange, StateError>,
    ) -> Result<(WorkspaceState, WorkspaceChange, u64), StateError> {
        let change = change(&mut self.workspace)?;
        self.revision = self.revision.saturating_add(1);
        Ok((self.workspace.clone(), change, self.revision))
    }

    /// Durable Phase 3 content workspace.
    #[must_use]
    pub const fn content(&self) -> &ContentWorkspace {
        &self.content
    }

    /// Replace the content workspace at startup, projecting it into the legacy
    /// studio workspace. This does not bump the state revision.
    pub fn hydrate_content(&mut self, content: ContentWorkspace) {
        self.content = content;
        self.project_content_workspace();
    }

    /// Apply a validated content mutation, project it into the studio
    /// workspace and bump the state revision.
    ///
    /// The caller must persist the content workspace before calling this
    /// method. Returns the refreshed legacy workspace, content read model and
    /// new revision.
    pub fn replace_content(
        &mut self,
        content: ContentWorkspace,
    ) -> (WorkspaceState, ContentReadModel, u64) {
        self.content = content;
        self.project_content_workspace();
        self.revision = self.revision.saturating_add(1);
        (
            self.workspace.clone(),
            self.content.read_model(),
            self.revision,
        )
    }

    /// Project durable content into the legacy studio workspace view.
    fn project_content_workspace(&mut self) {
        self.workspace.apply_content_projection(&self.content);
    }

    /// Hydrate durable application metadata loaded during bootstrap.
    pub fn hydrate_metadata(&mut self, metadata: BTreeMap<String, String>) {
        self.metadata = metadata;
    }

    /// Read durable application metadata.
    #[must_use]
    pub const fn metadata(&self) -> &BTreeMap<String, String> {
        &self.metadata
    }

    /// Apply one metadata value, bumping the state revision.
    pub fn set_metadata(&mut self, key: impl Into<String>, value: impl Into<String>) -> (String, u64) {
        let key = key.into();
        let value = value.into();
        self.metadata.insert(key.clone(), value);
        self.revision = self.revision.saturating_add(1);
        (key, self.revision)
    }

    /// Produce an immutable snapshot for delivery outside the core.
    #[must_use]
    pub fn snapshot(&self) -> AppSnapshot {
        AppSnapshot {
            app_version: self.info.app_version.clone(),
            lifecycle: self.lifecycle,
            revision: self.revision,
            settings: self.settings(),
            config: self.info.config.clone(),
            platform: self.info.platform.clone(),
            storage: self.info.storage.clone(),
            session: self.info.session.clone(),
            log_directory: self.info.log_directory.clone(),
            subsystems: self.subsystems.clone(),
            warnings: self.warnings.clone(),
            workspace: self.workspace.clone(),
            content: self.content.read_model(),
            metadata: self.metadata.clone(),
        }
    }
}

impl From<&AppConfig> for SettingsSnapshot {
    fn from(config: &AppConfig) -> Self {
        Self {
            theme: config.appearance.theme,
            active_section: config.navigation.active_section,
            window_width: config.window.width,
            window_height: config.window.height,
        }
    }
}

fn changed_settings(previous: &AppConfig, next: &AppConfig) -> Vec<SettingKey> {
    let mut changed = Vec::with_capacity(3);
    if previous.appearance.theme != next.appearance.theme {
        changed.push(SettingKey::Theme);
    }
    if previous.navigation.active_section != next.navigation.active_section {
        changed.push(SettingKey::ActiveSection);
    }
    if previous.window != next.window {
        changed.push(SettingKey::WindowSize);
    }
    changed
}

#[cfg(test)]
mod tests {
    use super::*;

    fn info() -> AppInfo {
        AppInfo {
            app_version: "0.1.0".to_owned(),
            platform: PlatformSummary {
                operating_system: "Linux".to_owned(),
                version: Some("test".to_owned()),
                architecture: "x86_64".to_owned(),
                display_enumeration: false,
                device_enumeration: false,
                system_notifications: false,
            },
            config: ConfigSummary {
                version: 1,
                path: "/tmp/config.toml".to_owned(),
                source: ConfigSource::File,
                backup_path: None,
            },
            storage: StorageSummary {
                schema_version: 1,
                path: "/tmp/app.db".to_owned(),
                migration_backup_path: None,
                previous_session: None,
                session_count: 1,
            },
            log_directory: "/tmp/logs".to_owned(),
            session: SessionInfo {
                id: 1,
                started_at: DateTime::from_timestamp(0, 0).expect("epoch"),
            },
        }
    }

    fn state() -> AppState {
        AppState::new(
            AppConfig::default(),
            info(),
            vec![SubsystemState::initialized(
                "storage",
                "Storage",
                "SQLite",
                "schema v1",
                None,
            )],
            Vec::new(),
        )
    }

    #[test]
    fn lifecycle_follows_the_declared_state_machine() {
        let mut state = state();
        assert_eq!(state.lifecycle(), LifecycleState::Initializing);
        assert_eq!(state.revision(), 0);

        let ready = state.mark_ready().expect("ready transition");
        assert_eq!(ready.previous, LifecycleState::Initializing);
        assert_eq!(ready.current, LifecycleState::Ready);
        assert_eq!(ready.revision, 1);

        assert_eq!(
            state.transition(LifecycleState::Ready).expect_err("repeat"),
            StateError::InvalidTransition {
                from: LifecycleState::Ready,
                to: LifecycleState::Ready,
            }
        );
        let shutting_down = state
            .transition(LifecycleState::ShuttingDown)
            .expect("shutdown transition");
        assert_eq!(shutting_down.revision, 2);
        let stopped = state
            .transition(LifecycleState::Stopped)
            .expect("stopped transition");
        assert_eq!(stopped.revision, 3);
    }

    #[test]
    fn config_changes_are_diffed_and_revisioned() {
        let mut state = state();
        let mut next = state.config().clone();
        assert!(state.apply_config(next.clone()).expect("noop").0.is_empty());
        assert_eq!(state.revision(), 0);

        next.appearance.theme = ThemePreference::Light;
        let (changed, revision) = state.apply_config(next).expect("theme change");
        assert_eq!(changed, vec![SettingKey::Theme]);
        assert_eq!(revision, 1);
        assert_eq!(state.settings().theme, ThemePreference::Light);

        let mut window = state.config().clone();
        window.window.width = 1600;
        let (changed, revision) = state.apply_config(window).expect("window change");
        assert_eq!(changed, vec![SettingKey::WindowSize]);
        assert_eq!(revision, 2);
    }

    #[test]
    fn snapshot_contains_everything_needed_by_the_ui() {
        let mut state = state();
        state.mark_ready().expect("ready");
        let snapshot = state.snapshot();
        assert_eq!(snapshot.lifecycle, LifecycleState::Ready);
        assert_eq!(snapshot.revision, 1);
        assert_eq!(snapshot.settings, SettingsSnapshot::from(state.config()));
        assert_eq!(snapshot.subsystems.len(), 1);
        assert_eq!(snapshot.app_version, "0.1.0");
    }
}
