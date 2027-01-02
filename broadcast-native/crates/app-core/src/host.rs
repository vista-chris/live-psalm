//! Application core host: bootstrap, runtime ownership and graceful shutdown.

use std::sync::Arc;
use std::time::Duration;

use app_commands::{AppCommand, CommandOutcome, CommandSource};
use tokio::runtime::{Builder, Handle, Runtime};
use tokio::task::JoinHandle;

use crate::CoreError;
use crate::bootstrap;
use crate::command::{CoreHandle, run_actor};

const ACTOR_SHUTDOWN_TIMEOUT: Duration = Duration::from_secs(2);
const RUNTIME_SHUTDOWN_TIMEOUT: Duration = Duration::from_secs(2);

/// Configuration for starting the application core.
pub struct CoreOptions {
    /// Platform adapter for the current operating system.
    pub platform: Arc<dyn platform::PlatformAdapter>,
    /// Install the structured file logger. Tests and embedded hosts disable
    /// this and provide their own subscriber if desired.
    pub file_logging: bool,
    /// Optional tracing filter overriding `LIVE_PSALM_LOG` for file logging.
    pub log_filter: Option<String>,
}

impl CoreOptions {
    /// Build options with file logging disabled.
    #[must_use]
    pub fn new(platform: Arc<dyn platform::PlatformAdapter>) -> Self {
        Self {
            platform,
            file_logging: false,
            log_filter: None,
        }
    }

    /// Enable or disable structured stderr + JSONL file logging.
    #[must_use]
    pub fn with_file_logging(mut self, enabled: bool) -> Self {
        self.file_logging = enabled;
        self
    }

    /// Set an explicit tracing filter for file logging.
    #[must_use]
    pub fn with_log_filter(mut self, filter: impl Into<String>) -> Self {
        self.log_filter = Some(filter.into());
        self
    }
}

/// Result of a graceful shutdown.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ShutdownReport {
    /// Whether the SQLite session row was closed.
    pub session_closed: bool,
    /// Final state revision observed after the actor stopped.
    pub final_revision: u64,
}

/// Owns the core runtime and must be shut down explicitly.
///
/// Dropping a host without calling [`CoreHost::shutdown`] shuts the runtime
/// down but cannot guarantee that the active session row was closed. The
/// application entry point always calls shutdown, including on UI errors.
pub struct CoreHost {
    runtime: Runtime,
    handle: CoreHandle,
    actor: Option<JoinHandle<()>>,
    logging: Option<app_logging::LoggingGuard>,
}

impl std::fmt::Debug for CoreHost {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.debug_struct("CoreHost").finish_non_exhaustive()
    }
}

impl CoreHost {
    /// Start the Tokio runtime, initialize logging, load configuration, open
    /// storage, publish the ready state and spawn the command actor.
    ///
    /// # Errors
    ///
    /// Returns a typed startup failure. If initialization fails after logging
    /// was installed, the error is written to the log before the worker is
    /// flushed.
    pub fn bootstrap(options: CoreOptions) -> Result<Self, CoreError> {
        let runtime = Builder::new_multi_thread()
            .enable_all()
            .thread_name("live-psalm-core")
            .build()?;
        let parts = runtime.block_on(bootstrap::bootstrap(options))?;
        let handle = CoreHandle {
            sender: parts.sender,
            shared: Arc::clone(&parts.shared),
        };
        let actor = runtime.spawn(run_actor(Arc::clone(&parts.shared), parts.requests));
        Ok(Self {
            runtime,
            handle,
            actor: Some(actor),
            logging: parts.logging,
        })
    }

    /// Cloneable client for commands, snapshots and events.
    #[must_use]
    pub fn handle(&self) -> CoreHandle {
        self.handle.clone()
    }

    /// Runtime handle for host-owned asynchronous tasks such as the OS shutdown
    /// signal listener.
    #[must_use]
    pub fn runtime_handle(&self) -> &Handle {
        self.runtime.handle()
    }

    /// Gracefully stop the core without updating window geometry.
    ///
    /// # Errors
    ///
    /// Returns a shutdown or actor error. Logging is flushed and the runtime is
    /// stopped even when this method returns an error.
    pub fn shutdown(self) -> Result<ShutdownReport, CoreError> {
        self.shutdown_inner(None)
    }

    /// Persist the final window geometry, then gracefully stop the core.
    ///
    /// A geometry persistence failure is logged and emitted as a command
    /// failure event, but does not prevent the session from closing.
    ///
    /// # Errors
    ///
    /// Returns a shutdown or actor error. Logging is flushed and the runtime is
    /// stopped even when this method returns an error.
    pub fn shutdown_with_window_size(
        self,
        width: u16,
        height: u16,
    ) -> Result<ShutdownReport, CoreError> {
        self.shutdown_inner(Some((width, height)))
    }

    fn shutdown_inner(self, geometry: Option<(u16, u16)>) -> Result<ShutdownReport, CoreError> {
        let Self {
            runtime,
            handle,
            actor,
            logging,
        } = self;

        let command_result = runtime.block_on(async {
            if let Some((width, height)) = geometry {
                match handle
                    .execute_from(
                        CommandSource::Host,
                        AppCommand::SetWindowSize { width, height },
                    )
                    .await
                {
                    Ok(CommandOutcome::WindowSizeSet { width, height }) => {
                        tracing::debug!(width, height, "final window geometry persisted");
                    }
                    Ok(other) => {
                        tracing::warn!(
                            outcome = other.name(),
                            "unexpected outcome while persisting final window geometry"
                        );
                    }
                    Err(error) => {
                        tracing::warn!(
                            error = %error,
                            "final window geometry could not be persisted; continuing shutdown"
                        );
                    }
                }
            }
            handle
                .execute_from(CommandSource::Host, AppCommand::Shutdown)
                .await
        });

        let result = match command_result {
            Ok(CommandOutcome::ShutdownComplete { session_closed }) => {
                let actor_result = match actor {
                    Some(actor) => runtime.block_on(async {
                        match tokio::time::timeout(ACTOR_SHUTDOWN_TIMEOUT, actor).await {
                            Ok(Ok(())) => Ok(()),
                            Ok(Err(error)) => Err(CoreError::Shutdown(format!(
                                "command actor task failed: {error}"
                            ))),
                            Err(_) => Err(CoreError::Shutdown(
                                "command actor did not stop within the timeout".to_owned(),
                            )),
                        }
                    }),
                    None => Ok(()),
                };
                match actor_result {
                    Ok(()) => match handle.snapshot() {
                        Ok(snapshot) => Ok(ShutdownReport {
                            session_closed,
                            final_revision: snapshot.revision,
                        }),
                        Err(error) => Err(error),
                    },
                    Err(error) => Err(error),
                }
            }
            Ok(other) => {
                if let Some(actor) = actor {
                    actor.abort();
                }
                Err(CoreError::UnexpectedOutcome {
                    expected: "shutdown_complete",
                    actual: other.name().to_owned(),
                })
            }
            Err(error) => {
                if let Some(actor) = actor {
                    actor.abort();
                }
                Err(CoreError::Shutdown(error.to_string()))
            }
        };

        match &result {
            Ok(report) if report.session_closed => {
                tracing::info!(final_revision = report.final_revision, "Live Psalm stopped")
            }
            Ok(report) => tracing::error!(
                final_revision = report.final_revision,
                "Live Psalm stopped but the active session was not closed"
            ),
            Err(error) => tracing::error!(error = %error, "Live Psalm shutdown failed"),
        }

        runtime.shutdown_timeout(RUNTIME_SHUTDOWN_TIMEOUT);
        // Dropping the guard flushes the non-blocking JSONL writer.
        drop(logging);

        result
    }
}
