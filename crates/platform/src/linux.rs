//! Linux platform adapter.

use async_trait::async_trait;
use tokio::signal::unix::{SignalKind, signal};

use crate::{
    AppDirectories, DeviceInfo, DisplayInfo, OsFamily, PlatformAdapter, PlatformCapabilities,
    PlatformError, PlatformInfo, ShutdownReason, ShutdownSource, SystemNotification,
    WindowCapabilities, capabilities,
};

/// Native Linux adapter.
#[derive(Debug)]
pub struct LinuxPlatform {
    directories: AppDirectories,
    info: PlatformInfo,
}

impl LinuxPlatform {
    /// Resolve Linux directories from the process environment and detect the OS.
    ///
    /// # Errors
    ///
    /// Returns a platform error for missing or malformed directory environment
    /// variables.
    pub fn discover() -> Result<Self, PlatformError> {
        Ok(Self::new(AppDirectories::discover()?))
    }

    /// Build an adapter with explicit directories.
    #[must_use]
    pub fn new(directories: AppDirectories) -> Self {
        Self {
            directories,
            info: capabilities::detect_info(OsFamily::Linux),
        }
    }
}

impl PlatformAdapter for LinuxPlatform {
    fn family(&self) -> OsFamily {
        OsFamily::Linux
    }

    fn info(&self) -> PlatformInfo {
        self.info.clone()
    }

    fn directories(&self) -> &AppDirectories {
        &self.directories
    }

    fn capabilities(&self) -> PlatformCapabilities {
        PlatformCapabilities {
            application_directories: true,
            shutdown_signals: true,
            display_enumeration: true,
            device_enumeration: false,
            system_notifications: false,
        }
    }

    fn window_capabilities(&self) -> WindowCapabilities {
        capabilities::window_capabilities()
    }

    fn displays(&self) -> Result<Vec<DisplayInfo>, PlatformError> {
        native_displays()
    }

    fn devices(&self) -> Result<Vec<DeviceInfo>, PlatformError> {
        capabilities::devices()
    }

    fn notify(&self, notification: &SystemNotification) -> Result<(), PlatformError> {
        capabilities::notify(notification)
    }

    fn shutdown_source(&self) -> Box<dyn ShutdownSource> {
        Box::new(LinuxShutdownSource)
    }
}

struct LinuxShutdownSource;

#[async_trait]
impl ShutdownSource for LinuxShutdownSource {
    async fn wait(&self) -> Result<ShutdownReason, PlatformError> {
        let mut interrupt =
            signal(SignalKind::interrupt()).map_err(PlatformError::ShutdownSignal)?;
        let mut terminate =
            signal(SignalKind::terminate()).map_err(PlatformError::ShutdownSignal)?;
        let mut hangup = signal(SignalKind::hangup()).map_err(PlatformError::ShutdownSignal)?;

        tokio::select! {
            _ = interrupt.recv() => Ok(ShutdownReason::Interrupt),
            _ = terminate.recv() => Ok(ShutdownReason::Terminate),
            _ = hangup.recv() => Ok(ShutdownReason::Hangup),
        }
    }
}

/// Enumerate X11 displays using RandR when available.
pub(crate) fn native_displays() -> Result<Vec<DisplayInfo>, PlatformError> {
    use x11rb::connection::{Connection, RequestConnection};
    use x11rb::protocol::randr::{self, ConnectionExt as _};
    use x11rb::protocol::xproto::ConnectionExt as _;

    let (connection, screen_number) = x11rb::connect(None).map_err(|error| {
        PlatformError::DisplayEnumeration(format!("X11 connection failed: {error}"))
    })?;
    let screen = connection.setup().roots.get(screen_number).ok_or_else(|| {
        PlatformError::DisplayEnumeration("X11 screen number is invalid".to_owned())
    })?;
    let has_randr = connection
        .extension_information(randr::X11_EXTENSION_NAME)
        .ok()
        .flatten()
        .is_some();
    if has_randr
        && let Ok(cookie) = connection.randr_get_monitors(screen.root, true)
        && let Ok(reply) = cookie.reply()
        && !reply.monitors.is_empty()
    {
        let mut displays = Vec::with_capacity(reply.monitors.len());
        for (index, monitor) in reply.monitors.iter().enumerate() {
            let atom_name = connection
                .get_atom_name(monitor.name)
                .ok()
                .and_then(|cookie| cookie.reply().ok())
                .map(|reply| String::from_utf8_lossy(&reply.name).into_owned())
                .filter(|name| !name.trim().is_empty());
            displays.push(DisplayInfo {
                id: format!("x11-randr-{index}"),
                name: atom_name.unwrap_or_else(|| format!("Display {}", index + 1)),
                width: u32::from(monitor.width),
                height: u32::from(monitor.height),
                x: i32::from(monitor.x),
                y: i32::from(monitor.y),
                scale_factor: Some(1.0),
                primary: monitor.primary,
            });
        }
        return Ok(displays);
    }
    if screen.width_in_pixels == 0 || screen.height_in_pixels == 0 {
        return Err(PlatformError::DisplayEnumeration(
            "X11 screen has no drawable dimensions".to_owned(),
        ));
    }
    Ok(vec![DisplayInfo {
        id: format!("x11-screen-{screen_number}"),
        name: format!("X11 screen {}", screen_number + 1),
        width: u32::from(screen.width_in_pixels),
        height: u32::from(screen.height_in_pixels),
        x: 0,
        y: 0,
        scale_factor: Some(1.0),
        primary: true,
    }])
}
