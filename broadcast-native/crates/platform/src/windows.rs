//! Windows platform adapter.

use async_trait::async_trait;
use tokio::signal::windows::{ctrl_break, ctrl_c, ctrl_close, ctrl_shutdown};

use crate::{
    AppDirectories, DeviceInfo, DisplayInfo, OsFamily, PlatformAdapter, PlatformCapabilities,
    PlatformError, PlatformInfo, ShutdownReason, ShutdownSource, SystemNotification,
    WindowCapabilities, capabilities,
};

/// Native Windows adapter.
#[derive(Debug)]
pub struct WindowsPlatform {
    directories: AppDirectories,
    info: PlatformInfo,
}

impl WindowsPlatform {
    /// Resolve Windows directories from the process environment and detect the OS.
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
            info: capabilities::detect_info(OsFamily::Windows),
        }
    }
}

impl PlatformAdapter for WindowsPlatform {
    fn family(&self) -> OsFamily {
        OsFamily::Windows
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
        Box::new(WindowsShutdownSource)
    }
}

struct WindowsShutdownSource;

#[async_trait]
impl ShutdownSource for WindowsShutdownSource {
    async fn wait(&self) -> Result<ShutdownReason, PlatformError> {
        let mut interrupt = ctrl_c().map_err(PlatformError::ShutdownSignal)?;
        let mut break_signal = ctrl_break().map_err(PlatformError::ShutdownSignal)?;
        let mut close = ctrl_close().map_err(PlatformError::ShutdownSignal)?;
        let mut shutdown = ctrl_shutdown().map_err(PlatformError::ShutdownSignal)?;

        tokio::select! {
            _ = interrupt.recv() => Ok(ShutdownReason::Interrupt),
            _ = break_signal.recv() => Ok(ShutdownReason::Break),
            _ = close.recv() => Ok(ShutdownReason::Close),
            _ = shutdown.recv() => Ok(ShutdownReason::Shutdown),
        }
    }
}

/// Enumerate Windows displays with `EnumDisplayMonitors`.
#[allow(unsafe_code)]
pub(crate) fn native_displays() -> Result<Vec<DisplayInfo>, PlatformError> {
    use std::mem::size_of;
    use windows_sys::Win32::Foundation::{LPARAM, RECT, TRUE};
    use windows_sys::Win32::Graphics::Gdi::{
        EnumDisplayMonitors, GetMonitorInfoW, HDC, HMONITOR, MONITORINFOEXW,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::MONITORINFOF_PRIMARY;

    struct Collector {
        displays: Vec<DisplayInfo>,
    }

    unsafe extern "system" fn monitor_callback(
        monitor: HMONITOR,
        _device_context: HDC,
        _rect: *mut RECT,
        data: LPARAM,
    ) -> windows_sys::core::BOOL {
        // SAFETY: `data` is the pointer to the stack-owned Collector passed to
        // EnumDisplayMonitors below, and the callback runs synchronously.
        let collector = unsafe { &mut *(data as *mut Collector) };
        let mut info: MONITORINFOEXW = unsafe { std::mem::zeroed() };
        info.monitorInfo.cbSize = size_of::<MONITORINFOEXW>() as u32;
        let ok = unsafe {
            GetMonitorInfoW(
                monitor,
                (&mut info.monitorInfo) as *mut windows_sys::Win32::Graphics::Gdi::MONITORINFO,
            )
        };
        if ok == 0 {
            return TRUE;
        }
        let device = info
            .szDevice
            .iter()
            .take_while(|unit| **unit != 0)
            .map(|unit| char::from_u32(u32::from(*unit)).unwrap_or('?'))
            .collect::<String>();
        let rect = info.monitorInfo.rcMonitor;
        let index = collector.displays.len();
        collector.displays.push(DisplayInfo {
            id: format!("win-monitor-{}", monitor as usize),
            name: if device.trim().is_empty() {
                format!("Display {}", index + 1)
            } else {
                device
            },
            width: (rect.right - rect.left).max(0) as u32,
            height: (rect.bottom - rect.top).max(0) as u32,
            x: rect.left,
            y: rect.top,
            scale_factor: None,
            primary: info.monitorInfo.dwFlags & MONITORINFOF_PRIMARY != 0,
        });
        TRUE
    }

    let mut collector = Collector {
        displays: Vec::new(),
    };
    let ok = unsafe {
        EnumDisplayMonitors(
            std::ptr::null_mut(),
            std::ptr::null(),
            Some(monitor_callback),
            (&mut collector as *mut Collector) as isize,
        )
    };
    if ok == 0 {
        return Err(PlatformError::DisplayEnumeration(
            "EnumDisplayMonitors failed".to_owned(),
        ));
    }
    if collector.displays.is_empty() {
        return Err(PlatformError::DisplayEnumeration(
            "Windows reported no connected displays".to_owned(),
        ));
    }
    Ok(collector.displays)
}
