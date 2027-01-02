//! Operating-system shutdown signal contract.

use async_trait::async_trait;
use serde::{Deserialize, Serialize};

use crate::PlatformError;

/// Reason an operating system asked the application to stop.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ShutdownReason {
    /// Ctrl+C / interrupt.
    Interrupt,
    /// Termination request (SIGTERM on Linux).
    Terminate,
    /// Terminal hangup (SIGHUP on Linux).
    Hangup,
    /// Ctrl+Break on Windows.
    Break,
    /// Console close on Windows.
    Close,
    /// System shutdown on Windows.
    Shutdown,
}

impl ShutdownReason {
    /// Stable label for logs.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Interrupt => "interrupt",
            Self::Terminate => "terminate",
            Self::Hangup => "hangup",
            Self::Break => "break",
            Self::Close => "close",
            Self::Shutdown => "shutdown",
        }
    }
}

/// Asynchronous source of OS shutdown requests.
#[async_trait]
pub trait ShutdownSource: Send + Sync {
    /// Wait for the next shutdown request.
    ///
    /// # Errors
    ///
    /// Returns [`PlatformError::ShutdownSignal`] when the handlers cannot be
    /// installed. A successful future resolves only when a signal arrives.
    async fn wait(&self) -> Result<ShutdownReason, PlatformError>;
}
