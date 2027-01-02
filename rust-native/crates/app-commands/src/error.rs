//! Typed command failures.

use app_config::ConfigError;
use app_events::FailureInfo;
use app_state::StateError;
use serde::{Deserialize, Serialize};
use storage::StorageError;
use thiserror::Error;

/// Machine-readable command failure category.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CommandErrorCode {
    /// The command is not valid for the current lifecycle state.
    InvalidState,
    /// A configuration file could not be read, validated or written.
    Persistence,
    /// A database operation failed.
    Storage,
    /// The command or its arguments were invalid.
    InvalidCommand,
    /// An internal invariant or channel failed.
    Internal,
}

impl CommandErrorCode {
    /// Stable identifier.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::InvalidState => "invalid_state",
            Self::Persistence => "persistence",
            Self::Storage => "storage",
            Self::InvalidCommand => "invalid_command",
            Self::Internal => "internal",
        }
    }
}

/// A failed command. A failure guarantees that state and persisted settings
/// were not changed, except for a shutdown that reports `session_closed: false`
/// through its successful outcome after logging the storage error.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Error)]
#[error("{message}")]
pub struct CommandError {
    /// Failure category.
    pub code: CommandErrorCode,
    /// Operator-facing explanation.
    pub message: String,
}

impl CommandError {
    /// Build a command error.
    #[must_use]
    pub fn new(code: CommandErrorCode, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
        }
    }

    /// The command is invalid in the current lifecycle state.
    #[must_use]
    pub fn invalid_state(message: impl Into<String>) -> Self {
        Self::new(CommandErrorCode::InvalidState, message)
    }

    /// The command or its arguments are invalid.
    #[must_use]
    pub fn invalid_command(message: impl Into<String>) -> Self {
        Self::new(CommandErrorCode::InvalidCommand, message)
    }

    /// An internal invariant or channel failed.
    #[must_use]
    pub fn internal(message: impl Into<String>) -> Self {
        Self::new(CommandErrorCode::Internal, message)
    }

    /// Project the failure for event serialization.
    #[must_use]
    pub fn failure_info(&self) -> FailureInfo {
        FailureInfo {
            code: self.code.as_str().to_owned(),
            message: self.message.clone(),
        }
    }
}

impl From<ConfigError> for CommandError {
    fn from(error: ConfigError) -> Self {
        Self::new(CommandErrorCode::Persistence, error.to_string())
    }
}

impl From<StorageError> for CommandError {
    fn from(error: StorageError) -> Self {
        Self::new(CommandErrorCode::Storage, error.to_string())
    }
}

impl From<content::ContentError> for CommandError {
    fn from(error: content::ContentError) -> Self {
        Self::invalid_command(error.to_string())
    }
}

impl From<StateError> for CommandError {
    fn from(error: StateError) -> Self {
        let code = match error {
            StateError::InvalidTransition { .. } => CommandErrorCode::InvalidState,
            StateError::InvalidConfig(_) | StateError::InvalidWorkspaceOperation(_) => {
                CommandErrorCode::InvalidCommand
            }
        };
        Self::new(code, error.to_string())
    }
}
