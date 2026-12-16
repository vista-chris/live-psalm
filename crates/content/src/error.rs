//! Domain error type shared by the presentation, song, Bible, service,
//! runtime, output and project modules.

use thiserror::Error;

/// A rejected content operation.
#[derive(Debug, Error, Clone, PartialEq, Eq)]
pub enum ContentError {
    /// A requested object does not exist.
    #[error("not found: {0}")]
    NotFound(String),
    /// The supplied value is malformed or violates a domain invariant.
    #[error("invalid content: {0}")]
    Invalid(String),
    /// The operation conflicts with existing content.
    #[error("content conflict: {0}")]
    Conflict(String),
    /// A file or project uses a format or version this build cannot read.
    #[error("unsupported format: {0}")]
    Unsupported(String),
    /// A translation licence forbids the requested distribution.
    #[error("licence restriction: {0}")]
    License(String),
    /// The operation is valid but there is nothing to operate on.
    #[error("{0}")]
    Empty(String),
    /// Filesystem access failed.
    #[error("file operation failed: {0}")]
    Io(String),
    /// JSON encoding or decoding failed.
    #[error("serialization failed: {0}")]
    Serialization(String),
}

impl From<std::io::Error> for ContentError {
    fn from(error: std::io::Error) -> Self {
        Self::Io(error.to_string())
    }
}

impl From<serde_json::Error> for ContentError {
    fn from(error: serde_json::Error) -> Self {
        Self::Serialization(error.to_string())
    }
}

/// Convenience constructor for a domain invariant failure.
#[must_use]
pub fn invalid(message: impl Into<String>) -> ContentError {
    ContentError::Invalid(message.into())
}

/// Convenience constructor for a missing object.
#[must_use]
pub fn not_found(message: impl Into<String>) -> ContentError {
    ContentError::NotFound(message.into())
}
