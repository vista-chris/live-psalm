//! Background render worker for the operator window.
//!
//! The GPUI UI thread owns the authoritative [`BroadcastCore`] and mutates it
//! (scene edits, Preview/Programme routing, transitions, audio, outputs), but
//! it never composes pixels. A dedicated thread owns a render mirror of the
//! core, applies cheap [`RenderStateSnapshot`] updates, and renders the
//! Preview/Programme monitors, the editor canvas and full-resolution live
//! Programme frames with its own software-compositor caches.
//!
//! Frames are handed back through a mutex-protected slot guarded by a content
//! revision; the UI only repaints when pixels or metadata actually changed.
//! Live Programme frames are queued in a small bounded hand-off ring and
//! ingested by the authoritative core into its own bounded output queue.

use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use broadcast_core::broadcast::PlanCacheStats;
use broadcast_core::broadcast::{BroadcastCore, RenderStateSnapshot, Surface};
use broadcast_core::compositor::{ComposedFrame, CompositorDiagnostics, SourceSnapshot};
use broadcast_core::scene::model::now_millis;

pub const MONITOR_W: u32 = 352;
pub const MONITOR_H: u32 = 198;
const WORKER_INTERVAL: Duration = Duration::from_millis(33);
const LIVE_HANDOFF_CAPACITY: usize = 4;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EditorViewRequest {
    pub scene_id: String,
    pub width: u32,
    pub height: u32,
}

#[derive(Clone)]
pub struct WorkerInput {
    pub state: Arc<RenderStateSnapshot>,
    pub editor: Option<EditorViewRequest>,
    pub live: bool,
    /// Render full-resolution Preview/Programme frames for native output
    /// windows (Audience/Stage/LED/Multiview) instead of the small monitor
    /// preview frames.
    pub outputs: bool,
}

#[derive(Clone, Debug, Default)]
pub struct RenderWorkerStats {
    pub cycles: u64,
    pub frames_rendered: u64,
    pub live_frames_produced: u64,
    pub preview_ms: f32,
    pub programme_ms: f32,
    pub editor_ms: f32,
    pub live_ms: f32,
    pub last_cycle_ms: f32,
    pub measured_cycle_fps: f32,
    pub last_error: Option<String>,
}

#[derive(Clone, Debug, Default)]
pub struct RenderWorkerSnapshot {
    pub stats: RenderWorkerStats,
    pub compositor: CompositorDiagnostics,
    pub sources: SourceSnapshot,
    pub plan_cache: PlanCacheStats,
}

#[derive(Clone, Debug)]
struct SurfaceSlot {
    frame: Option<Arc<ComposedFrame>>,
    pixel_ptr: usize,
    error: Option<String>,
}

impl SurfaceSlot {
    fn empty() -> Self {
        Self {
            frame: None,
            pixel_ptr: 0,
            error: None,
        }
    }

    /// Store a render result and return true when the visible pixels,
    /// metadata or error text changed. Static cached frames reuse the same
    /// pixel allocation, so repeated identical renders do not repaint the UI.
    fn update(&mut self, result: Result<ComposedFrame, String>) -> bool {
        match result {
            Ok(frame) => {
                let pixel_ptr = frame
                    .rgba_arc()
                    .map(|(_, _, bytes)| Arc::as_ptr(&bytes) as *const u8 as usize)
                    .unwrap_or(0);
                let unchanged = self.error.is_none()
                    && self.pixel_ptr == pixel_ptr
                    && self.frame.as_ref().is_some_and(|existing| {
                        existing.scene_id == frame.scene_id
                            && existing.generation == frame.generation
                            && existing.warnings.len() == frame.warnings.len()
                    });
                if unchanged {
                    return false;
                }
                self.frame = Some(Arc::new(frame));
                self.pixel_ptr = pixel_ptr;
                self.error = None;
                true
            }
            Err(message) => {
                if self.error.as_deref() == Some(message.as_str()) {
                    return false;
                }
                self.frame = None;
                self.pixel_ptr = 0;
                self.error = Some(message);
                true
            }
        }
    }

    fn result(&self, pending_message: &str) -> Result<Arc<ComposedFrame>, String> {
        if let Some(frame) = &self.frame {
            return Ok(frame.clone());
        }
        Err(self
            .error
            .clone()
            .unwrap_or_else(|| pending_message.to_string()))
    }
}

#[derive(Clone, Debug)]
struct EditorSlot {
    scene_id: Option<String>,
    surface: SurfaceSlot,
}

impl EditorSlot {
    fn empty() -> Self {
        Self {
            scene_id: None,
            surface: SurfaceSlot::empty(),
        }
    }
}

struct RenderSlots {
    revision: u64,
    preview: SurfaceSlot,
    programme: SurfaceSlot,
    feed_preview: SurfaceSlot,
    feed_programme: SurfaceSlot,
    editor: EditorSlot,
    live_pending: VecDeque<ComposedFrame>,
    snapshot: RenderWorkerSnapshot,
}

impl RenderSlots {
    fn new() -> Self {
        Self {
            revision: 0,
            preview: SurfaceSlot::empty(),
            programme: SurfaceSlot::empty(),
            feed_preview: SurfaceSlot::empty(),
            feed_programme: SurfaceSlot::empty(),
            editor: EditorSlot::empty(),
            live_pending: VecDeque::with_capacity(LIVE_HANDOFF_CAPACITY),
            snapshot: RenderWorkerSnapshot::default(),
        }
    }
}

struct Mailbox {
    latest: Mutex<Option<WorkerInput>>,
    closed: AtomicBool,
    ready: Condvar,
}

impl Mailbox {
    fn submit(&self, input: WorkerInput) {
        let mut guard = self
            .latest
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        *guard = Some(input);
        drop(guard);
        self.ready.notify_one();
    }

    fn close(&self) {
        self.closed.store(true, Ordering::Release);
        self.ready.notify_all();
    }
}

pub struct RenderWorker {
    mailbox: Arc<Mailbox>,
    slots: Arc<Mutex<RenderSlots>>,
    revision: Arc<AtomicU64>,
    thread: Option<thread::JoinHandle<()>>,
}

impl RenderWorker {
    pub fn spawn() -> Self {
        let mailbox = Arc::new(Mailbox {
            latest: Mutex::new(None),
            closed: AtomicBool::new(false),
            ready: Condvar::new(),
        });
        let slots = Arc::new(Mutex::new(RenderSlots::new()));
        let revision = Arc::new(AtomicU64::new(0));
        let worker_mailbox = mailbox.clone();
        let worker_slots = slots.clone();
        let worker_revision = revision.clone();
        let thread = thread::Builder::new()
            .name("broadcast-render-worker".into())
            .spawn(move || worker_loop(worker_mailbox, worker_slots, worker_revision))
            .ok();
        Self {
            mailbox,
            slots,
            revision,
            thread,
        }
    }

    /// Publish the newest input state without blocking. The worker always
    /// takes the latest input, so a slow render never builds an unbounded
    /// queue of stale snapshots.
    pub fn submit(&self, input: WorkerInput) {
        self.mailbox.submit(input);
    }

    /// Monotonic content revision; increments only when visible frames or
    /// metadata changed or a live frame was produced.
    pub fn revision(&self) -> u64 {
        self.revision.load(Ordering::Acquire)
    }

    pub fn preview_frame(&self) -> Result<Arc<ComposedFrame>, String> {
        let slots = lock_slots(&self.slots);
        slots
            .preview
            .result("Preview is rendering on the background worker…")
    }

    pub fn programme_frame(&self) -> Result<Arc<ComposedFrame>, String> {
        let slots = lock_slots(&self.slots);
        slots
            .programme
            .result("Programme is rendering on the background worker…")
    }

    /// Full-resolution Preview frame for native output windows and the Stage
    /// confidence monitor.
    pub fn feed_preview_frame(&self) -> Result<Arc<ComposedFrame>, String> {
        let slots = lock_slots(&self.slots);
        slots
            .feed_preview
            .result("Preview output is rendering on the background worker…")
    }

    /// Full-resolution Programme frame for Audience/LED/Stage/Multiview
    /// output windows. This is rendered above the tiny shell monitor size so
    /// projected text stays crisp after display scaling.
    pub fn feed_programme_frame(&self) -> Result<Arc<ComposedFrame>, String> {
        let slots = lock_slots(&self.slots);
        slots
            .feed_programme
            .result("Programme output is rendering on the background worker…")
    }

    pub fn editor_frame(&self, scene_id: &str) -> Result<Arc<ComposedFrame>, String> {
        let slots = lock_slots(&self.slots);
        if slots.editor.scene_id.as_deref() != Some(scene_id) {
            return Err("Scene is rendering on the background worker…".into());
        }
        slots
            .editor
            .surface
            .result("Scene is rendering on the background worker…")
    }

    pub fn take_live_frames(&self) -> Vec<ComposedFrame> {
        let mut slots = lock_slots(&self.slots);
        slots.live_pending.drain(..).collect()
    }

    pub fn snapshot(&self) -> RenderWorkerSnapshot {
        lock_slots(&self.slots).snapshot.clone()
    }
}

impl Drop for RenderWorker {
    fn drop(&mut self) {
        self.mailbox.close();
        // The thread may be in the middle of a long debug-mode render when the
        // window closes. Do not block UI shutdown waiting for it; the process
        // exits once GPUI returns and the thread observes `closed`.
        let _ = self.thread.take();
    }
}

fn lock_slots(slots: &Mutex<RenderSlots>) -> std::sync::MutexGuard<'_, RenderSlots> {
    slots
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

fn worker_loop(mailbox: Arc<Mailbox>, slots: Arc<Mutex<RenderSlots>>, revision: Arc<AtomicU64>) {
    let mut mirror = BroadcastCore::new();
    let mut last_input: Option<WorkerInput> = None;
    let mut last_state: Option<Arc<RenderStateSnapshot>> = None;
    let mut cumulative = RenderWorkerStats::default();
    let started_at = Instant::now();
    let mut last_live: Option<Instant> = None;
    let mut last_cycle = Instant::now() - WORKER_INTERVAL;

    loop {
        if mailbox.closed.load(Ordering::Acquire) {
            break;
        }
        // Wait for the next cadence tick, or wake immediately when the UI
        // publishes a new state snapshot.
        let deadline = last_cycle + WORKER_INTERVAL;
        let mut guard = mailbox
            .latest
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if guard.is_none() {
            let now = Instant::now();
            if now < deadline {
                let (next_guard, _) = mailbox
                    .ready
                    .wait_timeout(guard, deadline - now)
                    .unwrap_or_else(|poisoned| poisoned.into_inner());
                guard = next_guard;
            }
        }
        if let Some(input) = guard.take() {
            last_input = Some(input);
        }
        drop(guard);
        if mailbox.closed.load(Ordering::Acquire) {
            break;
        }

        let Some(input) = last_input.as_ref() else {
            continue;
        };

        let cycle_started = Instant::now();
        let state_changed = last_state
            .as_ref()
            .is_none_or(|previous| previous.as_ref() != input.state.as_ref());
        if state_changed {
            mirror.apply_render_state_snapshot(&input.state);
            last_state = Some(input.state.clone());
            last_live = None;
        }

        let now = now_millis();
        cumulative.last_error = None;

        let preview_started = Instant::now();
        let preview = mirror.render_surface_view(Surface::Preview, now, MONITOR_W, MONITOR_H);
        cumulative.preview_ms = elapsed_ms(preview_started);

        let programme_started = Instant::now();
        let programme = mirror.render_surface_view(Surface::Programme, now, MONITOR_W, MONITOR_H);
        cumulative.programme_ms = elapsed_ms(programme_started);

        let (feed_preview, feed_programme) = if input.outputs {
            let (width, height) = input.state.output_dimensions();
            let preview = mirror.render_surface_view(Surface::Preview, now, width, height);
            let programme = mirror.render_surface_view(Surface::Programme, now, width, height);
            (Some(preview), Some(programme))
        } else {
            (None, None)
        };

        let editor_started = Instant::now();
        let editor_result = input.editor.as_ref().map(|request| {
            let result = mirror.render_scene_frame(
                &request.scene_id,
                now,
                request.width.max(16),
                request.height.max(16),
            );
            (request.scene_id.clone(), result)
        });
        cumulative.editor_ms = elapsed_ms(editor_started);

        let live_started = Instant::now();
        let mut live_frame = None;
        let mut live_error: Option<String> = None;
        let output_fps = mirror.output_settings().fps.clamp(1, 120);
        let live_interval =
            Duration::from_millis(1000 / u64::from(output_fps)).max(Duration::from_millis(10));
        let live_due = last_live.is_none_or(|at| at.elapsed() >= live_interval);
        if input.live && live_due {
            let (width, height) = input.state.output_dimensions();
            match mirror.render_surface_view(Surface::Programme, now, width, height) {
                Ok(frame) => {
                    live_frame = Some(frame);
                    cumulative.live_frames_produced =
                        cumulative.live_frames_produced.wrapping_add(1);
                }
                Err(error) => live_error = Some(error.to_string()),
            }
            last_live = Some(Instant::now());
        }
        cumulative.live_ms = elapsed_ms(live_started);

        if let Some(error) = live_error {
            cumulative.last_error = Some(error);
        }
        if let Err(error) = &preview {
            cumulative.last_error = Some(error.to_string());
        }
        if let Err(error) = &programme {
            cumulative.last_error = Some(error.to_string());
        }
        if let Some(Err(error)) = &feed_preview {
            cumulative.last_error = Some(error.to_string());
        }
        if let Some(Err(error)) = &feed_programme {
            cumulative.last_error = Some(error.to_string());
        }
        if let Some((_, Err(error))) = &editor_result {
            cumulative.last_error = Some(error.to_string());
        }

        cumulative.cycles = cumulative.cycles.wrapping_add(1);
        cumulative.frames_rendered = cumulative
            .frames_rendered
            .wrapping_add(2 + u64::from(editor_result.is_some()) + u64::from(live_frame.is_some()));
        cumulative.last_cycle_ms = elapsed_ms(cycle_started);
        cumulative.measured_cycle_fps =
            cumulative.cycles as f32 / started_at.elapsed().as_secs_f32().max(0.001);

        let mut changed = false;
        let mut guard = lock_slots(&slots);
        if guard
            .preview
            .update(preview.map_err(|error| error.to_string()))
        {
            changed = true;
        }
        if guard
            .programme
            .update(programme.map_err(|error| error.to_string()))
        {
            changed = true;
        }
        if let Some(feed_preview) = feed_preview {
            if guard
                .feed_preview
                .update(feed_preview.map_err(|error| error.to_string()))
            {
                changed = true;
            }
        } else if guard.feed_preview.frame.is_some() || guard.feed_preview.error.is_some() {
            guard.feed_preview = SurfaceSlot::empty();
        }
        if let Some(feed_programme) = feed_programme {
            if guard
                .feed_programme
                .update(feed_programme.map_err(|error| error.to_string()))
            {
                changed = true;
            }
        } else if guard.feed_programme.frame.is_some() || guard.feed_programme.error.is_some() {
            guard.feed_programme = SurfaceSlot::empty();
        }
        if let Some((scene_id, result)) = editor_result {
            if guard.editor.scene_id.as_deref() != Some(scene_id.as_str()) {
                guard.editor.scene_id = Some(scene_id);
                guard.editor.surface = SurfaceSlot::empty();
                changed = true;
            }
            if guard
                .editor
                .surface
                .update(result.map_err(|error| error.to_string()))
            {
                changed = true;
            }
        }
        if let Some(frame) = live_frame {
            if guard.live_pending.len() >= LIVE_HANDOFF_CAPACITY {
                guard.live_pending.pop_front();
            }
            guard.live_pending.push_back(frame);
            changed = true;
        }
        guard.snapshot = RenderWorkerSnapshot {
            stats: cumulative.clone(),
            compositor: mirror.compositor_diagnostics(),
            sources: mirror.source_snapshot(),
            plan_cache: mirror.plan_cache_stats(),
        };
        if changed {
            guard.revision = guard.revision.wrapping_add(1);
            revision.store(guard.revision, Ordering::Release);
        }
        drop(guard);

        last_cycle = Instant::now();
    }
}

fn elapsed_ms(started: Instant) -> f32 {
    started.elapsed().as_secs_f32() * 1000.0
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    fn wait_for<T>(timeout: Duration, mut poll: impl FnMut() -> Option<T>) -> T {
        let deadline = Instant::now() + timeout;
        loop {
            if let Some(value) = poll() {
                return value;
            }
            assert!(
                Instant::now() < deadline,
                "background render worker did not publish a frame in time"
            );
            thread::sleep(Duration::from_millis(10));
        }
    }

    #[test]
    fn worker_renders_mirrored_surfaces_and_editor_without_publishing_live() {
        let mut core = BroadcastCore::new();
        let programme_scene = core.library().active_scene_id.clone();
        let preview_scene = core.create_scene("Worker preview", 10);
        let worker = RenderWorker::spawn();

        worker.submit(WorkerInput {
            state: Arc::new(core.render_state_snapshot()),
            editor: Some(EditorViewRequest {
                scene_id: preview_scene.clone(),
                width: 320,
                height: 180,
            }),
            live: false,
            outputs: false,
        });

        let preview = wait_for(Duration::from_secs(15), || worker.preview_frame().ok());
        let programme = wait_for(Duration::from_secs(15), || worker.programme_frame().ok());
        let editor = wait_for(Duration::from_secs(15), || {
            worker.editor_frame(&preview_scene).ok()
        });
        assert_eq!(preview.scene_id, preview_scene);
        assert_eq!(programme.scene_id, programme_scene);
        assert_eq!(editor.scene_id, preview_scene);
        assert!(preview.rgba().is_some());
        assert!(programme.rgba().is_some());
        assert!(editor.rgba().is_some());
        assert!(worker.revision() > 0);
        assert!(worker.snapshot().stats.cycles > 0);
        // Non-live mirror renders never inject Programme output frames.
        assert!(worker.take_live_frames().is_empty());
        assert_eq!(core.last_frame_sequence(), 0);
    }

    #[test]
    fn output_windows_receive_configured_resolution_feed_frames() {
        let mut core = BroadcastCore::new();
        let mut settings = core.output_settings().clone();
        settings.resolution = "640x360".to_owned();
        core.set_output_settings(settings, 10).expect("valid settings");
        let worker = RenderWorker::spawn();
        // Without output windows the full-resolution feed remains empty.
        worker.submit(WorkerInput {
            state: Arc::new(core.render_state_snapshot()),
            editor: None,
            live: false,
            outputs: false,
        });
        let preview = wait_for(Duration::from_secs(15), || worker.preview_frame().ok());
        let (preview_w, preview_h, _) = preview.rgba().expect("preview pixels");
        assert_eq!((preview_w, preview_h), (MONITOR_W, MONITOR_H));
        assert!(worker.feed_programme_frame().is_err());

        // Opening a native output window requests full output-resolution frames.
        worker.submit(WorkerInput {
            state: Arc::new(core.render_state_snapshot()),
            editor: None,
            live: false,
            outputs: true,
        });
        let feed = wait_for(Duration::from_secs(15), || worker.feed_programme_frame().ok());
        let preview_feed = wait_for(Duration::from_secs(15), || worker.feed_preview_frame().ok());
        let (feed_w, feed_h, _) = feed.rgba().expect("programme feed pixels");
        let (feed_preview_w, feed_preview_h, _) =
            preview_feed.rgba().expect("preview feed pixels");
        assert_eq!((feed_w, feed_h), (640, 360));
        assert_eq!((feed_preview_w, feed_preview_h), (640, 360));
    }
}
