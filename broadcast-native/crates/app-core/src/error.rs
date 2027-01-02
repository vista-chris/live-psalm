//! Core bootstrap, command and shutdown errors.

use app_commands::CommandError;
use app_config::ConfigError;
use app_events::EventError;
use app_logging::LoggingError;
use app_state::StateError;
use content::ContentError;
use platform::PlatformError;
use storage::StorageError;
use thiserror::Error;

/// Failure in the application core.
#[derive(Debug, Error)]
pub enum CoreError {
    /// Platform adapter failure.
    #[error(transparent)]
    Platform(#[from] PlatformError),
    /// Logging initialization failure.
    #[error(transparent)]
    Logging(#[from] LoggingError),
    /// Configuration failure.
    #[error(transparent)]
    Config(#[from] ConfigError),
    /// Storage failure.
    #[error(transparent)]
    Storage(#[from] StorageError),
    /// State invariant failure.
    #[error(transparent)]
    State(#[from] StateError),
    /// Event publication failure.
    #[error(transparent)]
    Event(#[from] EventError),
    /// Content loading or persistence failure.
    #[error(transparent)]
    Content(#[from] ContentError),
    /// The Tokio runtime could not be created.
    #[error("could not start the application runtime: {0}")]
    Runtime(#[from] std::io::Error),
    /// A command failed.
    #[error(transparent)]
    Command(#[from] CommandError),
    /// The bounded command queue is full.
    #[error("the application core is busy and its command queue is full")]
    Busy,
    /// The command actor is no longer accepting requests.
    #[error("the application core has stopped accepting commands")]
    Stopped,
    /// The authoritative state could not be read.
    #[error("application state is unavailable: {0}")]
    StateUnavailable(String),
    /// An internal invariant failed.
    #[error("application core invariant failed: {0}")]
    Internal(String),
    /// The application did not stop cleanly.
    #[error("the application core did not shut down cleanly: {0}")]
    Shutdown(String),
    /// A command returned a result that does not match the request.
    #[error("unexpected command outcome: expected {expected}, got {actual}")]
    UnexpectedOutcome {
        /// Result expected by the caller.
        expected: &'static str,
        /// Result actually returned.
        actual: String,
    },
}
