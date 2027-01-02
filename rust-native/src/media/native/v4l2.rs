//! Direct Linux V4L2 camera enumeration/capture.
//!
//! Uses the kernel UAPI through `ioctl`/`mmap` (no runtime crate dependency).
//! Supports the common uncompressed/MJPEG formats, negotiates supported
//! resolution/frame-rate/pixel formats, maps a small 4-buffer mmap ring, and
//! reports disconnects so the engine can retry/recover.

use std::ffi::CString;
use std::io;
use std::os::raw::{c_int, c_ulong, c_void};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use image::ImageFormat;

use crate::media::engine::{CameraCaptureRequest, MediaHandle, MediaTimebase};
use crate::media::video::{
    CameraDeviceInfo, V4L2_PIX_FMT_BGR24, V4L2_PIX_FMT_MJPEG, V4L2_PIX_FMT_RGB24,
    V4L2_PIX_FMT_UYVY, V4L2_PIX_FMT_YUYV, VideoFormat, VideoFrame, bgr24_to_rgba,
    negotiate_video_format, rgb24_to_rgba, uyvy_to_rgba, yuyv_to_rgba,
};

const VIDIOC_QUERYCAP: c_ulong = 0x8068_5600;
const VIDIOC_ENUM_FMT: c_ulong = 0xc040_5602;
const VIDIOC_S_FMT: c_ulong = 0xc0d0_5605;
const VIDIOC_REQBUFS: c_ulong = 0xc014_5608;
const VIDIOC_QUERYBUF: c_ulong = 0xc058_5609;
const VIDIOC_QBUF: c_ulong = 0xc058_560f;
const VIDIOC_DQBUF: c_ulong = 0xc058_5611;
const VIDIOC_STREAMON: c_ulong = 0x4004_5612;
const VIDIOC_STREAMOFF: c_ulong = 0x4004_5613;
const VIDIOC_G_PARM: c_ulong = 0xc0cc_5615;
const VIDIOC_S_PARM: c_ulong = 0xc0cc_5616;
const VIDIOC_ENUM_FRAMESIZES: c_ulong = 0xc02c_564a;
const VIDIOC_ENUM_FRAMEINTERVALS: c_ulong = 0xc034_564b;

const V4L2_CAP_VIDEO_CAPTURE: u32 = 0x0000_0001;
const V4L2_CAP_DEVICE_CAPS: u32 = 0x8000_0000;
const V4L2_BUF_TYPE_VIDEO_CAPTURE: u32 = 1;
const V4L2_MEMORY_MMAP: u32 = 1;
const V4L2_FRMSIZE_TYPE_DISCRETE: u32 = 1;
const V4L2_FRMIVAL_TYPE_DISCRETE: u32 = 1;
const POLLIN: i16 = 0x0001;
const POLLERR: i16 = 0x0008;
const POLLHUP: i16 = 0x0010;
const POLLNVAL: i16 = 0x0020;

#[repr(C)]
#[derive(Clone, Copy)]
struct V4l2Capability {
    driver: [u8; 16],
    card: [u8; 32],
    bus_info: [u8; 32],
    version: u32,
    capabilities: u32,
    device_caps: u32,
    reserved: [u32; 3],
}

#[repr(C)]
#[derive(Clone, Copy)]
struct V4l2Fmtdesc {
    index: u32,
    type_: u32,
    flags: u32,
    description: [u8; 32],
    pixelformat: u32,
    mbus_code: u32,
    reserved: [u32; 3],
}

#[repr(C)]
#[derive(Clone, Copy)]
struct V4l2FrmSizeEnum {
    index: u32,
    pixel_format: u32,
    type_: u32,
    data: [u8; 24],
    reserved: [u32; 2],
}

#[repr(C)]
#[derive(Clone, Copy)]
struct V4l2FrmIvalEnum {
    index: u32,
    pixel_format: u32,
    width: u32,
    height: u32,
    type_: u32,
    data: [u8; 24],
    reserved: [u32; 2],
}

#[repr(C)]
#[derive(Clone, Copy)]
struct V4l2PixFormat {
    width: u32,
    height: u32,
    pixelformat: u32,
    field: u32,
    bytesperline: u32,
    colorspace: u32,
    priv_: u32,
    flags: u32,
    ycbcr_enc: u32,
    quantization: u32,
    xfer_func: u32,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct V4l2Format {
    type_: u32,
    _pad: u32,
    pix: V4l2PixFormat,
    _rest: [u8; 152],
}

#[repr(C)]
#[derive(Clone, Copy)]
struct V4l2RequestBuffers {
    count: u32,
    type_: u32,
    memory: u32,
    capabilities: u32,
    flags: u8,
    reserved: [u8; 3],
}

#[repr(C)]
#[derive(Clone, Copy)]
struct V4l2Buffer {
    index: u32,
    type_: u32,
    bytesused: u32,
    flags: u32,
    field: u32,
    _pad: u32,
    timestamp: [u64; 2],
    timecode: [u8; 16],
    sequence: u32,
    memory: u32,
    m: u64,
    length: u32,
    reserved2: u32,
    request_fd: i32,
    _pad_end: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct V4l2CaptureParm {
    capability: u32,
    capturemode: u32,
    timeperframe_num: u32,
    timeperframe_den: u32,
    extendedmode: u32,
    readbuffers: u32,
    reserved: [u32; 4],
}

#[repr(C)]
#[derive(Clone, Copy)]
struct V4l2StreamParm {
    type_: u32,
    capture: V4l2CaptureParm,
    rest: [u8; 160],
}

#[repr(C)]
struct PollFd {
    fd: c_int,
    events: i16,
    revents: i16,
}

fn zeroed<T>() -> T {
    unsafe { std::mem::zeroed() }
}

fn c_string(bytes: &[u8]) -> String {
    let end = bytes
        .iter()
        .position(|byte| *byte == 0)
        .unwrap_or(bytes.len());
    String::from_utf8_lossy(&bytes[..end]).trim().to_string()
}

fn ioctl<T>(fd: c_int, request: c_ulong, value: &mut T) -> io::Result<()> {
    let result = unsafe { libc::ioctl(fd, request, value as *mut T) };
    if result < 0 {
        Err(io::Error::last_os_error())
    } else {
        Ok(())
    }
}

fn u32_at(bytes: &[u8], offset: usize) -> u32 {
    u32::from_ne_bytes([
        bytes[offset],
        bytes[offset + 1],
        bytes[offset + 2],
        bytes[offset + 3],
    ])
}

fn supported_format(code: u32) -> bool {
    matches!(
        code,
        V4L2_PIX_FMT_YUYV
            | V4L2_PIX_FMT_UYVY
            | V4L2_PIX_FMT_RGB24
            | V4L2_PIX_FMT_BGR24
            | V4L2_PIX_FMT_MJPEG
    )
}

fn enumerate_intervals(fd: c_int, pixel_format: u32, width: u32, height: u32) -> Vec<(u32, u32)> {
    let mut intervals = Vec::new();
    for index in 0..16u32 {
        let mut request = zeroed::<V4l2FrmIvalEnum>();
        request.index = index;
        request.pixel_format = pixel_format;
        request.width = width;
        request.height = height;
        if ioctl(fd, VIDIOC_ENUM_FRAMEINTERVALS, &mut request).is_err() {
            break;
        }
        if request.type_ == V4L2_FRMIVAL_TYPE_DISCRETE {
            let num = u32_at(&request.data, 0);
            let den = u32_at(&request.data, 4);
            if num > 0 && den > 0 {
                intervals.push((den, num));
            }
        } else {
            // Stepwise/continuous: take min and max interval endpoints.
            let min_num = u32_at(&request.data, 0);
            let min_den = u32_at(&request.data, 4);
            let max_num = u32_at(&request.data, 8);
            let max_den = u32_at(&request.data, 12);
            if max_den > 0 && max_num > 0 {
                intervals.push((max_den, max_num));
            }
            if min_den > 0 && min_num > 0 {
                intervals.push((min_den, min_num));
            }
            break;
        }
    }
    intervals.sort_unstable();
    intervals.dedup();
    intervals
}

fn enumerate_formats(fd: c_int) -> Vec<VideoFormat> {
    let mut formats = Vec::new();
    for format_index in 0..16u32 {
        let mut desc = zeroed::<V4l2Fmtdesc>();
        desc.index = format_index;
        desc.type_ = V4L2_BUF_TYPE_VIDEO_CAPTURE;
        if ioctl(fd, VIDIOC_ENUM_FMT, &mut desc).is_err() {
            break;
        }
        if !supported_format(desc.pixelformat) {
            continue;
        }
        let mut sizes = Vec::new();
        for size_index in 0..16u32 {
            let mut request = zeroed::<V4l2FrmSizeEnum>();
            request.index = size_index;
            request.pixel_format = desc.pixelformat;
            if ioctl(fd, VIDIOC_ENUM_FRAMESIZES, &mut request).is_err() {
                break;
            }
            let (width, height) = if request.type_ == V4L2_FRMSIZE_TYPE_DISCRETE {
                (u32_at(&request.data, 0), u32_at(&request.data, 4))
            } else {
                let min_w = u32_at(&request.data, 0);
                let max_w = u32_at(&request.data, 4);
                let min_h = u32_at(&request.data, 12);
                let max_h = u32_at(&request.data, 16);
                let width = max_w.min(3840).max(min_w);
                let height = max_h.min(2160).max(min_h);
                (width, height)
            };
            if width == 0 || height == 0 {
                continue;
            }
            sizes.push((width, height));
            if request.type_ != V4L2_FRMSIZE_TYPE_DISCRETE {
                break;
            }
            if sizes.len() >= 12 {
                break;
            }
        }
        sizes.sort_by(|a, b| (b.0 as u64 * b.1 as u64).cmp(&(a.0 as u64 * a.1 as u64)));
        sizes.dedup();
        for (width, height) in sizes {
            let intervals = enumerate_intervals(fd, desc.pixelformat, width, height);
            let intervals = if intervals.is_empty() {
                vec![(1, 30)]
            } else {
                intervals
            };
            for (fps_num, fps_den) in intervals {
                formats.push(VideoFormat {
                    width,
                    height,
                    fps_num,
                    fps_den,
                    pixel_format: desc.pixelformat,
                });
            }
        }
        if formats.len() > 768 {
            break;
        }
    }
    formats
}

/// Enumerate V4L2 capture devices and their real reported formats. Nodes that
/// are not video-capture devices (metadata/output nodes) are ignored.
pub fn list_cameras() -> Result<Vec<CameraDeviceInfo>, String> {
    let mut cameras = Vec::new();
    for index in 0..64 {
        let path = format!("/dev/video{index}");
        let c_path = match CString::new(path.clone()) {
            Ok(value) => value,
            Err(_) => continue,
        };
        let fd = unsafe { libc::open(c_path.as_ptr(), libc::O_RDWR | libc::O_NONBLOCK) };
        if fd < 0 {
            continue;
        }
        let mut capability = zeroed::<V4l2Capability>();
        if ioctl(fd, VIDIOC_QUERYCAP, &mut capability).is_err() {
            unsafe {
                libc::close(fd);
            }
            continue;
        }
        let caps = if capability.capabilities & V4L2_CAP_DEVICE_CAPS != 0 {
            capability.device_caps
        } else {
            capability.capabilities
        };
        if caps & V4L2_CAP_VIDEO_CAPTURE == 0 {
            unsafe {
                libc::close(fd);
            }
            continue;
        }
        let card = c_string(&capability.card);
        let bus = c_string(&capability.bus_info);
        let formats = enumerate_formats(fd);
        unsafe {
            libc::close(fd);
        }
        cameras.push(CameraDeviceInfo {
            id: path,
            name: if card.is_empty() {
                format!("V4L2 camera {index}")
            } else {
                format!("{card} ({index})")
            },
            card,
            bus,
            formats,
        });
    }
    Ok(cameras)
}

struct MappedBuffer {
    addr: usize,
    length: usize,
}

struct V4l2Device {
    fd: c_int,
    width: u32,
    height: u32,
    pixelformat: u32,
    bytesperline: u32,
    buffers: Vec<MappedBuffer>,
    streaming: bool,
}

impl V4l2Device {
    fn open(device_id: &str, request: &CameraCaptureRequest) -> Result<Self, String> {
        let device_path = if device_id.is_empty() || device_id == "default" {
            let cameras = list_cameras()?;
            cameras
                .first()
                .map(|camera| camera.id.clone())
                .unwrap_or_else(|| "/dev/video0".into())
        } else {
            device_id.to_string()
        };
        let c_path = CString::new(device_path.clone())
            .map_err(|_| "invalid V4L2 device path".to_string())?;
        let fd = unsafe { libc::open(c_path.as_ptr(), libc::O_RDWR | libc::O_NONBLOCK) };
        if fd < 0 {
            return Err(format!(
                "could not open camera '{device_path}': {}",
                io::Error::last_os_error()
            ));
        }
        let capabilities = list_cameras()
            .ok()
            .and_then(|cameras| cameras.into_iter().find(|camera| camera.id == device_path))
            .map(|camera| camera.formats)
            .unwrap_or_default();
        let negotiated = negotiate_video_format(
            &capabilities,
            request.requested_width,
            request.requested_height,
            request.requested_fps,
        )
        .unwrap_or(VideoFormat {
            width: if request.requested_width > 0 {
                request.requested_width
            } else {
                640
            },
            height: if request.requested_height > 0 {
                request.requested_height
            } else {
                480
            },
            fps_num: if request.requested_fps > 0 {
                request.requested_fps
            } else {
                30
            },
            fps_den: 1,
            pixel_format: V4L2_PIX_FMT_YUYV,
        });
        let mut pixel_candidates = vec![
            negotiated.pixel_format,
            V4L2_PIX_FMT_YUYV,
            V4L2_PIX_FMT_MJPEG,
            V4L2_PIX_FMT_RGB24,
            V4L2_PIX_FMT_BGR24,
            V4L2_PIX_FMT_UYVY,
        ];
        pixel_candidates.dedup();
        let mut selected_format = zeroed::<V4l2PixFormat>();
        let mut last_error = String::from("no supported V4L2 pixel format accepted");
        let mut success = false;
        for candidate in pixel_candidates {
            let mut format = zeroed::<V4l2Format>();
            format.type_ = V4L2_BUF_TYPE_VIDEO_CAPTURE;
            format.pix.width = negotiated.width;
            format.pix.height = negotiated.height;
            format.pix.pixelformat = candidate;
            format.pix.field = 1; // V4L2_FIELD_NONE
            if let Err(error) = ioctl(fd, VIDIOC_S_FMT, &mut format) {
                last_error = format!("V4L2 S_FMT failed: {error}");
                continue;
            }
            if !supported_format(format.pix.pixelformat) {
                last_error = format!(
                    "camera returned unsupported pixel format {}",
                    crate::media::video::pixel_format_name(format.pix.pixelformat)
                );
                continue;
            }
            selected_format = format.pix;
            success = true;
            break;
        }
        if !success {
            unsafe {
                libc::close(fd);
            }
            return Err(last_error);
        }
        // Configure frame rate via S_PARM/G_PARM when the driver supports it.
        let mut parm = zeroed::<V4l2StreamParm>();
        parm.type_ = V4L2_BUF_TYPE_VIDEO_CAPTURE;
        parm.capture.timeperframe_num = negotiated.fps_den.max(1);
        parm.capture.timeperframe_den = negotiated.fps_num.max(1);
        let _ = ioctl(fd, VIDIOC_S_PARM, &mut parm);
        let mut confirmed = zeroed::<V4l2StreamParm>();
        confirmed.type_ = V4L2_BUF_TYPE_VIDEO_CAPTURE;
        if ioctl(fd, VIDIOC_G_PARM, &mut confirmed).is_ok() {
            // Actual frame rate is queried by diagnostics via frame timestamps;
            // no need to fail if the driver ignores S_PARM.
        }

        let mut buffers_request = zeroed::<V4l2RequestBuffers>();
        buffers_request.count = 4;
        buffers_request.type_ = V4L2_BUF_TYPE_VIDEO_CAPTURE;
        buffers_request.memory = V4L2_MEMORY_MMAP;
        if let Err(error) = ioctl(fd, VIDIOC_REQBUFS, &mut buffers_request) {
            unsafe {
                libc::close(fd);
            }
            return Err(format!("V4L2 REQBUFS failed: {error}"));
        }
        let count = buffers_request.count.min(8);
        if count == 0 {
            unsafe {
                libc::close(fd);
            }
            return Err("camera allocated no capture buffers".into());
        }
        let mut buffers = Vec::new();
        for index in 0..count {
            let mut buffer = zeroed::<V4l2Buffer>();
            buffer.index = index;
            buffer.type_ = V4L2_BUF_TYPE_VIDEO_CAPTURE;
            buffer.memory = V4L2_MEMORY_MMAP;
            if let Err(error) = ioctl(fd, VIDIOC_QUERYBUF, &mut buffer) {
                let device = Self {
                    fd,
                    width: selected_format.width,
                    height: selected_format.height,
                    pixelformat: selected_format.pixelformat,
                    bytesperline: selected_format.bytesperline,
                    buffers,
                    streaming: false,
                };
                drop(device);
                return Err(format!("V4L2 QUERYBUF failed: {error}"));
            }
            let offset = buffer.m & 0xffff_ffff;
            let addr = unsafe {
                libc::mmap(
                    std::ptr::null_mut(),
                    buffer.length as usize,
                    libc::PROT_READ | libc::PROT_WRITE,
                    libc::MAP_SHARED,
                    fd,
                    offset as libc::off_t,
                )
            };
            if addr == libc::MAP_FAILED {
                let device = Self {
                    fd,
                    width: selected_format.width,
                    height: selected_format.height,
                    pixelformat: selected_format.pixelformat,
                    bytesperline: selected_format.bytesperline,
                    buffers,
                    streaming: false,
                };
                drop(device);
                return Err(format!("V4L2 mmap failed: {}", io::Error::last_os_error()));
            }
            buffers.push(MappedBuffer {
                addr: addr as usize,
                length: buffer.length as usize,
            });
        }
        for index in 0..buffers.len() as u32 {
            let mut buffer = zeroed::<V4l2Buffer>();
            buffer.index = index;
            buffer.type_ = V4L2_BUF_TYPE_VIDEO_CAPTURE;
            buffer.memory = V4L2_MEMORY_MMAP;
            if let Err(error) = ioctl(fd, VIDIOC_QBUF, &mut buffer) {
                let device = Self {
                    fd,
                    width: selected_format.width,
                    height: selected_format.height,
                    pixelformat: selected_format.pixelformat,
                    bytesperline: selected_format.bytesperline,
                    buffers,
                    streaming: false,
                };
                drop(device);
                return Err(format!("V4L2 initial QBUF failed: {error}"));
            }
        }
        let mut stream_type = V4L2_BUF_TYPE_VIDEO_CAPTURE as c_int;
        if let Err(error) = ioctl(fd, VIDIOC_STREAMON, &mut stream_type) {
            let device = Self {
                fd,
                width: selected_format.width,
                height: selected_format.height,
                pixelformat: selected_format.pixelformat,
                bytesperline: selected_format.bytesperline,
                buffers,
                streaming: false,
            };
            drop(device);
            return Err(format!("V4L2 STREAMON failed: {error}"));
        }
        Ok(Self {
            fd,
            width: selected_format.width,
            height: selected_format.height,
            pixelformat: selected_format.pixelformat,
            bytesperline: selected_format
                .bytesperline
                .max(selected_format.width.max(1)),
            buffers,
            streaming: true,
        })
    }

    fn dequeue(&self) -> Result<Option<V4l2Buffer>, String> {
        let mut poll = PollFd {
            fd: self.fd,
            events: POLLIN,
            revents: 0,
        };
        let ready = unsafe { libc::poll(&mut poll as *mut PollFd as *mut libc::pollfd, 1, 50) };
        if ready < 0 {
            let error = io::Error::last_os_error();
            if error.kind() == io::ErrorKind::Interrupted {
                return Ok(None);
            }
            return Err(format!("V4L2 poll failed: {error}"));
        }
        if ready == 0 {
            return Ok(None);
        }
        if poll.revents & (POLLERR | POLLHUP | POLLNVAL) != 0 {
            return Err("camera disconnected or device node removed".into());
        }
        if poll.revents & POLLIN == 0 {
            return Ok(None);
        }
        let mut buffer = zeroed::<V4l2Buffer>();
        buffer.type_ = V4L2_BUF_TYPE_VIDEO_CAPTURE;
        buffer.memory = V4L2_MEMORY_MMAP;
        match ioctl(self.fd, VIDIOC_DQBUF, &mut buffer) {
            Ok(()) => Ok(Some(buffer)),
            Err(error) if error.raw_os_error() == Some(libc::EAGAIN) => Ok(None),
            Err(error) => Err(format!("V4L2 DQBUF failed: {error}")),
        }
    }

    fn requeue(&self, index: u32) -> Result<(), String> {
        let mut buffer = zeroed::<V4l2Buffer>();
        buffer.index = index;
        buffer.type_ = V4L2_BUF_TYPE_VIDEO_CAPTURE;
        buffer.memory = V4L2_MEMORY_MMAP;
        ioctl(self.fd, VIDIOC_QBUF, &mut buffer)
            .map_err(|error| format!("V4L2 QBUF failed: {error}"))
    }

    fn convert(&self, buffer: &V4l2Buffer) -> Result<VideoFrame, String> {
        let index = buffer.index as usize;
        let mapped = self
            .buffers
            .get(index)
            .ok_or_else(|| "V4L2 returned an unknown buffer index".to_string())?;
        if mapped.length == 0 {
            return Err("V4L2 buffer is empty".into());
        }
        let raw_len = if buffer.bytesused > 0 {
            (buffer.bytesused as usize).min(mapped.length)
        } else {
            mapped.length
        };
        let data = unsafe { std::slice::from_raw_parts(mapped.addr as *const u8, raw_len) };
        let stride = (self.bytesperline as usize).max(self.width as usize);
        let rgba = match self.pixelformat {
            V4L2_PIX_FMT_YUYV => yuyv_to_rgba(
                data,
                self.width,
                self.height,
                (self.width as usize * 2).max(stride),
            ),
            V4L2_PIX_FMT_UYVY => uyvy_to_rgba(
                data,
                self.width,
                self.height,
                (self.width as usize * 2).max(stride),
            ),
            V4L2_PIX_FMT_RGB24 => rgb24_to_rgba(
                data,
                self.width,
                self.height,
                (self.width as usize * 3).max(stride),
            ),
            V4L2_PIX_FMT_BGR24 => bgr24_to_rgba(
                data,
                self.width,
                self.height,
                (self.width as usize * 3).max(stride),
            ),
            V4L2_PIX_FMT_MJPEG => {
                let image = image::load_from_memory_with_format(data, ImageFormat::Jpeg)
                    .map_err(|error| format!("MJPEG decode failed: {error}"))?;
                image.to_rgba8().into_raw()
            }
            other => {
                return Err(format!(
                    "unsupported V4L2 pixel format {}",
                    crate::media::video::pixel_format_name(other)
                ));
            }
        };
        if rgba.len() != self.width as usize * self.height as usize * 4 {
            return Err("V4L2 frame conversion produced an unexpected buffer size".into());
        }
        Ok(VideoFrame {
            width: self.width,
            height: self.height,
            rgba: Arc::from(rgba.into_boxed_slice()),
            timestamp_us: 0,
            media_pts_us: None,
            sequence: 0,
        })
    }
}

impl Drop for V4l2Device {
    fn drop(&mut self) {
        if self.streaming {
            let mut stream_type = V4L2_BUF_TYPE_VIDEO_CAPTURE as c_int;
            unsafe {
                let _ = libc::ioctl(self.fd, VIDIOC_STREAMOFF, &mut stream_type);
            }
        }
        for buffer in &self.buffers {
            unsafe {
                libc::munmap(buffer.addr as *mut c_void, buffer.length);
            }
        }
        unsafe {
            libc::close(self.fd);
        }
    }
}

struct V4l2Handle {
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

impl MediaHandle for V4l2Handle {
    fn stop(&mut self) {
        self.stop.store(true, Ordering::Release);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

impl Drop for V4l2Handle {
    fn drop(&mut self) {
        self.stop();
    }
}

pub fn start_camera(request: CameraCaptureRequest) -> Result<Box<dyn MediaHandle>, String> {
    let device = V4l2Device::open(&request.device_id, &request)?;
    request
        .status
        .set_negotiated_video((device.width, device.height));
    let stop = Arc::new(AtomicBool::new(false));
    let thread_stop = stop.clone();
    let status = request.status.clone();
    let store = request.store.clone();
    let key = request.key.clone();
    let timebase = request.timebase;
    let thread = thread::Builder::new()
        .name("broadcast-v4l2-capture".into())
        .spawn(move || {
            while !thread_stop.load(Ordering::Acquire) {
                match device.dequeue() {
                    Ok(None) => continue,
                    Ok(Some(buffer)) => {
                        let started = Instant::now();
                        let index = buffer.index;
                        let converted = device.convert(&buffer);
                        if let Err(error) = device.requeue(index) {
                            status.fail(error);
                            return;
                        }
                        match converted {
                            Ok(mut frame) => {
                                frame.timestamp_us = timebase.now_us();
                                let elapsed_ms = started.elapsed().as_secs_f32() * 1000.0;
                                store.publish(&key, frame, elapsed_ms);
                            }
                            Err(error) => {
                                store.record_frame_failure(&key, error);
                            }
                        }
                    }
                    Err(error) => {
                        if !thread_stop.load(Ordering::Acquire) {
                            // Store a visible error as well as the thread status
                            // so the engine retry/recovery path runs while the
                            // renderer shows why no picture is available.
                            store.mark_failed(&key, error.clone());
                            status.fail(error);
                        }
                        return;
                    }
                }
            }
            status.finish();
        })
        .map_err(|error| format!("could not spawn V4L2 capture thread: {error}"))?;
    Ok(Box::new(V4l2Handle {
        stop,
        thread: Some(thread),
    }))
}

#[allow(dead_code)]
fn _unused(_: MediaTimebase, _: Duration) {}
