//! Native application directory resolution.

use std::ffi::OsString;
use std::fs;
use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use crate::PlatformError;

const LINUX_PROJECT_DIR: &str = "live-psalm";
const WINDOWS_PROJECT_DIR: &str = "Live Psalm";

/// Directories owned by the application.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AppDirectories {
    /// Versioned configuration file directory.
    pub config_dir: PathBuf,
    /// SQLite database and persistent application files.
    pub data_dir: PathBuf,
    /// Re-creatable caches.
    pub cache_dir: PathBuf,
    /// Structured diagnostic logs.
    pub log_dir: PathBuf,
}

impl AppDirectories {
    /// Create every directory, including parents.
    ///
    /// # Errors
    ///
    /// Returns the directory and underlying I/O error on failure.
    pub fn ensure_created(&self) -> Result<(), PlatformError> {
        for path in [
            &self.config_dir,
            &self.data_dir,
            &self.cache_dir,
            &self.log_dir,
        ] {
            fs::create_dir_all(path).map_err(|source| PlatformError::Directory {
                path: path.clone(),
                source,
            })?;
        }
        Ok(())
    }

    /// Resolve directories for the current operating system from the process
    /// environment.
    pub(crate) fn discover() -> Result<Self, PlatformError> {
        let get = |key: &str| std::env::var_os(key);
        #[cfg(target_os = "linux")]
        {
            resolve_linux(&get)
        }
        #[cfg(target_os = "windows")]
        {
            resolve_windows(&get)
        }
    }
}

/// Resolve Linux directories from an injected environment lookup.
///
/// This is a pure function so both platforms' path rules can be tested without
/// mutating the process environment. `LIVE_PSALM_*` overrides take precedence
/// over XDG base directories and defaults.
///
/// # Errors
///
/// Returns [`PlatformError::MissingEnvironment`] when `HOME` is missing and
/// [`PlatformError::InvalidDirectory`] when an override or XDG base is not an
/// absolute path.
pub fn resolve_linux(
    get: &dyn Fn(&str) -> Option<OsString>,
) -> Result<AppDirectories, PlatformError> {
    let home = required_path(get, "HOME")?;
    let config_base = base_directory(get, "XDG_CONFIG_HOME", home.join(".config"))?;
    let data_base = base_directory(get, "XDG_DATA_HOME", home.join(".local").join("share"))?;
    let cache_base = base_directory(get, "XDG_CACHE_HOME", home.join(".cache"))?;
    let state_base = base_directory(get, "XDG_STATE_HOME", home.join(".local").join("state"))?;

    Ok(AppDirectories {
        config_dir: override_or(
            get,
            "LIVE_PSALM_CONFIG_DIR",
            config_base.join(LINUX_PROJECT_DIR),
        )?,
        data_dir: override_or(
            get,
            "LIVE_PSALM_DATA_DIR",
            data_base.join(LINUX_PROJECT_DIR),
        )?,
        cache_dir: override_or(
            get,
            "LIVE_PSALM_CACHE_DIR",
            cache_base.join(LINUX_PROJECT_DIR),
        )?,
        log_dir: override_or(
            get,
            "LIVE_PSALM_LOG_DIR",
            state_base.join(LINUX_PROJECT_DIR).join("logs"),
        )?,
    })
}

/// Resolve Windows directories from an injected environment lookup.
///
/// # Errors
///
/// Returns [`PlatformError::MissingEnvironment`] when `APPDATA` or
/// `LOCALAPPDATA` is missing and [`PlatformError::InvalidDirectory`] when an
/// override is not an absolute path.
pub fn resolve_windows(
    get: &dyn Fn(&str) -> Option<OsString>,
) -> Result<AppDirectories, PlatformError> {
    let roaming = required_absolute(get, "APPDATA")?;
    let local = required_absolute(get, "LOCALAPPDATA")?;
    let root = roaming.join(WINDOWS_PROJECT_DIR);
    let local_root = local.join(WINDOWS_PROJECT_DIR);

    Ok(AppDirectories {
        config_dir: override_or(get, "LIVE_PSALM_CONFIG_DIR", root.join("config"))?,
        data_dir: override_or(get, "LIVE_PSALM_DATA_DIR", local_root.join("data"))?,
        cache_dir: override_or(get, "LIVE_PSALM_CACHE_DIR", local_root.join("cache"))?,
        log_dir: override_or(get, "LIVE_PSALM_LOG_DIR", local_root.join("logs"))?,
    })
}

fn required_path(
    get: &dyn Fn(&str) -> Option<OsString>,
    name: &'static str,
) -> Result<PathBuf, PlatformError> {
    let value = env_non_empty(get, name).ok_or(PlatformError::MissingEnvironment { name })?;
    Ok(PathBuf::from(value))
}

fn required_absolute(
    get: &dyn Fn(&str) -> Option<OsString>,
    name: &'static str,
) -> Result<PathBuf, PlatformError> {
    let path = required_path(get, name)?;
    if !path.is_absolute() {
        return Err(PlatformError::InvalidDirectory { name, value: path });
    }
    Ok(path)
}

fn base_directory(
    get: &dyn Fn(&str) -> Option<OsString>,
    name: &'static str,
    fallback: PathBuf,
) -> Result<PathBuf, PlatformError> {
    match env_non_empty(get, name) {
        Some(value) => {
            let path = PathBuf::from(value);
            if path.is_absolute() {
                Ok(path)
            } else {
                Err(PlatformError::InvalidDirectory { name, value: path })
            }
        }
        None => Ok(fallback),
    }
}

fn override_or(
    get: &dyn Fn(&str) -> Option<OsString>,
    name: &'static str,
    fallback: PathBuf,
) -> Result<PathBuf, PlatformError> {
    match env_non_empty(get, name) {
        Some(value) => {
            let path = PathBuf::from(value);
            if path.is_absolute() {
                Ok(path)
            } else {
                Err(PlatformError::InvalidDirectory { name, value: path })
            }
        }
        None => Ok(fallback),
    }
}

fn env_non_empty(get: &dyn Fn(&str) -> Option<OsString>, name: &str) -> Option<OsString> {
    get(name).filter(|value| !value.is_empty())
}
