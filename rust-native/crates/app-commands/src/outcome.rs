//! Typed successful command results.

use app_config::{NavigationSection, ThemePreference};
use app_state::{AppSnapshot, WorkspaceChange};
use serde::{Deserialize, Serialize};

/// Successful result of a command. Each variant corresponds to one command so
/// callers never need to parse an untyped map.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", content = "payload", rename_all = "snake_case")]
pub enum CommandOutcome {
    /// Theme command completed. The theme may already have been active.
    ThemeSet {
        /// Theme in effect.
        theme: ThemePreference,
    },
    /// Navigation command completed.
    Navigated {
        /// Section in effect.
        section: NavigationSection,
    },
    /// Metadata value stored.
    MetadataSet {
        /// Metadata key.
        key: String,
    },
    /// Window geometry command completed.
    WindowSizeSet {
        /// Clamped width persisted.
        width: u16,
        /// Clamped height persisted.
        height: u16,
    },
    /// A preview-workspace mutation completed.
    WorkspaceUpdated {
        /// Description of the applied change.
        change: WorkspaceChange,
    },
    /// A content action completed and was persisted.
    ContentUpdated {
        /// Stable action name.
        action: String,
    },
    /// A content action produced text, such as exported JSON or Bible search
    /// results encoded as JSON.
    ContentText {
        /// Stable action name.
        action: String,
        /// Text payload.
        text: String,
    },
    /// The current read model.
    Snapshot(Box<AppSnapshot>),
    /// Graceful shutdown finished.
    ShutdownComplete {
        /// Whether the active session row was closed successfully.
        session_closed: bool,
    },
}

impl CommandOutcome {
    /// Stable variant name for logs and assertions.
    #[must_use]
    pub const fn name(&self) -> &'static str {
        match self {
            Self::ThemeSet { .. } => "theme_set",
            Self::Navigated { .. } => "navigated",
            Self::MetadataSet { .. } => "metadata_set",
            Self::WindowSizeSet { .. } => "window_size_set",
            Self::WorkspaceUpdated { .. } => "workspace_updated",
            Self::ContentUpdated { .. } => "content_updated",
            Self::ContentText { .. } => "content_text",
            Self::Snapshot(_) => "snapshot",
            Self::ShutdownComplete { .. } => "shutdown_complete",
        }
    }
}
