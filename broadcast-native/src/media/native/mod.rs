//! Native platform backend.
//!
//! Linux: ALSA (libasound loaded dynamically) for audio capture/monitoring,
//! V4L2 UAPI for camera capture, and the system `ffprobe`/`ffmpeg` binaries for
//! local video/audio file decoding. Other operating systems currently report
//! explicit "not available" errors instead of fabricating devices.

#[cfg(target_os = "linux")]
mod alsa;
#[cfg(target_os = "linux")]
mod browser;
#[cfg(target_os = "linux")]
mod ffmpeg;
#[cfg(target_os = "linux")]
mod ndi;
#[cfg(target_os = "linux")]
mod screen;
#[cfg(target_os = "linux")]
mod v4l2;

use crate::media::engine::{
    AudioCaptureRequest, AudioMonitorRequest, BrowserCaptureRequest, CameraCaptureRequest,
    MediaFileRequest, MediaHandle, MediaPlatform, NdiCaptureRequest, ScreenCaptureRequest,
};
use crate::media::video::{
    AudioDeviceInfo, CameraDeviceInfo, DesktopDisplayInfo, DesktopWindowInfo, MediaCapabilities,
    NdiSourceInfo,
};

#[derive(Clone, Debug, Default)]
pub struct NativePlatform;

impl NativePlatform {
    pub fn new() -> Self {
        Self
    }
}

impl MediaPlatform for NativePlatform {
    fn name(&self) -> &str {
        #[cfg(target_os = "linux")]
        {
            "Native Linux media backend (ALSA/V4L2/FFmpeg)"
        }
        #[cfg(not(target_os = "linux"))]
        {
            "Native media backend (not implemented on this OS)"
        }
    }

    fn capabilities(&self) -> MediaCapabilities {
        #[cfg(target_os = "linux")]
        {
            let x11 = std::env::var("DISPLAY")
                .ok()
                .is_some_and(|value| !value.trim().is_empty());
            MediaCapabilities {
                screen_capture: x11,
                window_capture: x11,
                browser_source: browser::available(),
                ndi_receive: ndi::runtime_info().is_ok(),
                ndi_send: false,
                wayland_capture: false,
                native_tls: false,
            }
        }
        #[cfg(not(target_os = "linux"))]
        {
            MediaCapabilities::default()
        }
    }

    fn enumerate_audio_inputs(&self) -> Result<Vec<AudioDeviceInfo>, String> {
        #[cfg(target_os = "linux")]
        {
            alsa::list_audio_inputs()
        }
        #[cfg(not(target_os = "linux"))]
        {
            Err("Native audio enumeration is only implemented on Linux in Phase 3.".into())
        }
    }

    fn enumerate_audio_outputs(&self) -> Result<Vec<AudioDeviceInfo>, String> {
        #[cfg(target_os = "linux")]
        {
            alsa::list_audio_outputs()
        }
        #[cfg(not(target_os = "linux"))]
        {
            Err("Native audio enumeration is only implemented on Linux in Phase 3.".into())
        }
    }

    fn enumerate_cameras(&self) -> Result<Vec<CameraDeviceInfo>, String> {
        #[cfg(target_os = "linux")]
        {
            v4l2::list_cameras()
        }
        #[cfg(not(target_os = "linux"))]
        {
            Err("Native camera capture is only implemented on Linux (V4L2) in Phase 3.".into())
        }
    }

    fn start_audio_capture(
        &self,
        request: AudioCaptureRequest,
    ) -> Result<Box<dyn MediaHandle>, String> {
        #[cfg(target_os = "linux")]
        {
            alsa::start_capture(request)
        }
        #[cfg(not(target_os = "linux"))]
        {
            let _ = request;
            Err("Native audio capture is only implemented on Linux in Phase 3.".into())
        }
    }

    fn start_audio_monitor(
        &self,
        request: AudioMonitorRequest,
    ) -> Result<Box<dyn MediaHandle>, String> {
        #[cfg(target_os = "linux")]
        {
            alsa::start_monitor(request)
        }
        #[cfg(not(target_os = "linux"))]
        {
            let _ = request;
            Err("Native audio monitoring is only implemented on Linux in Phase 3.".into())
        }
    }

    fn start_camera_capture(
        &self,
        request: CameraCaptureRequest,
    ) -> Result<Box<dyn MediaHandle>, String> {
        #[cfg(target_os = "linux")]
        {
            v4l2::start_camera(request)
        }
        #[cfg(not(target_os = "linux"))]
        {
            let _ = request;
            Err("Native camera capture is only implemented on Linux (V4L2) in Phase 3.".into())
        }
    }

    fn start_media_file(&self, request: MediaFileRequest) -> Result<Box<dyn MediaHandle>, String> {
        #[cfg(target_os = "linux")]
        {
            ffmpeg::start_media_workers(request)
        }
        #[cfg(not(target_os = "linux"))]
        {
            let _ = request;
            Err("Native media file decoding is only implemented on Linux in Phase 3.".into())
        }
    }

    fn enumerate_desktop_displays(&self) -> Result<Vec<DesktopDisplayInfo>, String> {
        #[cfg(target_os = "linux")]
        {
            screen::list_displays()
        }
        #[cfg(not(target_os = "linux"))]
        {
            Err("Display capture is only implemented on Linux X11 in Phase 5.".into())
        }
    }

    fn enumerate_desktop_windows(&self) -> Result<Vec<DesktopWindowInfo>, String> {
        #[cfg(target_os = "linux")]
        {
            screen::list_windows()
        }
        #[cfg(not(target_os = "linux"))]
        {
            Err("Window capture is only implemented on Linux X11 in Phase 5.".into())
        }
    }

    fn enumerate_ndi_sources(&self, timeout_ms: u64) -> Result<Vec<NdiSourceInfo>, String> {
        #[cfg(target_os = "linux")]
        {
            ndi::list_sources(timeout_ms)
        }
        #[cfg(not(target_os = "linux"))]
        {
            let _ = timeout_ms;
            Err("NDI integration is only implemented on Linux in Phase 5.".into())
        }
    }

    fn ndi_runtime_info(&self) -> Option<String> {
        #[cfg(target_os = "linux")]
        {
            ndi::runtime_info()
                .ok()
                .map(|(path, version)| format!("{version} ({path})"))
        }
        #[cfg(not(target_os = "linux"))]
        {
            None
        }
    }

    fn start_screen_capture(
        &self,
        request: ScreenCaptureRequest,
    ) -> Result<Box<dyn MediaHandle>, String> {
        #[cfg(target_os = "linux")]
        {
            screen::start_capture(request)
        }
        #[cfg(not(target_os = "linux"))]
        {
            let _ = request;
            Err("Display/window capture is only implemented on Linux X11 in Phase 5.".into())
        }
    }

    fn start_browser_capture(
        &self,
        request: BrowserCaptureRequest,
    ) -> Result<Box<dyn MediaHandle>, String> {
        #[cfg(target_os = "linux")]
        {
            browser::start_capture(request)
        }
        #[cfg(not(target_os = "linux"))]
        {
            let _ = request;
            Err("Browser source capture requires a local headless Chrome/Chromium.".into())
        }
    }

    fn start_ndi_capture(
        &self,
        request: NdiCaptureRequest,
    ) -> Result<Box<dyn MediaHandle>, String> {
        #[cfg(target_os = "linux")]
        {
            ndi::start_capture(request)
        }
        #[cfg(not(target_os = "linux"))]
        {
            let _ = request;
            Err("NDI reception is only implemented on Linux in Phase 5.".into())
        }
    }
}

#[cfg(target_os = "linux")]
#[allow(unused_imports)]
pub use ffmpeg::{MediaFileInfo, probe_file};
