//! Window-management contract.
//!
//! Slint owns the native window and its event loop, so the concrete
//! [`WindowManager`] implementation is supplied by the UI layer and performs
//! its calls on the UI thread. The core never embeds windowing code. Commands
//! and capabilities stay platform-neutral here so future multi-window surfaces
//! (audience, stage, LED) use one interface on both operating systems.

use serde::{Deserialize, Serialize};
use thiserror::Error;

/// Window features exposed by the active backend.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct WindowCapabilities {
    /// The window is created and run by the UI framework's native backend.
    pub framework_managed: bool,
    /// Native operating-system window decorations are shown.
    pub native_decorations: bool,
    /// The operator can resize the window.
    pub resizable: bool,
    /// Fullscreen is available.
    pub supports_fullscreen: bool,
}

/// Platform-neutral window operation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WindowCommand {
    /// Set the window title.
    SetTitle(String),
    /// Resize the window in logical pixels.
    SetSize {
        /// Logical width.
        logical_width: u32,
        /// Logical height.
        logical_height: u32,
    },
    /// Enter or leave fullscreen mode.
    SetFullscreen(bool),
    /// Maximize or restore.
    SetMaximized(bool),
    /// Minimize or restore.
    SetMinimized(bool),
    /// Request that the window close.
    Close,
}

impl WindowCommand {
    /// Stable operation name.
    #[must_use]
    pub const fn name(&self) -> &'static str {
        match self {
            Self::SetTitle(_) => "set_title",
            Self::SetSize { .. } => "set_size",
            Self::SetFullscreen(_) => "set_fullscreen",
            Self::SetMaximized(_) => "set_maximized",
            Self::SetMinimized(_) => "set_minimized",
            Self::Close => "close",
        }
    }
}

/// Window operation failure.
#[derive(Debug, Error)]
pub enum WindowError {
    /// The active backend cannot perform this operation.
    #[error("window operation {0} is not supported by the active backend")]
    Unsupported(&'static str),
    /// The window has already been destroyed.
    #[error("window is no longer available")]
    Unavailable,
    /// The backend rejected the operation.
    #[error("window operation failed: {0}")]
    Failed(String),
}

/// Interface implemented by the UI framework adapter.
///
/// Implementations are bound to the UI thread; the interface intentionally has
/// no `Send`/`Sync` bound. The application core does not hold a window manager.
pub trait WindowManager {
    /// Features available on this backend.
    fn capabilities(&self) -> WindowCapabilities;
    /// Apply one operation on the UI thread.
    ///
    /// # Errors
    ///
    /// Returns [`WindowError`] when the window is gone or the backend cannot
    /// perform the requested operation.
    fn apply(&self, command: WindowCommand) -> Result<(), WindowError>;
}
