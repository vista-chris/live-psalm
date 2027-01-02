//! Centralized structured logging.
//!
//! Production runs write one JSON object per line to a daily rolling file in
//! the application log directory and a compact human-readable mirror to
//! stderr. Filtering is controlled by `LIVE_PSALM_LOG` (or an explicit filter
//! passed by the core). Invalid filters are errors, never silently replaced.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use thiserror::Error;
use tracing_appender::non_blocking::WorkerGuard;
use tracing_subscriber::EnvFilter;
use tracing_subscriber::fmt;
use tracing_subscriber::layer::SubscriberExt;
use tracing_subscriber::util::SubscriberInitExt;

/// Environment variable that overrides the default `info` filter.
pub const LOG_FILTER_ENV: &str = "LIVE_PSALM_LOG";
/// Filter used when no override is supplied.
pub const DEFAULT_LOG_FILTER: &str = "info";
/// File prefix used for daily rolling logs.
pub const LOG_FILE_PREFIX: &str = "live-psalm.jsonl";

/// Logging initialization error.
#[derive(Debug, Error)]
pub enum LoggingError {
    /// The log directory could not be created.
    #[error("could not create log directory {path}: {source}")]
    Directory {
        /// Directory that could not be created.
        path: PathBuf,
        /// Underlying I/O error.
        #[source]
        source: io::Error,
    },
    /// The rolling appender could not be created.
    #[error("could not open log file in {path}: {source}")]
    Appender {
        /// Log directory.
        path: PathBuf,
        /// Underlying I/O error.
        #[source]
        source: io::Error,
    },
    /// A filter string was not valid tracing syntax.
    #[error("invalid log filter {filter:?}: {reason}")]
    InvalidFilter {
        /// Rejected filter string.
        filter: String,
        /// Parser diagnostic.
        reason: String,
    },
    /// A global subscriber was already installed in this process.
    #[error("a global tracing subscriber is already installed: {0}")]
    AlreadyInitialized(String),
}

/// Guard that keeps the non-blocking file writer alive. Dropping it flushes the
/// remaining log records and closes the worker thread.
#[derive(Debug)]
pub struct LoggingGuard {
    log_dir: PathBuf,
    filter: String,
    _worker: Option<WorkerGuard>,
}

impl LoggingGuard {
    /// Directory containing the JSONL log files.
    #[must_use]
    pub fn log_dir(&self) -> &Path {
        &self.log_dir
    }

    /// Effective filter directive.
    #[must_use]
    pub fn filter(&self) -> &str {
        &self.filter
    }
}

/// Resolve the effective filter from an explicit override or the environment.
///
/// # Errors
///
/// Returns [`LoggingError::InvalidFilter`] when the selected filter cannot be
/// parsed. An invalid environment value does not fall back to `info`.
pub fn resolve_filter(override_filter: Option<&str>) -> Result<String, LoggingError> {
    let selected = match override_filter {
        Some(filter) => filter.to_owned(),
        None => match std::env::var(LOG_FILTER_ENV) {
            Ok(filter) => filter,
            Err(std::env::VarError::NotPresent) => DEFAULT_LOG_FILTER.to_owned(),
            Err(std::env::VarError::NotUnicode(_)) => {
                return Err(LoggingError::InvalidFilter {
                    filter: format!("<{LOG_FILTER_ENV} is not valid UTF-8>"),
                    reason: "environment variable is not valid UTF-8".to_owned(),
                });
            }
        },
    };
    validate_filter(&selected)?;
    Ok(selected.trim().to_owned())
}

fn validate_filter(filter: &str) -> Result<(), LoggingError> {
    if filter.trim().is_empty() {
        return Err(LoggingError::InvalidFilter {
            filter: filter.to_owned(),
            reason: "filter must not be empty".to_owned(),
        });
    }
    EnvFilter::try_new(filter)
        .map(|_| ())
        .map_err(|error| LoggingError::InvalidFilter {
            filter: filter.to_owned(),
            reason: error.to_string(),
        })
}

/// Install the global tracing subscriber with a JSON file layer and a compact
/// stderr layer.
///
/// # Errors
///
/// Returns a directory, appender, filter or already-initialized error. On
/// failure no global subscriber is installed.
pub fn init_file_logging(
    log_dir: &Path,
    override_filter: Option<&str>,
) -> Result<LoggingGuard, LoggingError> {
    let filter = resolve_filter(override_filter)?;
    fs::create_dir_all(log_dir).map_err(|source| LoggingError::Directory {
        path: log_dir.to_path_buf(),
        source,
    })?;
    let appender = tracing_appender::rolling::daily(log_dir, LOG_FILE_PREFIX);
    let (non_blocking, worker) = tracing_appender::non_blocking(appender);

    let env_filter = EnvFilter::try_new(&filter).map_err(|error| LoggingError::InvalidFilter {
        filter: filter.clone(),
        reason: error.to_string(),
    })?;

    let stderr_layer = fmt::layer()
        .compact()
        .with_target(false)
        .with_ansi(std::io::IsTerminal::is_terminal(&io::stderr()))
        .with_writer(io::stderr);

    let file_layer = fmt::layer()
        .json()
        .flatten_event(true)
        .with_current_span(true)
        .with_span_list(false)
        .with_target(true)
        .with_ansi(false)
        .with_writer(non_blocking);

    tracing_subscriber::registry()
        .with(env_filter)
        .with(stderr_layer)
        .with(file_layer)
        .try_init()
        .map_err(|error| LoggingError::AlreadyInitialized(error.to_string()))?;

    Ok(LoggingGuard {
        log_dir: log_dir.to_path_buf(),
        filter,
        _worker: Some(worker),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn valid_filters_are_accepted() {
        assert_eq!(resolve_filter(Some("info")).expect("info"), "info");
        assert_eq!(
            resolve_filter(Some("live_psalm=debug,info")).expect("module filter"),
            "live_psalm=debug,info"
        );
    }

    #[test]
    fn invalid_or_empty_filters_are_rejected() {
        assert!(matches!(
            resolve_filter(Some("")),
            Err(LoggingError::InvalidFilter { .. })
        ));
        assert!(matches!(
            resolve_filter(Some("info,live_psalm=definitely_not_a_level")),
            Err(LoggingError::InvalidFilter { .. })
        ));
    }

    #[test]
    fn logging_guard_reports_its_directory_and_flushes() {
        let directory = tempfile::tempdir().expect("temp directory");
        let log_dir = directory.path().join("logs");
        let guard = init_file_logging(&log_dir, Some("info")).expect("initialize logging");
        tracing::info!(answer = 42, "logging smoke test");
        assert_eq!(guard.log_dir(), log_dir.as_path());
        assert_eq!(guard.filter(), "info");
        drop(guard);

        let mut found = false;
        for entry in fs::read_dir(&log_dir).expect("log directory") {
            let path = entry.expect("log entry").path();
            let contents = fs::read_to_string(path).expect("log contents");
            if contents.contains("logging smoke test") {
                found = true;
            }
        }
        assert!(found, "JSON log file must contain the structured message");
    }
}
