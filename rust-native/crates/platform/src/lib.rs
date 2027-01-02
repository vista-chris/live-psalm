//! Native platform boundary.
//!
//! Platform-specific code lives in the `linux` and `windows` adapter modules.
//! Application services depend on [`PlatformAdapter`] and on platform-neutral
//! data types only, never on `cfg(target_os)` branches in the core.
//!
//! Phase 1 implements operating-system identification, application directories
//! and OS shutdown signal handling. Display, device and notification interfaces
//! are defined here; those capabilities belong to the media and output phases
//! and the adapters report them as unavailable rather than pretending to
//! succeed.

mod device;
mod dirs;
mod display;
mod notification;
mod os;
mod shutdown;
mod window;

#[cfg(target_os = "linux")]
pub mod linux;
#[cfg(target_os = "windows")]
pub mod windows;

use std::sync::Arc;

pub use async_trait::async_trait;
pub use device::{DeviceInfo, DeviceKind};
pub use dirs::{AppDirectories, resolve_linux, resolve_windows};
pub use display::DisplayInfo;
pub use notification::{NotificationLevel, SystemNotification};
pub use os::{OsFamily, PlatformInfo};
pub use shutdown::{ShutdownReason, ShutdownSource};
pub use thiserror::Error;
pub use window::{WindowCapabilities, WindowCommand, WindowError, WindowManager};

/// Platform capability or lifecycle failure.
#[derive(Debug, Error)]
pub enum PlatformError {
    /// A required environment variable is missing.
    #[error("required environment variable {name} is not set")]
    MissingEnvironment {
        /// Variable that was required.
        name: &'static str,
    },
    /// A directory environment variable was relative or malformed.
    #[error("directory setting {name} must be an absolute path, found {value:?}")]
    InvalidDirectory {
        /// Environment variable.
        name: &'static str,
        /// Rejected value.
        value: std::path::PathBuf,
    },
    /// An application directory could not be created.
    #[error("could not create application directory {path}: {source}")]
    Directory {
        /// Directory that failed.
        path: std::path::PathBuf,
        /// Underlying I/O error.
        #[source]
        source: std::io::Error,
    },
    /// A capability is declared by the interface but not available in Phase 1.
    #[error("{capability} is not available in this phase: {reason}")]
    Unsupported {
        /// Capability name.
        capability: &'static str,
        /// Why it is unavailable and when it is planned.
        reason: &'static str,
    },
    /// Installing the OS shutdown signal handlers failed.
    #[error("could not listen for operating system shutdown signals: {0}")]
    ShutdownSignal(#[source] std::io::Error),
    /// Native display enumeration failed.
    #[error("display enumeration failed: {0}")]
    DisplayEnumeration(String),
}

impl PlatformError {
    /// Build an unavailable-capability error with a consistent shape.
    #[must_use]
    pub const fn unsupported(capability: &'static str, reason: &'static str) -> Self {
        Self::Unsupported { capability, reason }
    }
}

/// Capabilities exposed by a platform adapter in this phase.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PlatformCapabilities {
    /// Application directories can be resolved and created.
    pub application_directories: bool,
    /// OS shutdown signals are observed.
    pub shutdown_signals: bool,
    /// Physical display enumeration is available.
    pub display_enumeration: bool,
    /// Audio/video device enumeration is available.
    pub device_enumeration: bool,
    /// Native system notifications are available.
    pub system_notifications: bool,
}

/// Contract implemented by each operating-system adapter.
pub trait PlatformAdapter: Send + Sync {
    /// Operating-system family this adapter belongs to.
    fn family(&self) -> OsFamily;
    /// Operating-system identity.
    fn info(&self) -> PlatformInfo;
    /// Native application directories resolved at startup.
    fn directories(&self) -> &AppDirectories;
    /// Capabilities available from this adapter in Phase 1.
    fn capabilities(&self) -> PlatformCapabilities;
    /// Window capabilities provided through the native Slint window.
    fn window_capabilities(&self) -> WindowCapabilities;
    /// Enumerate displays. Unavailable in Phase 1.
    fn displays(&self) -> Result<Vec<DisplayInfo>, PlatformError>;
    /// Enumerate media devices. Unavailable in Phase 1.
    fn devices(&self) -> Result<Vec<DeviceInfo>, PlatformError>;
    /// Send a native notification. Unavailable in Phase 1.
    fn notify(&self, notification: &SystemNotification) -> Result<(), PlatformError>;
    /// Create a fresh OS shutdown signal listener.
    fn shutdown_source(&self) -> Box<dyn ShutdownSource>;
}

/// Resolve the adapter for the operating system this binary was built for.
///
/// # Errors
///
/// Returns a platform error when required environment variables are missing or
/// malformed.
pub fn current() -> Result<Arc<dyn PlatformAdapter>, PlatformError> {
    #[cfg(target_os = "linux")]
    {
        Ok(Arc::new(linux::LinuxPlatform::discover()?))
    }
    #[cfg(target_os = "windows")]
    {
        Ok(Arc::new(windows::WindowsPlatform::discover()?))
    }
}

/// Build the adapter for this operating system with explicit directories.
///
/// This is useful for tests and for embedding where the directories have
/// already been selected by another mechanism. It never reads directory
/// environment variables.
#[must_use]
pub fn with_directories(directories: AppDirectories) -> Arc<dyn PlatformAdapter> {
    #[cfg(target_os = "linux")]
    {
        Arc::new(linux::LinuxPlatform::new(directories))
    }
    #[cfg(target_os = "windows")]
    {
        Arc::new(windows::WindowsPlatform::new(directories))
    }
}

#[cfg(not(any(target_os = "linux", target_os = "windows")))]
compile_error!("Live Psalm 2.0 supports only Linux and Windows targets");

/// Shared Phase 1 implementation of the unavailable media/system interfaces.
pub(crate) mod capabilities {
    use super::{DeviceInfo, PlatformError, PlatformInfo, SystemNotification, WindowCapabilities};

    pub(crate) fn window_capabilities() -> WindowCapabilities {
        WindowCapabilities {
            framework_managed: true,
            native_decorations: true,
            resizable: true,
            supports_fullscreen: true,
        }
    }

    pub(crate) fn devices() -> Result<Vec<DeviceInfo>, PlatformError> {
        Err(PlatformError::unsupported(
            "device enumeration",
            "the native audio/video capture phase provides it through CPAL and the media layer",
        ))
    }

    pub(crate) fn notify(_notification: &SystemNotification) -> Result<(), PlatformError> {
        Err(PlatformError::unsupported(
            "system notifications",
            "native notification plumbing is scheduled with background-service events",
        ))
    }

    pub(crate) fn detect_info(family: super::OsFamily) -> PlatformInfo {
        let info = os_info::get();
        let version = info.version().to_string();
        PlatformInfo {
            operating_system: info.os_type().to_string(),
            version: if version.is_empty() || version == "Unknown" {
                None
            } else {
                Some(version)
            },
            architecture: std::env::consts::ARCH.to_owned(),
            family,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pure_linux_resolver_uses_xdg_defaults() {
        let directories = resolve_linux(&|key| match key {
            "HOME" => Some("/home/operator".into()),
            _ => None,
        })
        .expect("resolve linux directories");

        assert_eq!(
            directories.config_dir,
            std::path::PathBuf::from("/home/operator/.config/live-psalm")
        );
        assert_eq!(
            directories.data_dir,
            std::path::PathBuf::from("/home/operator/.local/share/live-psalm")
        );
        assert_eq!(
            directories.cache_dir,
            std::path::PathBuf::from("/home/operator/.cache/live-psalm")
        );
        assert_eq!(
            directories.log_dir,
            std::path::PathBuf::from("/home/operator/.local/state/live-psalm/logs")
        );
    }

    #[test]
    fn pure_linux_resolver_honours_xdg_and_explicit_overrides() {
        let directories = resolve_linux(&|key| match key {
            "HOME" => Some("/home/operator".into()),
            "XDG_CONFIG_HOME" => Some("/xdg/config".into()),
            "XDG_DATA_HOME" => Some("/xdg/data".into()),
            "XDG_CACHE_HOME" => Some("/xdg/cache".into()),
            "XDG_STATE_HOME" => Some("/xdg/state".into()),
            "LIVE_PSALM_LOG_DIR" => Some("/var/tmp/lp-logs".into()),
            _ => None,
        })
        .expect("resolve linux directories");

        assert_eq!(
            directories.config_dir,
            std::path::PathBuf::from("/xdg/config/live-psalm")
        );
        assert_eq!(
            directories.data_dir,
            std::path::PathBuf::from("/xdg/data/live-psalm")
        );
        assert_eq!(
            directories.cache_dir,
            std::path::PathBuf::from("/xdg/cache/live-psalm")
        );
        assert_eq!(
            directories.log_dir,
            std::path::PathBuf::from("/var/tmp/lp-logs")
        );
    }

    #[test]
    fn relative_overrides_are_rejected() {
        let error = resolve_linux(&|key| match key {
            "HOME" => Some("/home/operator".into()),
            "LIVE_PSALM_DATA_DIR" => Some("relative/data".into()),
            _ => None,
        })
        .expect_err("relative override must fail");
        assert!(matches!(
            error,
            PlatformError::InvalidDirectory {
                name: "LIVE_PSALM_DATA_DIR",
                ..
            }
        ));
    }

    #[test]
    fn linux_resolver_requires_home() {
        let error = resolve_linux(&|_| None).expect_err("HOME is required");
        assert!(matches!(
            error,
            PlatformError::MissingEnvironment { name: "HOME" }
        ));
    }

    #[test]
    fn pure_windows_resolver_uses_roaming_and_local_app_data() {
        let directories = resolve_windows(&|key| match key {
            "APPDATA" => Some("/roaming".into()),
            "LOCALAPPDATA" => Some("/local".into()),
            _ => None,
        })
        .expect("resolve windows directories");

        assert_eq!(
            directories.config_dir,
            std::path::PathBuf::from("/roaming")
                .join("Live Psalm")
                .join("config")
        );
        assert_eq!(
            directories.data_dir,
            std::path::PathBuf::from("/local")
                .join("Live Psalm")
                .join("data")
        );
        assert_eq!(
            directories.cache_dir,
            std::path::PathBuf::from("/local")
                .join("Live Psalm")
                .join("cache")
        );
        assert_eq!(
            directories.log_dir,
            std::path::PathBuf::from("/local")
                .join("Live Psalm")
                .join("logs")
        );
    }

    #[test]
    fn pure_windows_resolver_honours_overrides() {
        let directories = resolve_windows(&|key| match key {
            "APPDATA" => Some("/roaming".into()),
            "LOCALAPPDATA" => Some("/local".into()),
            "LIVE_PSALM_CONFIG_DIR" => Some("/custom/config".into()),
            _ => None,
        })
        .expect("resolve windows directories");
        assert_eq!(
            directories.config_dir,
            std::path::PathBuf::from("/custom/config")
        );
    }

    #[test]
    fn directories_are_created_recursively() {
        let temporary = tempfile::tempdir().expect("temporary directory");
        let directories = AppDirectories {
            config_dir: temporary.path().join("config"),
            data_dir: temporary.path().join("data").join("nested"),
            cache_dir: temporary.path().join("cache"),
            log_dir: temporary.path().join("logs").join("nested"),
        };
        directories.ensure_created().expect("create directories");
        for path in [
            &directories.config_dir,
            &directories.data_dir,
            &directories.cache_dir,
            &directories.log_dir,
        ] {
            assert!(path.is_dir(), "{} should be a directory", path.display());
        }
    }

    #[test]
    fn current_adapter_reports_os_identity_and_unavailable_media_capabilities() {
        let temporary = tempfile::tempdir().expect("temporary directory");
        let directories = AppDirectories {
            config_dir: temporary.path().join("config"),
            data_dir: temporary.path().join("data"),
            cache_dir: temporary.path().join("cache"),
            log_dir: temporary.path().join("logs"),
        };
        let adapter = with_directories(directories);
        let info = adapter.info();
        assert_eq!(info.family, OsFamily::current());
        assert!(!info.operating_system.is_empty());
        assert!(!info.architecture.is_empty());
        assert!(adapter.capabilities().application_directories);
        assert!(adapter.capabilities().shutdown_signals);
        assert!(adapter.capabilities().display_enumeration);
        if let Err(error) = adapter.displays() {
            assert!(matches!(error, PlatformError::DisplayEnumeration(_)));
        }
        let device_error = adapter.devices().expect_err("not implemented in Phase 1");
        assert!(matches!(device_error, PlatformError::Unsupported { .. }));
        let notification = SystemNotification {
            title: "Title".to_owned(),
            body: "Body".to_owned(),
            level: NotificationLevel::Info,
        };
        let notify_error = adapter
            .notify(&notification)
            .expect_err("not implemented in Phase 1");
        assert!(matches!(notify_error, PlatformError::Unsupported { .. }));
        assert!(adapter.window_capabilities().framework_managed);
    }

    #[tokio::test]
    async fn shutdown_source_can_be_created() {
        let temporary = tempfile::tempdir().expect("temporary directory");
        let adapter = with_directories(AppDirectories {
            config_dir: temporary.path().join("config"),
            data_dir: temporary.path().join("data"),
            cache_dir: temporary.path().join("cache"),
            log_dir: temporary.path().join("logs"),
        });
        let _source = adapter.shutdown_source();
    }
}
