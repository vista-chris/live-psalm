//! Operating-system identification.

use std::fmt;

use serde::{Deserialize, Serialize};

/// Operating-system family supported by this workspace.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OsFamily {
    /// Linux desktop.
    Linux,
    /// Windows desktop.
    Windows,
}

impl OsFamily {
    /// Family of the binary currently executing.
    #[must_use]
    pub const fn current() -> Self {
        #[cfg(target_os = "linux")]
        {
            Self::Linux
        }
        #[cfg(target_os = "windows")]
        {
            Self::Windows
        }
    }

    /// Stable identifier.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Linux => "linux",
            Self::Windows => "windows",
        }
    }
}

impl fmt::Display for OsFamily {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.as_str())
    }
}

/// Operating-system facts captured by an adapter.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlatformInfo {
    /// Distribution or operating-system name reported by the platform.
    pub operating_system: String,
    /// Version string when the platform reports a meaningful one.
    pub version: Option<String>,
    /// CPU architecture.
    pub architecture: String,
    /// Supported OS family.
    pub family: OsFamily,
}
