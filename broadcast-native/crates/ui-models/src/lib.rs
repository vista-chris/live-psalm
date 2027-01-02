//! Read-only presentation model for the Slint interface.
//!
//! [`UiState`] starts from an authoritative [`AppSnapshot`] and folds later
//! [`EventEnvelope`] values into that projection. It never writes application
//! state; the core is the only owner of authoritative state.

use app_events::{AppEvent, EventEnvelope, FailureInfo, NoticeLevel};
use app_state::{
    AppSnapshot, BootWarning, LifecycleState, SettingKey, SettingsSnapshot, SubsystemState,
    SubsystemStatus, WorkspaceChange, WorkspaceState,
};
use chrono::{DateTime, Local, Utc};

/// Maximum number of activity rows retained by the UI.
pub const MAX_ACTIVITY_ITEMS: usize = 100;

/// Visual tone for an activity row or notice.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Tone {
    /// Neutral information.
    Neutral,
    /// A successful state transition.
    Success,
    /// Something needs attention.
    Warning,
    /// An operation failed.
    Error,
}

impl Tone {
    /// Stable identifier consumed by the Slint binding.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Neutral => "neutral",
            Self::Success => "success",
            Self::Warning => "warning",
            Self::Error => "error",
        }
    }
}

/// A single row in the Diagnostics activity list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ActivityItem {
    /// Monotonic event sequence from the core.
    pub sequence: u64,
    /// Local time for display.
    pub time: String,
    /// Full timestamp in the operator's local timezone.
    pub timestamp: String,
    /// Short human title.
    pub title: String,
    /// One-line supporting detail.
    pub detail: String,
    /// Event name from the core.
    pub event_name: String,
    /// Correlation identifier, rendered as a string.
    pub correlation_id: Option<String>,
    /// Visual tone.
    pub tone: Tone,
}

/// Transient banner shown above the active page.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UiNotice {
    /// Visual tone.
    pub tone: Tone,
    /// Message shown to the operator.
    pub message: String,
}

/// UI projection of the core's read model plus bounded activity history.
#[derive(Debug, Clone)]
pub struct UiState {
    /// Latest authoritative snapshot known to the UI.
    pub snapshot: AppSnapshot,
    /// Recent events, newest first.
    pub activity: Vec<ActivityItem>,
    /// Transient failure or notice banner.
    pub notice: Option<UiNotice>,
}

impl UiState {
    /// Build initial UI state from the bootstrap snapshot and the event history
    /// captured with the subscription.
    #[must_use]
    pub fn new(snapshot: AppSnapshot, history: &[EventEnvelope]) -> Self {
        let activity: Vec<ActivityItem> = history
            .iter()
            .rev()
            .take(MAX_ACTIVITY_ITEMS)
            .map(activity_from_envelope)
            .collect();
        Self {
            snapshot,
            activity,
            notice: None,
        }
    }

    /// Fold one event into the projection.
    ///
    /// State-bearing events are applied only when their revision is newer than
    /// the snapshot, which makes duplicate delivery harmless. Events that were
    /// already reflected in the bootstrap snapshot still appear in activity
    /// history but do not regress state.
    pub fn apply(&mut self, envelope: &EventEnvelope) {
        self.record_activity(envelope);
        match &envelope.event {
            AppEvent::LifecycleChanged {
                current, revision, ..
            } => {
                if *revision > self.snapshot.revision {
                    self.snapshot.lifecycle = *current;
                    self.snapshot.revision = *revision;
                }
            }
            AppEvent::SettingsChanged {
                settings, revision, ..
            } => {
                if *revision > self.snapshot.revision {
                    self.snapshot.settings = *settings;
                    self.snapshot.revision = *revision;
                    if self
                        .notice
                        .as_ref()
                        .is_some_and(|notice| notice.tone == Tone::Error)
                    {
                        self.notice = None;
                    }
                }
            }
            AppEvent::WorkspaceChanged {
                workspace,
                revision,
                ..
            } => {
                if *revision > self.snapshot.revision {
                    self.snapshot.workspace = (**workspace).clone();
                    self.snapshot.revision = *revision;
                    if self
                        .notice
                        .as_ref()
                        .is_some_and(|notice| notice.tone == Tone::Error)
                    {
                        self.notice = None;
                    }
                }
            }
            AppEvent::ContentChanged {
                workspace,
                content,
                revision,
                ..
            } => {
                if *revision > self.snapshot.revision {
                    self.snapshot.workspace = (**workspace).clone();
                    self.snapshot.content = (**content).clone();
                    self.snapshot.revision = *revision;
                    if self
                        .notice
                        .as_ref()
                        .is_some_and(|notice| notice.tone == Tone::Error)
                    {
                        self.notice = None;
                    }
                }
            }
            AppEvent::MetadataChanged {
                key,
                value,
                revision,
            } => {
                if *revision > self.snapshot.revision {
                    self.snapshot
                        .metadata
                        .insert(key.clone(), value.clone());
                    self.snapshot.revision = *revision;
                    if self
                        .notice
                        .as_ref()
                        .is_some_and(|notice| notice.tone == Tone::Error)
                    {
                        self.notice = None;
                    }
                }
            }
            AppEvent::StateResynced { snapshot } => {
                if snapshot.revision >= self.snapshot.revision {
                    self.snapshot = (**snapshot).clone();
                    self.notice = None;
                }
            }
            AppEvent::CommandFailed { command, error } => {
                self.notice = Some(UiNotice {
                    tone: Tone::Error,
                    message: format!("{command} failed: {}", error.message),
                });
            }
            AppEvent::Notice {
                level,
                code: _,
                message,
            } => {
                self.notice = Some(UiNotice {
                    tone: tone_from_notice(*level),
                    message: message.clone(),
                });
            }
        }
    }

    /// Current navigation section requested by authoritative state.
    #[must_use]
    pub fn active_section(&self) -> app_config::NavigationSection {
        self.snapshot.settings.active_section
    }

    /// Active theme requested by authoritative state.
    #[must_use]
    pub fn theme(&self) -> app_config::ThemePreference {
        self.snapshot.settings.theme
    }

    /// Whether the core is accepting commands.
    #[must_use]
    pub fn is_ready(&self) -> bool {
        self.snapshot.lifecycle == LifecycleState::Ready
    }

    /// Number of initialized subsystems.
    #[must_use]
    pub fn ready_subsystem_count(&self) -> usize {
        self.snapshot
            .subsystems
            .iter()
            .filter(|subsystem| subsystem.status == SubsystemStatus::Initialized)
            .count()
    }

    /// All subsystem rows for the overview.
    #[must_use]
    pub fn subsystems(&self) -> &[SubsystemState] {
        &self.snapshot.subsystems
    }

    /// Bootstrap warnings that remain relevant for the operator.
    #[must_use]
    pub fn warnings(&self) -> &[BootWarning] {
        &self.snapshot.warnings
    }

    fn record_activity(&mut self, envelope: &EventEnvelope) {
        if self
            .activity
            .first()
            .is_some_and(|item| item.sequence == envelope.sequence)
        {
            return;
        }
        self.activity.insert(0, activity_from_envelope(envelope));
        self.activity.truncate(MAX_ACTIVITY_ITEMS);
    }
}

/// Convert a UTC event time to a short local display time.
#[must_use]
pub fn format_local_time(timestamp: DateTime<Utc>) -> (String, String) {
    let local = timestamp.with_timezone(&Local);
    (
        local.format("%H:%M:%S").to_string(),
        local.format("%Y-%m-%d %H:%M:%S %Z").to_string(),
    )
}

fn tone_from_notice(level: NoticeLevel) -> Tone {
    match level {
        NoticeLevel::Info => Tone::Neutral,
        NoticeLevel::Warning => Tone::Warning,
        NoticeLevel::Error => Tone::Error,
    }
}

fn tone_from_event(event: &AppEvent) -> Tone {
    match event {
        AppEvent::LifecycleChanged { current, .. } => match current {
            LifecycleState::Ready => Tone::Success,
            LifecycleState::Initializing => Tone::Neutral,
            LifecycleState::ShuttingDown | LifecycleState::Stopped => Tone::Neutral,
        },
        AppEvent::SettingsChanged { .. }
        | AppEvent::WorkspaceChanged { .. }
        | AppEvent::ContentChanged { .. }
        | AppEvent::MetadataChanged { .. }
        | AppEvent::StateResynced { .. } => Tone::Success,
        AppEvent::CommandFailed { .. } => Tone::Error,
        AppEvent::Notice { level, .. } => tone_from_notice(*level),
    }
}

fn describe_event(event: &AppEvent) -> (String, String) {
    match event {
        AppEvent::LifecycleChanged {
            previous,
            current,
            revision,
        } => {
            let title = match current {
                LifecycleState::Initializing => "Initializing",
                LifecycleState::Ready => "Application ready",
                LifecycleState::ShuttingDown => "Shutting down",
                LifecycleState::Stopped => "Application stopped",
            };
            (
                title.to_owned(),
                format!(
                    "{} to {} · revision {revision}",
                    previous.label(),
                    current.label()
                ),
            )
        }
        AppEvent::SettingsChanged {
            settings, changed, ..
        } => {
            let parts: Vec<String> = changed
                .iter()
                .map(|key| describe_setting(*key, settings))
                .collect();
            (
                "Settings updated".to_owned(),
                if parts.is_empty() {
                    "No values changed".to_owned()
                } else {
                    parts.join(" · ")
                },
            )
        }
        AppEvent::WorkspaceChanged {
            workspace, changed, ..
        } => (
            "Workspace updated".to_owned(),
            describe_workspace_change(changed, workspace),
        ),
        AppEvent::ContentChanged {
            workspace, changed, ..
        } => (
            "Content updated".to_owned(),
            describe_workspace_change(changed, workspace),
        ),
        AppEvent::MetadataChanged { key, revision, .. } => (
            "Metadata updated".to_owned(),
            format!("{key} · revision {revision}"),
        ),
        AppEvent::StateResynced { snapshot } => {
            let ready = snapshot
                .subsystems
                .iter()
                .filter(|subsystem| subsystem.status == SubsystemStatus::Initialized)
                .count();
            (
                "State resynchronized".to_owned(),
                format!(
                    "Revision {} · {ready} subsystem(s) ready",
                    snapshot.revision
                ),
            )
        }
        AppEvent::CommandFailed { command, error } => ("Command failed".to_owned(), {
            let FailureInfo { code, message } = error;
            format!("{command} · {code} · {message}")
        }),
        AppEvent::Notice { code, message, .. } => {
            ("Notice".to_owned(), format!("{code} · {message}"))
        }
    }
}

fn describe_workspace_change(change: &WorkspaceChange, workspace: &WorkspaceState) -> String {
    let presentation_title = |id: &str| {
        workspace
            .presentations
            .iter()
            .find(|entry| entry.id == id)
            .map(|entry| entry.title.clone())
            .unwrap_or_else(|| id.to_owned())
    };
    let scene_name = |id: &str| {
        workspace
            .scenes
            .iter()
            .find(|entry| entry.id == id)
            .map(|entry| entry.name.clone())
            .unwrap_or_else(|| id.to_owned())
    };
    match change {
        WorkspaceChange::PresentationSelected { presentation_id } => {
            format!(
                "Opened presentation: {}",
                presentation_title(presentation_id)
            )
        }
        WorkspaceChange::SlideSelected { slide_id, .. } => {
            let title = workspace
                .selected_slide()
                .map(|(_, slide)| slide.title.clone())
                .filter(|_| workspace.selected_slide_id.as_deref() == Some(slide_id.as_str()))
                .unwrap_or_else(|| slide_id.clone());
            format!("Selected slide: {title}")
        }
        WorkspaceChange::SlideUpdated { title, .. } => format!("Slide updated: {title}"),
        WorkspaceChange::SceneSelected { scene_id } => {
            format!("Scene selected: {}", scene_name(scene_id))
        }
        WorkspaceChange::LayerSelectionChanged { selected_count, .. } => {
            if *selected_count == 0 {
                "Layer selection cleared".to_owned()
            } else {
                format!("{selected_count} layer(s) selected")
            }
        }
        WorkspaceChange::LayerUpdated { layer_name, .. } => {
            format!("Layer updated: {layer_name}")
        }
        WorkspaceChange::LayerAdded { layer_name, .. } => {
            format!("Added to scene: {layer_name}")
        }
        WorkspaceChange::SelectionAligned { mode, moved } => {
            format!("{} · {moved} layer(s) moved", mode.label())
        }
        WorkspaceChange::SnapChanged { enabled } => {
            if *enabled {
                "Snap to grid enabled".to_owned()
            } else {
                "Snap to grid disabled".to_owned()
            }
        }
        WorkspaceChange::MediaSelectionChanged { media_id } => match media_id {
            Some(id) => {
                let name = workspace
                    .media
                    .iter()
                    .find(|entry| &entry.id == id)
                    .map(|entry| entry.name.clone())
                    .unwrap_or_else(|| id.clone());
                format!("Media selected: {name}")
            }
            None => "Media selection cleared".to_owned(),
        },
        WorkspaceChange::MediaBrowserChanged { folder, query } => {
            if query.trim().is_empty() {
                format!("Media folder: {}", folder.label())
            } else {
                format!("Media folder: {} · Search: {query}", folder.label())
            }
        }
        WorkspaceChange::SongSelected { song_id } => {
            let title = workspace
                .songs
                .iter()
                .find(|entry| &entry.id == song_id)
                .map(|entry| entry.title.clone())
                .unwrap_or_else(|| song_id.clone());
            format!("Song selected: {title}")
        }
        WorkspaceChange::SongQueryChanged { query } => {
            if query.trim().is_empty() {
                "Song search cleared".to_owned()
            } else {
                format!("Song search: {query}")
            }
        }
        WorkspaceChange::BibleSelectionChanged { reference, .. } => {
            format!("Bible selection: {reference}")
        }
        WorkspaceChange::ServiceItemSelected { item_id } => {
            let title = workspace
                .service_plan
                .iter()
                .find(|entry| &entry.id == item_id)
                .map(|entry| entry.title.clone())
                .unwrap_or_else(|| item_id.clone());
            format!("Service item selected: {title}")
        }
        WorkspaceChange::WorkspaceReset => "Starter preview workspace restored".to_owned(),
        WorkspaceChange::ContentChanged { summary } => {
            format!("Content updated: {summary}")
        }
    }
}

fn describe_setting(key: SettingKey, settings: &SettingsSnapshot) -> String {
    match key {
        SettingKey::Theme => format!("Theme: {}", settings.theme.label()),
        SettingKey::ActiveSection => {
            format!("Section: {}", settings.active_section.label())
        }
        SettingKey::WindowSize => {
            format!(
                "Window: {} × {}",
                settings.window_width, settings.window_height
            )
        }
    }
}

fn activity_from_envelope(envelope: &EventEnvelope) -> ActivityItem {
    let (short_time, timestamp) = format_local_time(envelope.occurred_at);
    let (title, detail) = describe_event(&envelope.event);
    ActivityItem {
        sequence: envelope.sequence,
        time: short_time,
        timestamp,
        title,
        detail,
        event_name: envelope.event.name().to_owned(),
        correlation_id: envelope.correlation_id.map(|id| id.to_string()),
        tone: tone_from_event(&envelope.event),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use app_config::{ConfigSource, NavigationSection, ThemePreference};
    use app_events::CorrelationId;
    use app_state::{
        ConfigSummary, PlatformSummary, SessionInfo, SettingsSnapshot, StorageSummary,
    };
    use chrono::TimeZone;

    fn snapshot(revision: u64, lifecycle: LifecycleState) -> AppSnapshot {
        let started_at = Utc
            .with_ymd_and_hms(2026, 12, 14, 10, 30, 0)
            .single()
            .expect("fixed timestamp");
        AppSnapshot {
            app_version: "0.1.0".to_owned(),
            lifecycle,
            revision,
            settings: SettingsSnapshot {
                theme: ThemePreference::Dark,
                active_section: NavigationSection::Dashboard,
                window_width: 1440,
                window_height: 900,
            },
            config: ConfigSummary {
                version: 1,
                path: "/tmp/config.toml".to_owned(),
                source: ConfigSource::File,
                backup_path: None,
            },
            platform: PlatformSummary {
                operating_system: "Linux".to_owned(),
                version: Some("test".to_owned()),
                architecture: "x86_64".to_owned(),
                display_enumeration: false,
                device_enumeration: false,
                system_notifications: false,
            },
            storage: StorageSummary {
                schema_version: 1,
                path: "/tmp/live-psalm.db".to_owned(),
                migration_backup_path: None,
                previous_session: None,
                session_count: 1,
            },
            session: SessionInfo { id: 1, started_at },
            log_directory: "/tmp/logs".to_owned(),
            subsystems: Vec::new(),
            warnings: Vec::new(),
            workspace: WorkspaceState::starter(),
            content: content::ContentWorkspace::seed().read_model(),
            metadata: std::collections::BTreeMap::new(),
        }
    }

    fn envelope(sequence: u64, event: AppEvent) -> EventEnvelope {
        EventEnvelope {
            sequence,
            occurred_at: DateTime::from_timestamp(1_797_000_000 + sequence as i64, 0)
                .expect("fixed timestamp"),
            correlation_id: Some(CorrelationId::new()),
            event,
        }
    }

    #[test]
    fn bootstrap_history_appears_in_activity_without_regressing_state() {
        let ready_event = envelope(
            1,
            AppEvent::LifecycleChanged {
                previous: LifecycleState::Initializing,
                current: LifecycleState::Ready,
                revision: 1,
            },
        );
        let state = UiState::new(snapshot(1, LifecycleState::Ready), &[ready_event]);

        assert_eq!(state.snapshot.revision, 1);
        assert_eq!(state.snapshot.lifecycle, LifecycleState::Ready);
        assert_eq!(state.activity.len(), 1);
        assert_eq!(state.activity[0].sequence, 1);
        assert_eq!(state.activity[0].title, "Application ready");
        assert_eq!(state.activity[0].tone, Tone::Success);
        assert!(state.notice.is_none());
    }

    #[test]
    fn settings_event_advances_state_and_clears_a_failure_banner() {
        let mut state = UiState::new(snapshot(1, LifecycleState::Ready), &[]);
        let failure = envelope(
            2,
            AppEvent::CommandFailed {
                command: "set_theme".to_owned(),
                error: FailureInfo {
                    code: "persistence".to_owned(),
                    message: "disk is full".to_owned(),
                },
            },
        );
        state.apply(&failure);
        assert_eq!(
            state.notice.as_ref().map(|notice| notice.tone),
            Some(Tone::Error)
        );
        assert_eq!(state.snapshot.settings.theme, ThemePreference::Dark);

        let settings = SettingsSnapshot {
            theme: ThemePreference::Light,
            active_section: NavigationSection::Activity,
            window_width: 1440,
            window_height: 900,
        };
        state.apply(&envelope(
            3,
            AppEvent::SettingsChanged {
                settings,
                changed: vec![SettingKey::Theme, SettingKey::ActiveSection],
                revision: 2,
            },
        ));

        assert_eq!(state.snapshot.settings, settings);
        assert_eq!(state.snapshot.revision, 2);
        assert_eq!(state.active_section(), NavigationSection::Activity);
        assert_eq!(state.theme(), ThemePreference::Light);
        assert!(state.notice.is_none());
        assert_eq!(state.activity[0].title, "Settings updated");
        assert!(state.activity[0].detail.contains("Theme: Light"));
        assert!(state.activity[0].detail.contains("Section: Activity"));
    }

    #[test]
    fn stale_state_events_do_not_regress_the_snapshot_but_stay_in_activity() {
        let mut state = UiState::new(snapshot(5, LifecycleState::Ready), &[]);
        state.apply(&envelope(
            10,
            AppEvent::LifecycleChanged {
                previous: LifecycleState::Initializing,
                current: LifecycleState::Ready,
                revision: 4,
            },
        ));
        assert_eq!(state.snapshot.revision, 5);
        assert_eq!(state.activity.len(), 1);
    }

    #[test]
    fn state_resynchronization_replaces_the_snapshot_only_when_not_stale() {
        let mut state = UiState::new(snapshot(2, LifecycleState::Ready), &[]);
        let older = snapshot(1, LifecycleState::Ready);
        state.apply(&envelope(
            3,
            AppEvent::StateResynced {
                snapshot: Box::new(older),
            },
        ));
        assert_eq!(state.snapshot.revision, 2);

        let mut newer = snapshot(7, LifecycleState::Ready);
        newer.settings.theme = ThemePreference::Light;
        state.apply(&envelope(
            4,
            AppEvent::StateResynced {
                snapshot: Box::new(newer),
            },
        ));
        assert_eq!(state.snapshot.revision, 7);
        assert_eq!(state.snapshot.settings.theme, ThemePreference::Light);
        assert!(state.notice.is_none());
    }

    #[test]
    fn notices_map_to_banner_tones() {
        let mut state = UiState::new(snapshot(1, LifecycleState::Ready), &[]);
        state.apply(&envelope(
            2,
            AppEvent::Notice {
                level: NoticeLevel::Warning,
                code: "test_warning".to_owned(),
                message: "Take care".to_owned(),
            },
        ));
        assert_eq!(
            state.notice.as_ref().map(|notice| notice.tone),
            Some(Tone::Warning)
        );
        state.apply(&envelope(
            3,
            AppEvent::Notice {
                level: NoticeLevel::Error,
                code: "test_error".to_owned(),
                message: "Something failed".to_owned(),
            },
        ));
        assert_eq!(
            state.notice.as_ref().map(|notice| notice.tone),
            Some(Tone::Error)
        );
    }

    #[test]
    fn activity_is_bounded_and_keeps_the_newest_events_first() {
        let mut state = UiState::new(snapshot(1, LifecycleState::Ready), &[]);
        for sequence in 1..=(MAX_ACTIVITY_ITEMS as u64 + 40) {
            state.apply(&envelope(
                sequence,
                AppEvent::Notice {
                    level: NoticeLevel::Info,
                    code: "tick".to_owned(),
                    message: "tick".to_owned(),
                },
            ));
        }
        assert_eq!(state.activity.len(), MAX_ACTIVITY_ITEMS);
        assert_eq!(
            state.activity.first().map(|item| item.sequence),
            Some(MAX_ACTIVITY_ITEMS as u64 + 40)
        );
        assert_eq!(state.activity.last().map(|item| item.sequence), Some(41));
    }

    #[test]
    fn duplicate_sequence_delivery_does_not_duplicate_activity() {
        let mut state = UiState::new(snapshot(1, LifecycleState::Ready), &[]);
        let event = envelope(
            3,
            AppEvent::Notice {
                level: NoticeLevel::Info,
                code: "test".to_owned(),
                message: "once".to_owned(),
            },
        );
        state.apply(&event);
        state.apply(&event);
        assert_eq!(state.activity.len(), 1);
    }
}
