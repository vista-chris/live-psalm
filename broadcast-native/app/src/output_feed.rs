//! Raw Programme/Preview frame fan-out for native GPUI output windows.
//!
//! The main window publishes the latest rendered frames here without copying
//! pixels (the RGBA buffer is an `Arc<[u8]>` owned by the compositor/render
//! worker). Secondary output windows read the same feed and encode only their
//! own display image, avoiding JPEG/network round trips for local displays.

use std::sync::{Arc, Mutex};

use broadcast_core::compositor::ComposedFrame;
use broadcast_core::network::StageState;
use broadcast_core::studio::ProgrammeSource;

/// Latest rendered frame plus its presentation metadata.
#[derive(Clone, Debug)]
pub struct OutputFeedFrame {
    /// Frame width in pixels.
    pub width: u32,
    /// Frame height in pixels.
    pub height: u32,
    /// Straight-alpha RGBA pixels shared with the compositor/render worker.
    pub pixels: Arc<[u8]>,
    /// Presentation or scene title.
    pub title: String,
    /// Slide/scene subtitle.
    pub subtitle: String,
    /// Source that produced the frame.
    pub source: ProgrammeSource,
    /// Monotonic frame sequence assigned by the producer.
    pub sequence: u64,
    /// Whether the Studio surface is blacked out.
    pub black: bool,
    /// Whether the Studio surface is cleared.
    pub cleared: bool,
}

impl OutputFeedFrame {
    /// Build a feed frame from a composed frame without copying pixels.
    pub fn from_frame(
        frame: &ComposedFrame,
        title: String,
        subtitle: String,
        source: ProgrammeSource,
        black: bool,
        cleared: bool,
    ) -> Option<Self> {
        let (width, height, pixels) = frame.rgba_arc()?;
        Some(Self {
            width,
            height,
            pixels,
            title,
            subtitle,
            source,
            sequence: frame.sequence,
            black,
            cleared,
        })
    }

    fn same_pixels(&self, other: &Self) -> bool {
        self.width == other.width
            && self.height == other.height
            && Arc::ptr_eq(&self.pixels, &other.pixels)
            && self.source == other.source
            && self.title == other.title
            && self.subtitle == other.subtitle
            && self.black == other.black
            && self.cleared == other.cleared
    }
}

/// Latest published Preview and Programme frames.
#[derive(Clone, Debug, Default)]
pub struct OutputFeed {
    /// Preview frame.
    pub preview: Option<OutputFeedFrame>,
    /// Programme frame.
    pub programme: Option<OutputFeedFrame>,
    /// Current stage message shown on the confidence display.
    pub stage_message: Option<String>,
    /// Latest confidence/stage state (current/next text, notes, countdown and
    /// cue metadata) used by native Stage and Multiview windows.
    pub stage: StageState,
    /// Increments whenever visible frame data or metadata changes.
    pub revision: u64,
}

/// Thread-safe shared feed consumed by secondary output windows.
#[derive(Clone, Default)]
pub struct SharedOutputFeed {
    inner: Arc<Mutex<OutputFeed>>,
}

impl SharedOutputFeed {
    /// Create an empty feed.
    pub fn new() -> Self {
        Self::default()
    }

    /// Publish latest Preview and Programme frames; returns whether revision
    /// advanced.
    pub fn update(
        &self,
        preview: Option<OutputFeedFrame>,
        programme: Option<OutputFeedFrame>,
    ) -> bool {
        let mut guard = self
            .inner
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let preview_changed = match (&guard.preview, &preview) {
            (Some(old), Some(new)) => !old.same_pixels(new),
            (None, None) => false,
            _ => true,
        };
        let programme_changed = match (&guard.programme, &programme) {
            (Some(old), Some(new)) => !old.same_pixels(new),
            (None, None) => false,
            _ => true,
        };
        if preview.is_some() {
            guard.preview = preview;
        }
        if programme.is_some() {
            guard.programme = programme;
        }
        if preview_changed || programme_changed {
            guard.revision = guard.revision.wrapping_add(1);
            true
        } else {
            false
        }
    }

    /// Snapshot the latest feed.
    pub fn snapshot(&self) -> OutputFeed {
        self.inner
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clone()
    }

    /// Publish the current stage message (or clear it). Returns whether the
    /// visible metadata changed.
    pub fn set_stage_message(&self, message: Option<String>) -> bool {
        let mut guard = self
            .inner
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let message = message.filter(|text| !text.trim().is_empty());
        if guard.stage_message == message {
            return false;
        }
        guard.stage_message = message;
        guard.revision = guard.revision.wrapping_add(1);
        true
    }

    /// Publish the latest confidence stage state. Returns whether metadata
    /// changed and the revision advanced.
    pub fn set_stage_state(&self, stage: StageState) -> bool {
        let mut guard = self
            .inner
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if guard.stage == stage {
            return false;
        }
        guard.stage = stage;
        guard.revision = guard.revision.wrapping_add(1);
        true
    }

    /// Current revision.
    pub fn revision(&self) -> u64 {
        self.inner
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .revision
    }
}


#[cfg(test)]
mod tests {
    use super::*;

    fn frame(width: u32, height: u32, value: u8, title: &str) -> OutputFeedFrame {
        OutputFeedFrame {
            width,
            height,
            pixels: Arc::from(vec![value; (width * height * 4) as usize].into_boxed_slice()),
            title: title.to_owned(),
            subtitle: String::new(),
            source: ProgrammeSource::Studio,
            sequence: 1,
            black: false,
            cleared: false,
        }
    }

    #[test]
    fn shared_feed_updates_revision_only_on_visible_change() {
        let feed = SharedOutputFeed::new();
        assert_eq!(feed.revision(), 0);
        let first = frame(4, 4, 10, "Slide 1");
        assert!(feed.update(Some(first.clone()), None));
        assert_eq!(feed.revision(), 1);
        // Identical frame metadata/pixels pointer does not bump revision.
        assert!(!feed.update(Some(first.clone()), None));
        assert_eq!(feed.revision(), 1);
        // New pixels bump revision.
        assert!(feed.update(Some(first), Some(frame(4, 4, 20, "Slide 2"))));
        let snapshot = feed.snapshot();
        assert_eq!(snapshot.revision, 2);
        assert_eq!(snapshot.programme.expect("programme").title, "Slide 2");
        assert!(feed.set_stage_message(Some("Please silence phones".to_owned())));
        assert_eq!(feed.revision(), 3);
        assert!(!feed.set_stage_message(Some("Please silence phones".to_owned())));
        assert_eq!(
            feed.snapshot().stage_message.as_deref(),
            Some("Please silence phones")
        );
        assert!(feed.set_stage_message(None));
        assert_eq!(feed.revision(), 4);
        assert_eq!(snapshot.preview.expect("preview").title, "Slide 1");
        let mut stage = StageState::default();
        stage.notes = "Speaker note".to_owned();
        assert!(feed.set_stage_state(stage.clone()));
        assert_eq!(feed.revision(), 5);
        assert!(!feed.set_stage_state(stage));
        assert_eq!(feed.snapshot().stage.notes, "Speaker note");
    }
}
