//! Typed application events and the bounded in-process event bus.
//!
//! Events describe changes that have already been committed to
//! [`app_state::AppState`]. They are delivered through a Tokio broadcast
//! channel, and the bus keeps a bounded recent history so a UI that subscribes
//! after bootstrap can show what happened during startup.

use std::collections::VecDeque;
use std::fmt;
use std::sync::Mutex;
use std::sync::PoisonError;

use app_state::{
    AppSnapshot, LifecycleState, SettingKey, SettingsSnapshot, WorkspaceChange, WorkspaceState,
};
use chrono::{DateTime, Utc};
use content::ContentReadModel;
use serde::{Deserialize, Serialize};
use thiserror::Error;
use tokio::sync::broadcast;
use uuid::Uuid;

/// Default number of events retained for both live subscribers and history.
pub const DEFAULT_EVENT_CAPACITY: usize = 512;

/// Identifier attached to a command and copied to every event it causes.
///
/// A correlation identifier lets a UI reconcile a failure notification with
/// the operation that produced it, without any shared mutable request state.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct CorrelationId(Uuid);

impl CorrelationId {
    /// Generate a new random identifier.
    #[must_use]
    pub fn new() -> Self {
        Self(Uuid::new_v4())
    }

    /// Wrap an existing UUID.
    #[must_use]
    pub const fn from_uuid(value: Uuid) -> Self {
        Self(value)
    }

    /// Underlying UUID.
    #[must_use]
    pub const fn as_uuid(self) -> Uuid {
        self.0
    }
}

impl Default for CorrelationId {
    fn default() -> Self {
        Self::new()
    }
}

impl fmt::Display for CorrelationId {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "{}", self.0)
    }
}

/// Severity of a non-state notification.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NoticeLevel {
    /// Informational notice.
    Info,
    /// A condition that deserves attention but does not stop the operation.
    Warning,
    /// An operation or subsystem failed.
    Error,
}

impl NoticeLevel {
    /// Stable identifier used by the UI.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Info => "info",
            Self::Warning => "warning",
            Self::Error => "error",
        }
    }
}

/// Serializable command failure carried by [`AppEvent::CommandFailed`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FailureInfo {
    /// Stable machine-readable error code.
    pub code: String,
    /// Operator-facing explanation.
    pub message: String,
}

/// Confirmed application changes and system notifications.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", content = "payload", rename_all = "snake_case")]
pub enum AppEvent {
    /// The lifecycle state moved to a new value.
    LifecycleChanged {
        /// Previous lifecycle state.
        previous: LifecycleState,
        /// New lifecycle state.
        current: LifecycleState,
        /// State revision after the transition.
        revision: u64,
    },
    /// One or more persistent settings changed.
    SettingsChanged {
        /// Complete settings projection after the change.
        settings: SettingsSnapshot,
        /// Keys that changed in this revision.
        changed: Vec<SettingKey>,
        /// State revision after the change.
        revision: u64,
    },
    /// The preview workspace changed. The full workspace is carried for
    /// ordered, complete UI projection updates.
    WorkspaceChanged {
        /// Complete workspace after the change.
        workspace: Box<WorkspaceState>,
        /// Description of what changed, used by activity and logs.
        changed: WorkspaceChange,
        /// State revision after the change.
        revision: u64,
    },
    /// Durable Phase 3 content changed. The legacy studio workspace projection
    /// travels with the content read model so both UI layers update atomically.
    ContentChanged {
        /// Complete projected studio workspace.
        workspace: Box<WorkspaceState>,
        /// Complete content read model.
        content: Box<ContentReadModel>,
        /// Description of the change.
        changed: WorkspaceChange,
        /// State revision after the change.
        revision: u64,
    },
    /// One durable application metadata value changed.
    MetadataChanged {
        /// Metadata key.
        key: String,
        /// New value.
        value: String,
        /// State revision after the change.
        revision: u64,
    },
    /// The complete read model, emitted in response to a resynchronization
    /// request or from a diagnostic command.
    StateResynced {
        /// Authoritative snapshot at the current revision.
        snapshot: Box<AppSnapshot>,
    },
    /// A command failed and its state was left unchanged.
    CommandFailed {
        /// Command name, such as `set_theme`.
        command: String,
        /// Typed failure projected for display and serialization.
        error: FailureInfo,
    },
    /// A system-level notice that does not change application state.
    Notice {
        /// Severity.
        level: NoticeLevel,
        /// Stable notice code.
        code: String,
        /// Operator-facing message.
        message: String,
    },
}

impl AppEvent {
    /// Stable event name used in logs and diagnostics.
    #[must_use]
    pub const fn name(&self) -> &'static str {
        match self {
            Self::LifecycleChanged { .. } => "lifecycle.changed",
            Self::SettingsChanged { .. } => "settings.changed",
            Self::WorkspaceChanged { .. } => "workspace.changed",
            Self::ContentChanged { .. } => "content.changed",
            Self::MetadataChanged { .. } => "metadata.changed",
            Self::StateResynced { .. } => "state.resynced",
            Self::CommandFailed { .. } => "command.failed",
            Self::Notice { .. } => "notice",
        }
    }

    /// State revision represented by this event, when it carries one.
    #[must_use]
    pub fn revision(&self) -> Option<u64> {
        match self {
            Self::LifecycleChanged { revision, .. }
            | Self::SettingsChanged { revision, .. }
            | Self::WorkspaceChanged { revision, .. }
            | Self::ContentChanged { revision, .. }
            | Self::MetadataChanged { revision, .. } => Some(*revision),
            Self::StateResynced { snapshot } => Some(snapshot.revision),
            Self::CommandFailed { .. } | Self::Notice { .. } => None,
        }
    }
}

/// Event plus ordering and correlation metadata.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct EventEnvelope {
    /// Monotonic event sequence assigned by the bus.
    pub sequence: u64,
    /// Time the event was published.
    pub occurred_at: DateTime<Utc>,
    /// Command that caused the event, when there is one.
    pub correlation_id: Option<CorrelationId>,
    /// Event payload.
    pub event: AppEvent,
}

/// Event bus failure.
#[derive(Debug, Error)]
pub enum EventError {
    /// The broadcast channel was closed.
    #[error("event bus is closed")]
    Closed,
}

/// A live subscription plus the history that existed when it was created.
#[derive(Debug)]
pub struct EventSubscription {
    /// Future events in publication order.
    pub receiver: broadcast::Receiver<EventEnvelope>,
    /// Recent events published before the subscription, oldest first.
    pub history: Vec<EventEnvelope>,
}

struct BusInner {
    sender: broadcast::Sender<EventEnvelope>,
    next_sequence: u64,
    history: VecDeque<EventEnvelope>,
    history_capacity: usize,
}

/// Bounded broadcast event bus with a bounded replay history.
///
/// `emit` never blocks on subscribers. A slow subscriber observes
/// [`broadcast::error::RecvError::Lagged`] and can request a fresh snapshot
/// through the command architecture. No unbounded queue exists here.
pub struct EventBus {
    inner: Mutex<BusInner>,
}

impl fmt::Debug for EventBus {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.debug_struct("EventBus").finish_non_exhaustive()
    }
}

impl EventBus {
    /// Create a bus with the given live capacity and history capacity. Both are
    /// clamped to at least one entry.
    #[must_use]
    pub fn new(capacity: usize, history_capacity: usize) -> Self {
        let capacity = capacity.max(1);
        let (sender, _) = broadcast::channel(capacity);
        Self {
            inner: Mutex::new(BusInner {
                sender,
                next_sequence: 0,
                history: VecDeque::with_capacity(history_capacity.max(1)),
                history_capacity: history_capacity.max(1),
            }),
        }
    }

    /// Publish an event and return its envelope. The event is retained in
    /// history even when no subscriber is currently listening.
    ///
    /// # Errors
    ///
    /// Currently returns [`EventError::Closed`] only if the internal lock is
    /// poisoned; subscribers receiving `Lagged` is not an emission error.
    pub fn emit(
        &self,
        event: AppEvent,
        correlation_id: Option<CorrelationId>,
    ) -> Result<EventEnvelope, EventError> {
        let mut inner = self.inner.lock().map_err(|_| EventError::Closed)?;
        inner.next_sequence = inner.next_sequence.saturating_add(1);
        let envelope = EventEnvelope {
            sequence: inner.next_sequence,
            occurred_at: Utc::now(),
            correlation_id,
            event,
        };
        if inner.history.len() == inner.history_capacity {
            inner.history.pop_front();
        }
        inner.history.push_back(envelope.clone());
        // An error only means there are no live receivers. The event remains
        // in history for subscribers that arrive later.
        let _ = inner.sender.send(envelope.clone());
        tracing::debug!(
            sequence = envelope.sequence,
            event = envelope.event.name(),
            revision = envelope.event.revision(),
            correlation_id = envelope.correlation_id.map(|id| id.to_string()),
            "event published"
        );
        Ok(envelope)
    }

    /// Subscribe to future events without history.
    #[must_use]
    pub fn subscribe(&self) -> broadcast::Receiver<EventEnvelope> {
        let inner = self.inner.lock().unwrap_or_else(PoisonError::into_inner);
        inner.sender.subscribe()
    }

    /// Atomically capture recent history and subscribe to future events.
    ///
    /// The subscription and the history snapshot are taken under the same
    /// lock, so no event can fall between them.
    #[must_use]
    pub fn subscribe_with_history(&self) -> EventSubscription {
        let inner = self.inner.lock().unwrap_or_else(PoisonError::into_inner);
        let receiver = inner.sender.subscribe();
        let history = inner.history.iter().cloned().collect();
        EventSubscription { receiver, history }
    }

    /// Number of live subscribers.
    #[must_use]
    pub fn receiver_count(&self) -> usize {
        let inner = self.inner.lock().unwrap_or_else(PoisonError::into_inner);
        inner.sender.receiver_count()
    }

    /// Most recent sequence number.
    #[must_use]
    pub fn last_sequence(&self) -> u64 {
        let inner = self.inner.lock().unwrap_or_else(PoisonError::into_inner);
        inner.next_sequence
    }
}

impl Default for EventBus {
    fn default() -> Self {
        Self::new(DEFAULT_EVENT_CAPACITY, DEFAULT_EVENT_CAPACITY)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn notice(sequence: u64) -> AppEvent {
        AppEvent::Notice {
            level: NoticeLevel::Info,
            code: "test".to_owned(),
            message: format!("notice {sequence}"),
        }
    }

    #[tokio::test]
    async fn events_reach_live_subscribers_with_sequence_and_correlation() {
        let bus = EventBus::new(8, 8);
        let mut receiver = bus.subscribe();
        let correlation = CorrelationId::new();

        let emitted = bus.emit(notice(1), Some(correlation)).expect("emit");

        assert_eq!(emitted.sequence, 1);
        assert_eq!(emitted.correlation_id, Some(correlation));
        let received = receiver.recv().await.expect("receive");
        assert_eq!(received, emitted);
    }

    #[tokio::test]
    async fn late_subscribers_receive_history_and_future_events_without_a_gap() {
        let bus = EventBus::new(8, 8);
        bus.emit(notice(1), None).expect("emit 1");
        bus.emit(notice(2), None).expect("emit 2");

        let subscription = bus.subscribe_with_history();
        let mut receiver = subscription.receiver;
        let sequences: Vec<_> = subscription
            .history
            .iter()
            .map(|item| item.sequence)
            .collect();
        assert_eq!(sequences, vec![1, 2]);

        bus.emit(notice(3), None).expect("emit 3");
        let live = receiver.recv().await.expect("live event");
        assert_eq!(live.sequence, 3);
    }

    #[test]
    fn history_is_bounded_and_retains_the_newest_events() {
        let bus = EventBus::new(4, 3);
        for index in 1..=10 {
            bus.emit(notice(index), None).expect("emit");
        }
        let subscription = bus.subscribe_with_history();
        let sequences: Vec<_> = subscription
            .history
            .iter()
            .map(|item| item.sequence)
            .collect();
        assert_eq!(sequences, vec![8, 9, 10]);
    }

    #[tokio::test]
    async fn slow_subscribers_observe_lag_instead_of_growing_memory() {
        let bus = EventBus::new(2, 4);
        let mut receiver = bus.subscribe();
        for index in 1..=5 {
            bus.emit(notice(index), None).expect("emit");
        }
        let error = receiver.recv().await.expect_err("receiver must lag");
        assert!(matches!(error, broadcast::error::RecvError::Lagged(_)));
        // The two newest events remain in the bounded live channel.
        let oldest_retained = receiver.recv().await.expect("oldest retained event");
        assert_eq!(oldest_retained.sequence, 4);
        let latest = receiver.recv().await.expect("latest event");
        assert_eq!(latest.sequence, 5);
    }

    #[tokio::test]
    async fn no_receivers_is_not_an_emission_failure() {
        let bus = EventBus::new(4, 4);
        let emitted = bus.emit(notice(1), None).expect("emit without receivers");
        assert_eq!(emitted.sequence, 1);
        assert_eq!(bus.receiver_count(), 0);
        assert_eq!(bus.last_sequence(), 1);
    }

    #[test]
    fn state_events_report_the_revision_they_represent() {
        let event = AppEvent::SettingsChanged {
            settings: SettingsSnapshot {
                theme: app_config::ThemePreference::Dark,
                active_section: app_config::NavigationSection::Dashboard,
                window_width: 1280,
                window_height: 800,
            },
            changed: vec![SettingKey::Theme],
            revision: 7,
        };
        assert_eq!(event.revision(), Some(7));
        assert_eq!(event.name(), "settings.changed");
    }
}
