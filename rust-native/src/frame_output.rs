//! Programme frame output contract and bounded frame queues.
//!
//! The compositor produces [`crate::compositor::ComposedFrame`]s. A frame that
//! is handed to an output consumer is wrapped in an [`OutputFrame`]:
//!
//! * **Ownership/lifetime** — pixel data lives in an `Arc`-allocated
//!   [`FramePixels`] buffer. Cloning an `OutputFrame` is an atomic refcount bump
//!   and the bytes stay valid (and immutable) until the last consumer drops its
//!   handle. The compositor never mutates or recycles a buffer that has been
//!   handed out, so there is no hidden borrow or reuse hazard.
//! * **Metadata** — dimensions, pixel format, colour space, timestamp,
//!   monotonic sequence number and render duration travel with the pixels.
//! * **Backpressure** — [`BoundedFrameQueue`] is a non-blocking single-producer
//!   queue with a fixed capacity. When a slow consumer lets the queue fill, the
//!   *oldest* queued frame is dropped (newest frame wins for live output) and
//!   counted. Memory use is bounded by `capacity` frames regardless of consumer
//!   speed.
//!
//! This is deliberately a queue + metadata contract, not a streaming or
//! encoding engine. Encoders/transport adapters consume [`OutputFrame`]s in
//! Phase 3.

use std::collections::VecDeque;
use std::sync::Arc;

use serde::{Deserialize, Serialize};

use crate::compositor::{RenderWarning, SurfaceKind};

/// Pixel layout and encoding of a frame buffer. Frames are always tightly
/// packed, top-to-bottom, with no row padding.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum PixelFormat {
    /// 8 bits per channel, R-G-B-A byte order, straight (unpremultiplied)
    /// alpha, sRGB encoded. This is the canonical compositor output format.
    Rgba8Srgb,
}

impl PixelFormat {
    pub fn bytes_per_pixel(self) -> usize {
        match self {
            Self::Rgba8Srgb => 4,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Rgba8Srgb => "RGBA8 sRGB (straight alpha)",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ColorPrimaries {
    Bt709,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum TransferFunction {
    Srgb,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ColorRange {
    Full,
}

/// Colour-space description carried by every output frame.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ColorSpaceInfo {
    pub primaries: ColorPrimaries,
    pub transfer: TransferFunction,
    pub range: ColorRange,
}

impl ColorSpaceInfo {
    pub const fn srgb() -> Self {
        Self {
            primaries: ColorPrimaries::Bt709,
            transfer: TransferFunction::Srgb,
            range: ColorRange::Full,
        }
    }
}

impl Default for ColorSpaceInfo {
    fn default() -> Self {
        Self::srgb()
    }
}

/// Metadata attached to every published frame.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FrameMetadata {
    /// Monotonic per-core output sequence number, starting at 1.
    pub sequence: u64,
    pub surface: SurfaceKind,
    pub scene_id: String,
    pub width: u32,
    pub height: u32,
    pub pixel_format: PixelFormat,
    pub color_space: ColorSpaceInfo,
    /// Wall-clock (or supplied) timestamp for the frame, milliseconds.
    pub timestamp_ms: u64,
    /// Scene-library generation that produced the frame.
    pub generation: u64,
    pub backend: String,
    pub render_duration_us: u64,
    pub transition: Option<String>,
}

impl FrameMetadata {
    pub fn byte_len(&self) -> usize {
        self.width as usize * self.height as usize * self.pixel_format.bytes_per_pixel()
    }
}

/// Immutable, reference-counted pixel buffer in the format declared by its
/// metadata. `FramePixels` is only constructed by the compositor output path.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FramePixels {
    width: u32,
    height: u32,
    format: PixelFormat,
    data: Arc<[u8]>,
}

impl FramePixels {
    /// Wrap an already-shared RGBA8 buffer without copying.
    pub fn from_arc_rgba8(width: u32, height: u32, data: Arc<[u8]>) -> Option<Self> {
        let expected = width as usize * height as usize * 4;
        if width == 0 || height == 0 || data.len() != expected {
            return None;
        }
        Some(Self {
            width,
            height,
            format: PixelFormat::Rgba8Srgb,
            data,
        })
    }

    /// Wrap an owned RGBA8 buffer without copying it.
    pub fn from_rgba8(width: u32, height: u32, bytes: Vec<u8>) -> Option<Self> {
        let expected = width as usize * height as usize * 4;
        if width == 0 || height == 0 || bytes.len() != expected {
            return None;
        }
        Some(Self {
            width,
            height,
            format: PixelFormat::Rgba8Srgb,
            data: Arc::from(bytes.into_boxed_slice()),
        })
    }

    pub fn width(&self) -> u32 {
        self.width
    }

    pub fn height(&self) -> u32 {
        self.height
    }

    pub fn format(&self) -> PixelFormat {
        self.format
    }

    pub fn data(&self) -> &[u8] {
        &self.data
    }

    pub fn arc(&self) -> Arc<[u8]> {
        self.data.clone()
    }

    pub fn len_bytes(&self) -> usize {
        self.data.len()
    }
}

/// One rendered frame ready for an output consumer.
#[derive(Clone, Debug)]
pub struct OutputFrame {
    pub metadata: FrameMetadata,
    pub pixels: Arc<FramePixels>,
    pub warnings: Vec<RenderWarning>,
}

impl OutputFrame {
    pub fn width(&self) -> u32 {
        self.metadata.width
    }

    pub fn height(&self) -> u32 {
        self.metadata.height
    }

    pub fn data(&self) -> &[u8] {
        self.pixels.data()
    }

    pub fn sequence(&self) -> u64 {
        self.metadata.sequence
    }

    pub fn timestamp_ms(&self) -> u64 {
        self.metadata.timestamp_ms
    }

    /// True when every pixel is opaque black. Used by tests and diagnostics.
    pub fn is_black(&self) -> bool {
        self.data()
            .chunks_exact(4)
            .all(|px| px[0] == 0 && px[1] == 0 && px[2] == 0)
    }
}

/// Result of a non-blocking push into a bounded frame queue.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FramePushOutcome {
    Enqueued {
        sequence: u64,
        depth: usize,
    },
    /// Queue was full; the oldest queued frame was discarded to make room.
    DroppedOldest {
        dropped_sequence: u64,
        sequence: u64,
        depth: usize,
    },
}

impl FramePushOutcome {
    pub fn sequence(self) -> u64 {
        match self {
            Self::Enqueued { sequence, .. } | Self::DroppedOldest { sequence, .. } => sequence,
        }
    }

    pub fn dropped(self) -> bool {
        matches!(self, Self::DroppedOldest { .. })
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FrameQueueStats {
    pub capacity: usize,
    pub depth: usize,
    pub high_water_mark: usize,
    pub pushed: u64,
    pub popped: u64,
    pub dropped_frames: u64,
    /// `depth / capacity`, clamped to 0..=1.
    pub pressure: f32,
    pub latest_sequence: Option<u64>,
}

impl FrameQueueStats {
    pub fn is_full(&self) -> bool {
        self.depth >= self.capacity
    }
}

/// Bounded, non-blocking FIFO of rendered frames.
///
/// Pushing when full drops the oldest queued frame instead of blocking the
/// compositor. Popping never blocks. Capacity is at least 1.
#[derive(Clone, Debug)]
pub struct BoundedFrameQueue {
    capacity: usize,
    queue: VecDeque<OutputFrame>,
    high_water_mark: usize,
    pushed: u64,
    popped: u64,
    dropped_frames: u64,
    latest_sequence: Option<u64>,
}

impl BoundedFrameQueue {
    pub fn new(capacity: usize) -> Self {
        Self {
            capacity: capacity.max(1),
            queue: VecDeque::new(),
            high_water_mark: 0,
            pushed: 0,
            popped: 0,
            dropped_frames: 0,
            latest_sequence: None,
        }
    }

    pub fn capacity(&self) -> usize {
        self.capacity
    }

    /// Change capacity without blocking. Shrinking keeps the newest frames and
    /// counts the discarded older ones as dropped.
    pub fn set_capacity(&mut self, capacity: usize) {
        let capacity = capacity.max(1);
        if capacity == self.capacity {
            return;
        }
        self.capacity = capacity;
        while self.queue.len() > self.capacity {
            self.queue.pop_front();
            self.dropped_frames += 1;
        }
        self.high_water_mark = self.high_water_mark.min(self.capacity);
    }

    pub fn len(&self) -> usize {
        self.queue.len()
    }

    pub fn is_empty(&self) -> bool {
        self.queue.is_empty()
    }

    pub fn is_full(&self) -> bool {
        self.queue.len() >= self.capacity
    }

    pub fn push(&mut self, frame: OutputFrame) -> FramePushOutcome {
        let sequence = frame.sequence();
        let mut dropped_sequence = None;
        while self.queue.len() >= self.capacity {
            if let Some(dropped) = self.queue.pop_front() {
                dropped_sequence = Some(dropped.sequence());
                self.dropped_frames += 1;
            } else {
                break;
            }
        }
        self.queue.push_back(frame);
        self.pushed += 1;
        self.latest_sequence = Some(sequence);
        self.high_water_mark = self.high_water_mark.max(self.queue.len());
        match dropped_sequence {
            Some(dropped_sequence) => FramePushOutcome::DroppedOldest {
                dropped_sequence,
                sequence,
                depth: self.queue.len(),
            },
            None => FramePushOutcome::Enqueued {
                sequence,
                depth: self.queue.len(),
            },
        }
    }

    /// Pop the oldest queued frame without blocking.
    pub fn try_pop(&mut self) -> Option<OutputFrame> {
        let frame = self.queue.pop_front()?;
        self.popped += 1;
        Some(frame)
    }

    pub fn pop(&mut self) -> Option<OutputFrame> {
        self.try_pop()
    }

    /// Peek the newest queued frame (useful for monitor preview without
    /// consuming it from the encoder-facing queue).
    pub fn latest(&self) -> Option<&OutputFrame> {
        self.queue.back()
    }

    pub fn oldest(&self) -> Option<&OutputFrame> {
        self.queue.front()
    }

    pub fn drain(&mut self, max: usize) -> Vec<OutputFrame> {
        let count = max.min(self.queue.len());
        let mut out = Vec::with_capacity(count);
        for _ in 0..count {
            if let Some(frame) = self.try_pop() {
                out.push(frame);
            }
        }
        out
    }

    pub fn clear(&mut self) {
        self.queue.clear();
    }

    pub fn stats(&self) -> FrameQueueStats {
        FrameQueueStats {
            capacity: self.capacity,
            depth: self.queue.len(),
            high_water_mark: self.high_water_mark,
            pushed: self.pushed,
            popped: self.popped,
            dropped_frames: self.dropped_frames,
            pressure: self.queue.len() as f32 / self.capacity as f32,
            latest_sequence: self.latest_sequence,
        }
    }
}

impl Default for BoundedFrameQueue {
    fn default() -> Self {
        Self::new(2)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn frame(seq: u64) -> OutputFrame {
        let pixels = FramePixels::from_rgba8(1, 1, vec![seq as u8, 0, 0, 255]).unwrap();
        OutputFrame {
            metadata: FrameMetadata {
                sequence: seq,
                surface: SurfaceKind::Programme,
                scene_id: "s".into(),
                width: 1,
                height: 1,
                pixel_format: PixelFormat::Rgba8Srgb,
                color_space: ColorSpaceInfo::srgb(),
                timestamp_ms: seq,
                generation: 1,
                backend: "test".into(),
                render_duration_us: 0,
                transition: None,
            },
            pixels: Arc::new(pixels),
            warnings: Vec::new(),
        }
    }

    #[test]
    fn queue_is_bounded_and_drops_oldest_without_blocking() {
        let mut queue = BoundedFrameQueue::new(2);
        assert!(!queue.push(frame(1)).dropped());
        assert!(!queue.push(frame(2)).dropped());
        let outcome = queue.push(frame(3));
        assert_eq!(
            outcome,
            FramePushOutcome::DroppedOldest {
                dropped_sequence: 1,
                sequence: 3,
                depth: 2
            }
        );
        assert_eq!(queue.len(), 2);
        assert_eq!(queue.oldest().unwrap().sequence(), 2);
        assert_eq!(queue.latest().unwrap().sequence(), 3);
        let stats = queue.stats();
        assert_eq!(stats.dropped_frames, 1);
        assert_eq!(stats.high_water_mark, 2);
        assert_eq!(stats.pressure, 1.0);
        assert_eq!(queue.try_pop().unwrap().sequence(), 2);
        assert_eq!(queue.try_pop().unwrap().sequence(), 3);
        assert!(queue.try_pop().is_none());
        assert_eq!(queue.stats().popped, 2);
    }

    #[test]
    fn frames_share_pixels_through_arc_without_copying() {
        let original = frame(7);
        let clone = original.clone();
        assert!(Arc::ptr_eq(&original.pixels, &clone.pixels));
        assert_eq!(original.data(), clone.data());
    }

    #[test]
    fn shrinking_capacity_keeps_newest_and_counts_drops() {
        let mut queue = BoundedFrameQueue::new(4);
        for seq in 1..=4 {
            queue.push(frame(seq));
        }
        queue.set_capacity(2);
        assert_eq!(queue.len(), 2);
        assert_eq!(queue.try_pop().unwrap().sequence(), 3);
        assert_eq!(queue.try_pop().unwrap().sequence(), 4);
        assert_eq!(queue.stats().dropped_frames, 2);
    }
}
