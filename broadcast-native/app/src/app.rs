//! Operator application state and actions.
//!
//! The GPUI layer is a thin, immediate-mode view over [`BroadcastCore`]: every
//! action calls a core method, updates the operator notice and notifies the
//! context. All behaviours (scene edits, Preview/Programme routing, transitions,
//! audio, outputs, recording, session state) live in `broadcast-core` and are
//! unit tested there.

use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use app_commands::{AppCommand, ContentAction};
use broadcast_core::audio::AudioSourceSetting;
use broadcast_core::studio::{ProgrammeSource, StudioOutputState, StudioSurface};
use broadcast_core::BroadcastCore;
use broadcast_core::broadcast_engine::BroadcastSessionPhase;
use broadcast_core::compositor::ComposedFrame;
use broadcast_core::config::{
    ConfigError, Destination, DestinationOverrides, DestinationPlatform, EncoderKind,
    EncoderPreset, OutputSettings, RecordingFormat, RecordingQuality, StreamProtocol,
};
use broadcast_core::library::SceneLibrary;
use broadcast_core::scene::model::{
    ElementKind, MAX_TRANSITION_MS, MIN_TRANSITION_MS, SceneElement, SceneFrame, TransitionKind,
    TransitionSettings, create_audio_input_element, create_browser_element, create_camera_element,
    create_capture_element, create_image_element, create_media_element, create_ndi_element,
    create_presentation_element, create_scene_source_element, create_shape_element,
    create_text_element, create_video_device_element, now_millis,
};
use gpui::{
    AnyElement, AnyWindowHandle, ClipboardItem, Context, FocusHandle, KeyDownEvent, Render,
    RenderImage, Task, Window, div, prelude::*, px, rgb, rgba,
};
use serde::{Deserialize, Serialize};

use crate::render_worker::{EditorViewRequest, RenderWorker, RenderWorkerSnapshot, WorkerInput};
use crate::services::CoreServices;
use crate::ui::components::{self, BtnKind, Tone};
use crate::ui::shell::{self, LibraryTab, SlideViewMode};
use crate::ui::{self, theme as t};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Screen {
    Broadcast,
    Editor,
    Outputs,
    Network,
    Diagnostics,
}

impl Screen {
    pub const ALL: [Screen; 5] = [
        Screen::Broadcast,
        Screen::Editor,
        Screen::Outputs,
        Screen::Network,
        Screen::Diagnostics,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Screen::Broadcast => "Broadcast",
            Screen::Editor => "Scene editor",
            Screen::Outputs => "Outputs",
            Screen::Network => "Network",
            Screen::Diagnostics => "Diagnostics",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MediaLibraryMode {
    Backgrounds,
    Foreground,
}

impl MediaLibraryMode {
    pub const fn label(self) -> &'static str {
        match self {
            Self::Backgrounds => "Backgrounds",
            Self::Foreground => "Media",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MediaCategoryFilter {
    All,
    Videos,
    Images,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BackgroundTargetScope {
    Global,
    Item,
    Slide,
}

impl BackgroundTargetScope {
    pub const ALL: [Self; 3] = [Self::Global, Self::Item, Self::Slide];

    pub const fn label(self) -> &'static str {
        match self {
            Self::Global => "Every slide",
            Self::Item => "This item",
            Self::Slide => "Selected slide",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum MediaEndBehavior {
    #[default]
    Clear,
    Hold,
    Loop,
    Logo,
}

impl MediaEndBehavior {
    pub const ALL: [Self; 4] = [Self::Clear, Self::Hold, Self::Loop, Self::Logo];

    pub const fn label(self) -> &'static str {
        match self {
            Self::Clear => "Stop and clear",
            Self::Hold => "Hold the last frame",
            Self::Loop => "Loop continuously",
            Self::Logo => "Go to the logo",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NoticeTone {
    Success,
    Warning,
    Error,
}

#[derive(Clone, Debug)]
pub struct Notice {
    pub tone: NoticeTone,
    pub text: String,
}

impl Notice {
    pub fn error(text: impl Into<String>) -> Self {
        Self {
            tone: NoticeTone::Error,
            text: text.into(),
        }
    }

    pub fn warning(text: impl Into<String>) -> Self {
        Self {
            tone: NoticeTone::Warning,
            text: text.into(),
        }
    }

    pub fn ok(text: impl Into<String>) -> Self {
        Self {
            tone: NoticeTone::Success,
            text: text.into(),
        }
    }
}

/// Callback invoked while the operator types into an inline form input.
pub type FieldChange = Rc<dyn Fn(&mut BroadcastApp, &str)>;
/// Callback invoked when Enter/blur commits an inline form input.
pub type FieldCommit = Rc<dyn Fn(&mut BroadcastApp, &str, u64) -> Result<(), String>>;

/// Active inline form input. The control itself becomes editable in place;
/// there is no separate top edit bar. Cursor movement, selection, clipboard
/// paste/copy/cut and Enter/Escape commit/cancel are handled here so every
/// shadcn-style input behaves like a real text field.
pub struct InlineEdit {
    pub id: String,
    pub original: String,
    pub value: String,
    /// Byte boundary into `value`; always a valid UTF-8 char boundary.
    pub cursor: usize,
    /// Optional selection anchor (byte boundary); selection is anchor..cursor.
    pub anchor: Option<usize>,
    pub multiline: bool,
    pub on_change: Option<FieldChange>,
    pub commit: FieldCommit,
    /// Measured inner width of the active input, used for horizontal scrolling.
    pub view_width: f32,
    /// Scroll handle for multi-line inputs so long text can reach the cursor.
    pub scroll_handle: gpui::ScrollHandle,
    /// Last cursor line scrolled into view in a multi-line editor.
    pub last_scroll_line: usize,
}

/// Open native colour-picker popover anchored to its trigger.
#[derive(Clone, Debug)]
pub struct ColorPickerState {
    pub id: String,
    pub hue: f32,
    pub x: f32,
    pub y: f32,
    pub width: f32,
}

/// Editable draft of [`OutputSettings`]. Choices apply immediately to the
/// draft; numeric/free-form fields parse on commit; `Apply settings` validates
/// through `BroadcastCore::set_output_settings` so the canonical config
/// validator remains authoritative.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OutputDraft {
    pub resolution: String,
    pub fps: String,
    pub bitrate_kbps: String,
    pub audio_bitrate_kbps: String,
    pub audio_sample_rate: String,
    pub audio_channels: u16,
    pub keyframe_interval_sec: String,
    pub encoder: EncoderKind,
    pub preset: EncoderPreset,
    pub protocol: StreamProtocol,
    pub recording_format: RecordingFormat,
    pub recording_quality: RecordingQuality,
    pub recording_dir: String,
    pub recording_filename: String,
    pub adaptive_bitrate: bool,
}

impl OutputDraft {
    pub fn from_settings(settings: &OutputSettings) -> Self {
        Self {
            resolution: settings.resolution.clone(),
            fps: settings.fps.to_string(),
            bitrate_kbps: settings.bitrate_kbps.to_string(),
            audio_bitrate_kbps: settings.audio_bitrate_kbps.to_string(),
            audio_sample_rate: settings.audio_sample_rate.to_string(),
            audio_channels: settings.audio_channels,
            keyframe_interval_sec: settings.keyframe_interval_sec.to_string(),
            encoder: settings.encoder,
            preset: settings.preset,
            protocol: settings.protocol,
            recording_format: settings.recording_format,
            recording_quality: settings.recording_quality,
            recording_dir: settings.recording_dir.clone(),
            recording_filename: settings.recording_filename.clone(),
            adaptive_bitrate: settings.adaptive_bitrate,
        }
    }

    pub fn build(&self) -> Result<OutputSettings, ConfigError> {
        let fps = parse_draft_u32(&self.fps, "fps", "frame rate")?;
        let bitrate_kbps = parse_draft_u32(&self.bitrate_kbps, "bitrate", "bitrate")?;
        let audio_bitrate_kbps =
            parse_draft_u32(&self.audio_bitrate_kbps, "audio_bitrate", "audio bitrate")?;
        let audio_sample_rate = parse_draft_u32(
            &self.audio_sample_rate,
            "audio_sample_rate",
            "audio sample rate",
        )?;
        let keyframe_interval_sec = parse_draft_u32(
            &self.keyframe_interval_sec,
            "keyframe_interval",
            "keyframe interval",
        )?;
        Ok(OutputSettings {
            resolution: self.resolution.trim().to_string(),
            fps,
            bitrate_kbps,
            audio_bitrate_kbps,
            audio_sample_rate,
            audio_channels: self.audio_channels,
            encoder: self.encoder,
            preset: self.preset,
            keyframe_interval_sec,
            protocol: self.protocol,
            recording_format: self.recording_format,
            recording_quality: self.recording_quality,
            recording_dir: self.recording_dir.trim().to_string(),
            recording_filename: self.recording_filename.trim().to_string(),
            adaptive_bitrate: self.adaptive_bitrate,
        })
    }
}

fn parse_draft_u32(value: &str, field: &'static str, label: &str) -> Result<u32, ConfigError> {
    let trimmed = value.trim();
    trimmed.parse::<u32>().map_err(|_| {
        ConfigError::new(
            field,
            format!("Invalid {label} \"{trimmed}\". Enter a whole number."),
        )
    })
}

/// Editable draft for a new or existing destination. Stream keys stay masked
/// everywhere except inside the inline edit buffer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DestinationDraft {
    /// `Some` when editing an existing destination, `None` when adding one.
    pub id: Option<String>,
    pub name: String,
    pub platform: DestinationPlatform,
    pub protocol: StreamProtocol,
    pub server_url: String,
    pub stream_key: String,
    pub enabled: bool,
    pub tls_verify: bool,
    pub resolution_override: String,
    pub fps_override: String,
    pub video_bitrate_override: String,
    pub audio_bitrate_override: String,
    pub adaptive_override: Option<bool>,
}

impl DestinationDraft {
    pub fn new_draft() -> Self {
        Self {
            id: None,
            name: String::new(),
            platform: DestinationPlatform::Custom,
            protocol: StreamProtocol::Rtmp,
            server_url: String::new(),
            stream_key: String::new(),
            enabled: true,
            tls_verify: true,
            resolution_override: String::new(),
            fps_override: String::new(),
            video_bitrate_override: String::new(),
            audio_bitrate_override: String::new(),
            adaptive_override: None,
        }
    }

    pub fn from_destination(destination: &Destination) -> Self {
        Self {
            id: Some(destination.id.clone()),
            name: destination.name.clone(),
            platform: destination.platform,
            protocol: destination.protocol,
            server_url: destination.server_url.clone(),
            stream_key: destination.stream_key.clone(),
            enabled: destination.enabled,
            tls_verify: destination.tls_verify,
            resolution_override: destination.overrides.resolution.clone().unwrap_or_default(),
            fps_override: destination
                .overrides
                .fps
                .map(|value| value.to_string())
                .unwrap_or_default(),
            video_bitrate_override: destination
                .overrides
                .video_bitrate_kbps
                .map(|value| value.to_string())
                .unwrap_or_default(),
            audio_bitrate_override: destination
                .overrides
                .audio_bitrate_kbps
                .map(|value| value.to_string())
                .unwrap_or_default(),
            adaptive_override: destination.overrides.adaptive_bitrate,
        }
    }

    pub fn to_destination(&self) -> Result<Destination, String> {
        let parse_optional_u32 = |text: &str, label: &str| -> Result<Option<u32>, String> {
            let trimmed = text.trim();
            if trimmed.is_empty() {
                Ok(None)
            } else {
                trimmed
                    .parse::<u32>()
                    .map(Some)
                    .map_err(|_| format!("{label} must be a whole number or blank."))
            }
        };
        let resolution = self.resolution_override.trim();
        let overrides = DestinationOverrides {
            resolution: (!resolution.is_empty()).then(|| resolution.to_string()),
            fps: parse_optional_u32(&self.fps_override, "FPS override")?,
            video_bitrate_kbps: parse_optional_u32(
                &self.video_bitrate_override,
                "Video bitrate override",
            )?,
            audio_bitrate_kbps: parse_optional_u32(
                &self.audio_bitrate_override,
                "Audio bitrate override",
            )?,
            adaptive_bitrate: self.adaptive_override,
        };
        Ok(Destination {
            id: self.id.clone().unwrap_or_default(),
            name: self.name.trim().to_string(),
            platform: self.platform,
            protocol: self.protocol,
            server_url: self.server_url.trim().to_string(),
            stream_key: self.stream_key.trim().to_string(),
            enabled: self.enabled,
            tls_verify: self.tls_verify,
            overrides,
        })
    }

    pub fn masked_key(&self) -> String {
        Destination::new(
            self.name.clone(),
            self.platform,
            self.protocol,
            self.server_url.clone(),
            self.stream_key.clone(),
        )
        .masked_key()
    }
}

pub fn parse_f32(input: &str, label: &str) -> Result<f32, String> {
    let trimmed = input.trim();
    trimmed
        .parse::<f32>()
        .ok()
        .filter(|value| value.is_finite())
        .ok_or_else(|| format!("Enter a number for {label}."))
}

pub fn parse_u32(input: &str, label: &str) -> Result<u32, String> {
    input
        .trim()
        .parse::<u32>()
        .map_err(|_| format!("Enter a whole number for {label}."))
}

pub fn parse_i64(input: &str, label: &str) -> Result<i64, String> {
    input
        .trim()
        .parse::<i64>()
        .map_err(|_| format!("Enter a whole number for {label}."))
}

/// Maximum on-screen CSP (editor canvas) box. Scene canvases preserve their own
/// aspect ratio inside this box; displayed layers are scaled from scene pixels.
pub const EDITOR_CANVAS_MAX_W: f32 = 640.0;
pub const EDITOR_CANVAS_MAX_H: f32 = 360.0;

/// Fit a scene canvas into the editor display box while preserving aspect.
pub fn fit_editor_canvas(canvas_w: f32, canvas_h: f32) -> (f32, f32) {
    let cw = canvas_w.max(1.0);
    let ch = canvas_h.max(1.0);
    let scale = (EDITOR_CANVAS_MAX_W / cw).min(EDITOR_CANVAS_MAX_H / ch);
    ((cw * scale).max(1.0), (ch * scale).max(1.0))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CanvasDragMode {
    Move,
    Resize,
}

#[derive(Clone, Debug)]
pub struct CanvasDrag {
    pub scene_id: String,
    pub element_id: String,
    pub mode: CanvasDragMode,
    pub start_pointer: (f32, f32),
    pub start_frame: SceneFrame,
    /// Display pixels per scene unit for the editor canvas.
    pub scale: f32,
}

fn studio_surface_from_runtime(
    runtime: &content::PreviewProgram,
    programme: bool,
    metadata: &std::collections::BTreeMap<String, String>,
) -> Option<StudioSurface> {
    let (presentation, slide, theme, slide_index, slide_count, black, cleared, item_background) =
        if programme {
            let state = runtime.program_state();
            (
                runtime.program_presentation(),
                runtime.program_slide(),
                runtime.program_theme(),
                state.slide_index.unwrap_or(0),
                state.slide_count,
                state.black,
                state.cleared,
                runtime.program_item_background(),
            )
        } else {
            let state = runtime.preview_state();
            (
                runtime.preview_presentation(),
                runtime.preview_slide(),
                runtime.preview_theme(),
                state.slide_index.unwrap_or(0),
                state.slide_count,
                false,
                false,
                runtime.preview_item_background(),
            )
        };
    let (church_name, tagline, logo_source) = crate::ui::phase3::read_church_profile(metadata);
    let logo = Some(broadcast_core::studio::StudioLogo {
        name: church_name.clone(),
        tagline: tagline.clone(),
        source: (!logo_source.trim().is_empty()).then_some(logo_source),
    });
    let show_logo = programme && runtime.program_state().logo;
    let (Some(presentation), Some(slide)) = (presentation, slide) else {
        // The Logo standby screen is independent of whether a slide has ever
        // been sent live; keep the Programme surface available for it.
        if show_logo {
            let mut slide = content::PresentationSlide::new("Logo standby");
            slide.id = "slide-logo-standby".to_owned();
            return Some(StudioSurface {
                presentation_id: "logo-standby".to_owned(),
                presentation_title: church_name,
                slide_id: slide.id.clone(),
                slide_name: slide.name.clone(),
                slide_index: 0,
                slide_count: 0,
                slide,
                theme: runtime.program_theme().clone(),
                item_background: None,
                global_background: runtime.global_background().cloned(),
                show_logo: true,
                logo,
                black,
                cleared,
            });
        }
        return None;
    };
    Some(StudioSurface {
        presentation_id: presentation.id.clone(),
        presentation_title: presentation.metadata.title.clone(),
        slide_id: slide.id.clone(),
        slide_name: slide.name.clone(),
        slide_index,
        slide_count,
        slide: slide.clone(),
        theme: theme.clone(),
        item_background: item_background.cloned(),
        global_background: runtime.global_background().cloned(),
        show_logo,
        logo,
        black,
        cleared,
    })
}

const OUTPUT_SETTINGS_METADATA_KEY: &str = "broadcast.output";
const AUDIO_SETTINGS_METADATA_KEY: &str = "audio.settings";
const TRANSITION_SETTINGS_METADATA_KEY: &str = "broadcast.transition";
const NETWORK_SETTINGS_METADATA_KEY: &str = "network.settings";
const NDI_SETTINGS_METADATA_KEY: &str = "media.ndi";
const OUTPUT_DISPLAY_METADATA_KEY: &str = "outputs.display";

#[derive(Clone, Debug, Serialize, Deserialize)]
struct PersistedAudioSettings {
    config: broadcast_core::audio::AudioConfig,
    monitor: broadcast_core::media::AudioMonitorSettings,
}

#[derive(Clone, Debug)]
struct StreamPlan {
    platform: crate::ui::streaming::StreamingPlatform,
    quality: crate::ui::streaming::QualityPreset,
    key: String,
    server_url: String,
    protocol: StreamProtocol,
}

pub struct BroadcastApp {
    pub core: BroadcastCore,
    /// Typed application core bridge for durable content, configuration and
    /// Preview/Programme. `None` only when startup failed; the shell shows the
    /// typed error with a retry action.
    pub services: Option<CoreServices>,
    pub services_error: Option<String>,
    pub screen: Screen,
    /// When set, the legacy scene/broadcast workspace for this screen is shown
    /// over the restored five-region shell. Phase 4/5 consolidate this into the
    /// single authoritative Programme pipeline.
    pub workspace_overlay: Option<Screen>,
    pub library_tab: LibraryTab,
    pub slide_view_mode: SlideViewMode,
    pub more_menu_open: bool,
    pub outputs_menu_open: bool,
    pub settings_open: bool,
    pub settings_tab: crate::ui::settings::SettingsTab,
    pub streaming: crate::ui::streaming::StreamingSetupState,
    pub confirm_end_stream: bool,
    pub output_windows: HashMap<crate::ui::output_window::OutputWindowMode, AnyWindowHandle>,
    /// Preferred zero-based display index for newly opened output windows.
    pub output_display: usize,
    /// Last update-check result shown in Settings and notifications.
    pub update_status: Option<String>,
    pub service_add_open: bool,
    pub service_item_menu: Option<String>,
    pub service_item_menu_position: Option<(f32, f32)>,
    pub service_add_position: Option<(f32, f32)>,
    pub service_options_open: bool,
    pub service_options_position: Option<(f32, f32)>,
    pub service_expanded: HashSet<String>,
    pub service_rename_id: Option<String>,
    pub service_rename_title: String,
    pub last_service_click: Option<(String, u64)>,
    pub scenes_add_menu_open: bool,
    pub scenes_add_menu_position: Option<(f32, f32)>,
    pub scenes_video_menu_open: bool,
    pub scenes_video_menu_position: Option<(f32, f32)>,
    pub scene_cache: HashMap<String, Arc<RenderImage>>,
    pub shell_scenes_open: bool,
    pub shell_backgrounds_open: bool,
    pub auto_advance_seconds: u64,
    pub last_auto_advance_ms: u64,
    pub audience_show_broadcast: bool,
    pub scene_editor_open: bool,
    pub scene_menu_scene_id: Option<String>,
    pub scene_menu_position: Option<(f32, f32)>,
    pub scene_rename_id: Option<String>,
    pub scene_rename_name: String,
    pub editor_snap_enabled: bool,
    /// Last clicked navigator slide and timestamp for double-click take-live.
    pub last_slide_click: Option<(String, u64)>,
    pub last_scene_click: Option<(String, u64)>,
    pub shell_filter: String,
    pub media_library_mode: MediaLibraryMode,
    pub media_category_filter: MediaCategoryFilter,
    pub media_bg_scope: BackgroundTargetScope,
    pub media_transport_minimized: bool,
    pub media_end_behavior: MediaEndBehavior,
    pub media_muted: bool,
    pub media_volume: f32,
    pub media_end_handled_for: Option<String>,
    pub last_media_click: Option<(String, u64)>,
    pub media_cache: HashMap<String, Arc<RenderImage>>,
    pub media_prompt_task: Option<Task<()>>,
    pub shell_show_ticker_targets: bool,
    pub shell_timer_remaining: u32,
    pub shell_timer_running: bool,
    pub shell_timer_last_ms: u64,
    pub shell_timer_count_up: bool,
    pub shell_timer_options_open: bool,
    pub render_fonts: render::FontBook,
    pub slide_cache: HashMap<String, Arc<RenderImage>>,
    pub phase3: crate::ui::phase3::Phase3State,
    /// Scene shown in the Scene editor (independent from Preview/Programme).
    pub editor_scene_id: Option<String>,
    pub selected_element_id: Option<String>,
    pub canvas_drag: Option<CanvasDrag>,
    pub edit: Option<InlineEdit>,
    pub edit_focus: FocusHandle,
    pub edit_dragging: bool,
    /// Active pointer drag on a slider, with its last emitted value.
    pub slider_drag: Option<(String, f32)>,
    pub color_picker: Option<ColorPickerState>,
    pub notice: Option<Notice>,
    pub output_draft: OutputDraft,
    pub output_error: Option<ConfigError>,
    pub destination_draft: Option<DestinationDraft>,
    pub destination_error: Option<ConfigError>,
    render_worker: RenderWorker,
    last_worker_revision: u64,
    last_broadcast_revision: u64,
    media_tick_counter: u32,
    /// Currently open custom Select (by control id); only one menu at a time.
    pub open_select: Option<String>,
    /// Window-space anchor `(x, y, width)` of the open Select trigger.
    pub open_select_anchor: Option<(f32, f32, f32)>,
    pub new_scene_open: bool,
    pub new_scene_name: String,
    pub network_show_links: bool,
    pub output_feed: crate::output_feed::SharedOutputFeed,
    pub bible_file_prompt_task: Option<gpui::Task<()>>,
    pub font_prompt_task: Option<gpui::Task<()>>,
    _quit_subscription: gpui::Subscription,
    _tick_task: Task<()>,
}

impl BroadcastApp {
    pub fn new(cx: &mut Context<Self>) -> Self {
        let (services, services_error) = match CoreServices::bootstrap() {
            Ok(services) => {
                crate::ui::theme::set_light(services.is_light_theme());
                (Some(services), None)
            }
            Err(error) => (None, Some(error)),
        };
        let mut core = BroadcastCore::new();
        if let Some(services) = services.as_ref() {
            let config_path = std::path::PathBuf::from(&services.snapshot().config.path);
            if let Some(directory) = config_path.parent() {
                let vault = directory.join("network-tokens.json");
                if let Err(error) = core.set_network_token_vault_path(Some(vault)) {
                    eprintln!("Could not initialize network credential vault: {error}");
                }
            }
        }
        core.start_media_engine(now_millis());
        let output_draft = OutputDraft::from_settings(core.output_settings());
        let preview = core.library().preview_scene_id.clone();
        let render_worker = RenderWorker::spawn();
        // Advance timed transitions, publish worker-rendered live Programme
        // frames to the authoritative bounded queue, hand the latest render
        // state to the background worker and repaint when its pixels change.
        let tick_task = cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(33))
                    .await;
                let updated = this.update(cx, |app, cx| {
                    let editor_scene = if app.screen == Screen::Editor || app.scene_editor_open {
                        app.editor_scene_id.clone()
                    } else {
                        None
                    };
                    app.core.set_media_editor_scene(editor_scene);
                    let now = app.now();
                    let mut dirty = app.poll_core();
                    app.sync_output_feed();
                    if app.tick_shell_timer(now) {
                        dirty = true;
                    }
                    if app.tick_auto_advance(now) {
                        dirty = true;
                    }
                    if crate::ui::bible::tick_bible_ui(&mut app.phase3, now) {
                        dirty = true;
                    }
                    if app.phase3.tick_motion_preview(now) {
                        dirty = true;
                    }
                    if app.core.tick(now) {
                        dirty = true;
                    }
                    if app.tick_media_transport(now) {
                        dirty = true;
                    }
                    for frame in app.render_worker.take_live_frames() {
                        if app.core.publish_rendered_programme_frame(frame, now) {
                            dirty = true;
                        }
                    }
                    app.submit_render_state();
                    let worker_revision = app.render_worker.revision();
                    if worker_revision != app.last_worker_revision {
                        app.last_worker_revision = worker_revision;
                        dirty = true;
                    }
                    let transitioning = app.core.active_transition().is_some()
                        || app.core.preview_transition_active().is_some();
                    app.media_tick_counter = app.media_tick_counter.wrapping_add(1);
                    let media_ui_refresh = app.core.media_engine_started()
                        && app.media_tick_counter % 3 == 0
                        && matches!(
                            app.screen,
                            Screen::Broadcast
                                | Screen::Editor
                                | Screen::Network
                                | Screen::Diagnostics
                        );
                    let broadcast = app.core.broadcast_snapshot();
                    if broadcast.revision != app.last_broadcast_revision {
                        app.last_broadcast_revision = broadcast.revision;
                        dirty = true;
                    }
                    let broadcast_active = matches!(
                        broadcast.phase,
                        BroadcastSessionPhase::Starting
                            | BroadcastSessionPhase::Active
                            | BroadcastSessionPhase::Stopping
                    ) || broadcast.recording_active();
                    let broadcast_ui_refresh = broadcast_active && app.media_tick_counter % 3 == 0;
                    let network_ui_refresh =
                        app.screen == Screen::Network && app.media_tick_counter % 3 == 0;
                    if transitioning
                        || media_ui_refresh
                        || broadcast_ui_refresh
                        || network_ui_refresh
                        || app.screen == Screen::Diagnostics
                    {
                        dirty = true;
                    }
                    if dirty {
                        cx.notify();
                    }
                });
                if updated.is_err() {
                    break;
                }
            }
        });
        let quit_subscription = cx.on_app_quit(|this, _cx| {
            this.shutdown_core();
            async {}
        });
        let streaming = services
            .as_ref()
            .map(|services| {
                crate::ui::streaming::StreamingSetupState::from_metadata(
                    &services.snapshot().metadata,
                )
            })
            .unwrap_or_default();
        let mut render_fonts = render::FontBook::new();
        let mut gpui_fonts: Vec<std::borrow::Cow<'static, [u8]>> = Vec::new();
        if let Some(services) = services.as_ref()
            && let Some(raw) = services.snapshot().metadata.get("legacy.font_index")
            && let Ok(entries) = serde_json::from_str::<Vec<serde_json::Value>>(raw)
        {
            for entry in entries {
                if let Some(path) = entry.get("native_path").and_then(serde_json::Value::as_str) {
                    let path = std::path::Path::new(path);
                    if render_fonts.add_font_file(path).is_ok()
                        && let Ok(bytes) = std::fs::read(path)
                    {
                        gpui_fonts.push(std::borrow::Cow::Owned(bytes));
                    }
                }
            }
        }
        if !gpui_fonts.is_empty() {
            let _ = cx.text_system().add_fonts(gpui_fonts);
        }
        let mut app = Self {
            core,
            services,
            services_error,
            screen: Screen::Broadcast,
            workspace_overlay: None,
            library_tab: LibraryTab::Songs,
            slide_view_mode: SlideViewMode::Grid,
            more_menu_open: false,
            outputs_menu_open: false,
            settings_open: false,
            settings_tab: crate::ui::settings::SettingsTab::default(),
            streaming,
            confirm_end_stream: false,
            output_windows: HashMap::new(),
            output_display: 0,
            update_status: None,
            service_add_open: false,
            service_item_menu: None,
            service_item_menu_position: None,
            service_add_position: None,
            service_options_open: false,
            service_options_position: None,
            service_expanded: HashSet::new(),
            service_rename_id: None,
            service_rename_title: String::new(),
            last_service_click: None,
            scenes_add_menu_open: false,
            scenes_add_menu_position: None,
            scenes_video_menu_open: false,
            scenes_video_menu_position: None,
            scene_cache: HashMap::new(),
            shell_scenes_open: false,
            shell_backgrounds_open: false,
            auto_advance_seconds: 0,
            last_auto_advance_ms: 0,
            audience_show_broadcast: false,
            scene_editor_open: false,
            scene_menu_scene_id: None,
            scene_menu_position: None,
            scene_rename_id: None,
            scene_rename_name: String::new(),
            editor_snap_enabled: true,
            last_slide_click: None,
            last_scene_click: None,
            shell_filter: String::new(),
            media_library_mode: MediaLibraryMode::Backgrounds,
            media_category_filter: MediaCategoryFilter::All,
            media_bg_scope: BackgroundTargetScope::Global,
            media_transport_minimized: false,
            media_end_behavior: MediaEndBehavior::Clear,
            media_muted: false,
            media_volume: 1.0,
            media_end_handled_for: None,
            last_media_click: None,
            media_cache: HashMap::new(),
            media_prompt_task: None,
            shell_show_ticker_targets: false,
            shell_timer_remaining: 0,
            shell_timer_running: false,
            shell_timer_last_ms: 0,
            shell_timer_count_up: false,
            shell_timer_options_open: false,
            render_fonts,
            slide_cache: HashMap::new(),
            phase3: crate::ui::phase3::Phase3State::default(),
            editor_scene_id: Some(preview),
            selected_element_id: None,
            canvas_drag: None,
            edit: None,
            edit_focus: cx.focus_handle(),
            edit_dragging: false,
            slider_drag: None,
            color_picker: None,
            notice: None,
            output_draft,
            output_error: None,
            destination_draft: None,
            destination_error: None,
            render_worker,
            last_worker_revision: 0,
            last_broadcast_revision: 0,
            media_tick_counter: 0,
            open_select: None,
            open_select_anchor: None,
            new_scene_open: false,
            new_scene_name: String::new(),
            network_show_links: false,
            output_feed: crate::output_feed::SharedOutputFeed::new(),
            bible_file_prompt_task: None,
            font_prompt_task: None,
            _quit_subscription: quit_subscription,
            _tick_task: tick_task,
        };
        if let Some(services) = app.services.as_ref() {
            let metadata = services.snapshot().metadata.clone();
            crate::ui::bible::load_bible_preferences(&mut app.phase3, &metadata);
        }
        app.core.set_programme_source(ProgrammeSource::Studio);
        app.restore_persisted_broadcast_settings();
        app.submit_render_state();
        app
    }

    /// Restore non-secret audio, monitor and output settings saved by previous
    /// operator sessions through durable metadata. Stream keys are never
    /// persisted and must be entered for each live session.
    pub fn restore_persisted_broadcast_settings(&mut self) {
        let metadata = self.metadata_snapshot();
        let now = self.now();
        self.audience_show_broadcast = metadata
            .get("audience.show_broadcast")
            .is_some_and(|value| value == "true");
        if let Some(raw) = metadata.get(OUTPUT_SETTINGS_METADATA_KEY)
            && let Ok(settings) = serde_json::from_str::<OutputSettings>(raw)
            && self.core.set_output_settings(settings, now).is_ok()
        {
            self.output_draft = OutputDraft::from_settings(self.core.output_settings());
        }
        if let Some(raw) = metadata.get(AUDIO_SETTINGS_METADATA_KEY)
            && let Ok(saved) = serde_json::from_str::<PersistedAudioSettings>(raw)
        {
            self.core.set_audio_config(saved.config, now);
            self.core
                .set_audio_monitor_enabled(saved.monitor.enabled, now);
            self.core
                .select_audio_monitor_device(&saved.monitor.device_id, now);
            self.core
                .set_audio_monitor_volume(saved.monitor.volume, now);
        }
        if let Some(raw) = metadata.get(TRANSITION_SETTINGS_METADATA_KEY)
            && let Ok(transition) = serde_json::from_str::<TransitionSettings>(raw)
        {
            self.core.set_transition_settings(transition, now);
        }
        if let Some(raw) = metadata.get(NETWORK_SETTINGS_METADATA_KEY)
            && let Ok(config) =
                serde_json::from_str::<broadcast_core::network::NetworkConfig>(raw)
        {
            let _ = self.core.set_network_config(config);
        }
        if let Some(raw) = metadata.get(NDI_SETTINGS_METADATA_KEY)
            && let Ok(config) =
                serde_json::from_str::<broadcast_core::media::NdiReceiveConfig>(raw)
        {
            self.core.set_ndi_receive_config(config, now);
        }
        if let Some(raw) = metadata.get(OUTPUT_DISPLAY_METADATA_KEY)
            && let Ok(index) = raw.parse::<usize>()
        {
            self.output_display = index;
        }
    }

    pub fn persist_audio_settings(&mut self) {
        let saved = PersistedAudioSettings {
            config: self.core.audio_config().clone(),
            monitor: self.core.audio_monitor_settings().clone(),
        };
        if let Ok(value) = serde_json::to_string(&saved) {
            self.dispatch_command(AppCommand::SetMetadata {
                key: AUDIO_SETTINGS_METADATA_KEY.to_owned(),
                value,
            });
        }
    }

    pub fn persist_output_settings(&mut self) {
        if let Ok(value) = serde_json::to_string(self.core.output_settings()) {
            self.dispatch_command(AppCommand::SetMetadata {
                key: OUTPUT_SETTINGS_METADATA_KEY.to_owned(),
                value,
            });
        }
    }

    pub fn persist_network_settings(&mut self) {
        if let Ok(value) = serde_json::to_string(&self.core.network_config()) {
            self.dispatch_command(AppCommand::SetMetadata {
                key: NETWORK_SETTINGS_METADATA_KEY.to_owned(),
                value,
            });
        }
    }

    pub fn persist_ndi_settings(&mut self) {
        if let Ok(value) = serde_json::to_string(self.core.ndi_receive_config()) {
            self.dispatch_command(AppCommand::SetMetadata {
                key: NDI_SETTINGS_METADATA_KEY.to_owned(),
                value,
            });
        }
    }

    pub fn set_output_display(&mut self, index: usize) {
        self.output_display = index;
        self.dispatch_command(AppCommand::SetMetadata {
            key: OUTPUT_DISPLAY_METADATA_KEY.to_owned(),
            value: index.to_string(),
        });
    }

    /// Check the local update manifest (never downloads/executes automatically).
    pub fn check_for_updates(&mut self) {
        let config_path = self
            .services
            .as_ref()
            .map(|services| std::path::PathBuf::from(&services.snapshot().config.path))
            .unwrap_or_else(|| std::path::PathBuf::from("config.toml"));
        let manifest = crate::update::default_manifest_path(&config_path);
        match crate::update::check_from_path(&manifest, env!("CARGO_PKG_VERSION")) {
            Ok(check) => {
                let summary = check.summary();
                self.update_status = Some(summary.clone());
                if matches!(check, crate::update::UpdateCheck::Available { .. }) {
                    self.set_ok(summary);
                } else {
                    self.set_ok(summary);
                }
            }
            Err(error) => {
                self.update_status = Some(error.clone());
                self.set_error(error);
            }
        }
    }

    pub fn persist_stream_setup(&mut self) {
        let value = self.streaming.persist_json();
        self.dispatch_command(AppCommand::SetMetadata {
            key: crate::ui::streaming::STREAM_SETUP_KEY.to_owned(),
            value,
        });
    }

    pub fn open_streaming_setup(&mut self) {
        self.outputs_menu_open = false;
        self.more_menu_open = false;
        self.settings_open = false;
        self.open_select = None;
        self.edit = None;
        self.streaming.open = true;
        if self.streaming.log.is_empty() {
            self.streaming
                .push_log("Native Rust FFmpeg Broadcast Engine ready.");
        }
    }

    fn selected_platform_stream_plan(&self) -> Result<StreamPlan, String> {
        let state = &self.streaming;
        let platform = state.platform;
        let quality = state.current_quality();
        let key = state.current_key().trim().to_owned();
        if key.is_empty() {
            return Err("Please enter a stream key first.".to_owned());
        }
        let custom = state.current_custom_rtmp().trim().to_owned();
        let base = if custom.is_empty() {
            platform.rtmp_base().to_owned()
        } else {
            custom.trim_end_matches('/').to_owned()
        };
        if !(base.starts_with("rtmp://")
            || base.starts_with("rtmps://")
            || base.starts_with("srt://"))
        {
            return Err("Server URL must start with rtmp://, rtmps:// or srt://.".to_owned());
        }
        if base.contains('@') || base.chars().any(char::is_whitespace) {
            return Err("Server URL cannot contain credentials or spaces.".to_owned());
        }
        let protocol = if base.starts_with("rtmps://") {
            StreamProtocol::Rtmps
        } else if base.starts_with("srt://") {
            StreamProtocol::Srt
        } else {
            StreamProtocol::Rtmp
        };
        Ok(StreamPlan {
            platform,
            quality,
            key,
            server_url: base,
            protocol,
        })
    }

    /// Apply the selected Broadcast & Streaming Setup platform to the
    /// authoritative output/destination configuration and start streaming.
    pub fn streaming_go_live(&mut self) {
        let plan = match self.selected_platform_stream_plan() {
            Ok(plan) => plan,
            Err(error) => {
                self.streaming.push_log(format!("❌ {error}"));
                self.streaming.connection_result = Some((false, error));
                self.persist_stream_setup();
                return;
            }
        };
        let now = self.now();
        if self.core.broadcast_snapshot().streaming_active() {
            let active_platform = self
                .core
                .outputs()
                .destination(self.core.outputs().selected_destination_id())
                .map(|destination| destination.platform);
            if active_platform != Some(plan.platform.destination_platform()) {
                self.streaming
                    .push_log("⚠ Stop the active stream before switching platforms.");
            }
            return;
        }
        let mut settings = self.core.output_settings().clone();
        settings.resolution = plan.quality.resolution.to_owned();
        settings.fps = plan.quality.fps;
        settings.bitrate_kbps = plan.quality.bitrate_kbps;
        settings.protocol = plan.protocol;
        if let Err(error) = self.core.set_output_settings(settings, now) {
            self.streaming.push_log(format!("❌ {error}"));
            self.streaming.connection_result = Some((false, error.to_string()));
            return;
        }
        self.output_draft = OutputDraft::from_settings(self.core.output_settings());
        // Only the platform selected in this dialog streams, matching the
        // Electron destination tabs; multi-destination fan-out remains
        // available by enabling destinations explicitly in Outputs.
        let existing = self.core.outputs().destinations().to_vec();
        let mut target_id: Option<String> = None;
        for mut destination in existing {
            if destination.platform == plan.platform.destination_platform() && target_id.is_none()
            {
                destination.name = plan.platform.name().to_owned();
                destination.protocol = plan.protocol;
                destination.server_url = plan.server_url.clone();
                destination.stream_key = plan.key.clone();
                destination.enabled = true;
                destination.tls_verify = true;
                destination.overrides = DestinationOverrides::default();
                let id = destination.id.clone();
                if let Err(error) = self.core.update_destination(destination, now) {
                    self.streaming.push_log(format!("❌ {error}"));
                    self.streaming.connection_result = Some((false, error.to_string()));
                    return;
                }
                target_id = Some(id);
            } else if destination.enabled {
                destination.enabled = false;
                let _ = self.core.update_destination(destination, now);
            }
        }
        let destination_id = match target_id {
            Some(id) => id,
            None => {
                let mut destination = Destination::new(
                    plan.platform.name().to_owned(),
                    plan.platform.destination_platform(),
                    plan.protocol,
                    plan.server_url.clone(),
                    plan.key.clone(),
                );
                destination.enabled = true;
                match self.core.add_destination(destination, now) {
                    Ok(id) => id,
                    Err(error) => {
                        self.streaming.push_log(format!("❌ {error}"));
                        self.streaming.connection_result = Some((false, error.to_string()));
                        return;
                    }
                }
            }
        };
        if let Err(error) = self.core.select_destination(&destination_id, now) {
            self.streaming.push_log(format!("❌ {error}"));
            self.streaming.connection_result = Some((false, error.to_string()));
            return;
        }
        match self.core.start_broadcast_streaming(now) {
            Ok(()) => {
                self.streaming.push_log(format!(
                    "✅ Streaming LIVE to {} ({} @ {}fps, {} kbps)",
                    plan.platform.name(),
                    plan.quality.resolution,
                    plan.quality.fps,
                    plan.quality.bitrate_kbps
                ));
                self.streaming.push_log(format!(
                    "▶ Starting native Rust FFmpeg stream to {}...",
                    plan.platform.name()
                ));
                self.streaming.connection_result = None;
                self.submit_render_state();
            }
            Err(error) => {
                self.streaming.push_log(format!("❌ Failed to start stream: {error}"));
                self.streaming.connection_result = Some((false, error.to_string()));
            }
        }
        self.persist_output_settings();
        self.persist_stream_setup();
    }

    pub fn streaming_stop(&mut self) {
        let now = self.now();
        match self.core.stop_broadcast_streaming(now) {
            Ok(()) => {
                self.streaming.push_log("⏹ Broadcast stream stopped.");
                self.set_ok("Streaming stop requested.");
            }
            Err(error) => {
                self.streaming.push_log(format!("❌ {error}"));
            }
        }
    }

    pub fn streaming_toggle_recording(&mut self) {
        let now = self.now();
        let active = self.core.broadcast_snapshot().recording_active();
        if active {
            match self.core.stop_broadcast_recording(now) {
                Ok(()) => self.streaming.push_log("⏹ Local recording stop requested."),
                Err(error) => self.streaming.push_log(format!("❌ {error}")),
            }
        } else {
            match self.core.start_broadcast_recording(now) {
                Ok(()) => {
                    let path = self
                        .core
                        .broadcast_snapshot()
                        .recording
                        .path
                        .unwrap_or_else(|| "recording".to_owned());
                    self.streaming
                        .push_log(format!("⏺ Recording locally to {path}"));
                    self.submit_render_state();
                }
                Err(error) => self.streaming.push_log(format!("❌ Recording failed: {error}")),
            }
        }
    }

    pub fn streaming_test_connection(&mut self) {
        let endpoint = self.streaming.endpoint(true);
        let redacted = self.streaming.endpoint(false);
        self.streaming
            .push_log(format!("🧪 Testing {redacted}"));
        match crate::ui::streaming::test_endpoint_reachable(&endpoint) {
            Ok(message) => {
                self.streaming.push_log(format!("✅ Test succeeded: {message}"));
                self.streaming.connection_result = Some((true, message));
            }
            Err(error) => {
                self.streaming
                    .push_log(format!("❌ Test failed: {error}"));
                self.streaming.connection_result = Some((false, error));
            }
        }
    }

    /// Toggle a native GPUI secondary output window. Opening reuses the shared
    /// zero-copy raw Programme/Preview feed; toggling an open window closes it
    /// like the Electron Outputs checkbox menu.
    pub fn toggle_output_window(
        &mut self,
        mode: crate::ui::output_window::OutputWindowMode,
        cx: &mut Context<Self>,
    ) {
        self.outputs_menu_open = false;
        if let Some(handle) = self.output_windows.remove(&mode) {
            let closed = handle
                .update(cx, |_, window, _| window.remove_window())
                .is_ok();
            if closed {
                self.set_ok(format!("{} closed.", mode.menu_label()));
            } else {
                self.open_output_window(mode, cx);
            }
            return;
        }
        self.open_output_window(mode, cx);
    }

    pub fn output_window_open(&self, mode: crate::ui::output_window::OutputWindowMode) -> bool {
        self.output_windows.contains_key(&mode)
    }

    /// Open a native GPUI secondary output window.
    pub fn open_output_window(
        &mut self,
        mode: crate::ui::output_window::OutputWindowMode,
        cx: &mut Context<Self>,
    ) {
        let (width, height) = mode.size();
        let displays = cx.displays();
        let selected_display = if displays.is_empty() {
            None
        } else {
            Some(
                displays
                    .get(self.output_display.min(displays.len() - 1))
                    .expect("display index clamped")
                    .clone(),
            )
        };
        // If a previously selected display disappeared (hot-unplug), fall
        // back to the primary/available display and remember the clamped index.
        let target_index = selected_display
            .as_ref()
            .map(|display| {
                displays
                    .iter()
                    .position(|candidate| candidate.id() == display.id())
                    .unwrap_or(0)
            })
            .unwrap_or(0);
        if self.output_display != target_index {
            self.set_output_display(target_index);
        }
        let bounds = if let Some(display) = &selected_display {
            let area = display.visible_bounds();
            let x = area.origin.x.as_f32()
                + (area.size.width.as_f32() - width).max(0.0) / 2.0;
            let y = area.origin.y.as_f32()
                + (area.size.height.as_f32() - height).max(0.0) / 2.0;
            gpui::Bounds::new(
                gpui::point(px(x), px(y)),
                gpui::size(px(width), px(height)),
            )
        } else {
            gpui::Bounds::centered(None, gpui::size(px(width), px(height)), cx)
        };
        let feed = self.output_feed.clone();
        let options = gpui::WindowOptions {
            window_bounds: Some(gpui::WindowBounds::Windowed(bounds)),
            display_id: selected_display.as_ref().map(|display| display.id()),
            titlebar: Some(gpui::TitlebarOptions {
                title: Some(mode.title().into()),
                ..Default::default()
            }),
            app_id: Some(mode.app_id().to_owned()),
            ..Default::default()
        };
        let task = cx.open_window(options, move |_, cx| {
            cx.new(|cx| crate::ui::output_window::OutputWindow::new(mode, feed, cx))
        });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            match result {
                Ok(handle) => {
                    let any: AnyWindowHandle = handle.into();
                    let _ = this.update(cx, |app, cx| {
                        app.output_windows.insert(mode, any);
                        app.submit_render_state();
                        cx.notify();
                    });
                }
                Err(error) => {
                    eprintln!("could not open {}: {error}", mode.title());
                }
            }
        })
        .detach();
        self.set_ok(format!("Opened {}.", mode.title()));
    }

    /// Publish the latest Preview/Programme frames to secondary output
    /// windows using the shared zero-copy raw RGBA feed.
    pub fn sync_output_feed(&mut self) {
        let stage_message = self
            .services
            .as_ref()
            .and_then(|services| services.snapshot().metadata.get(crate::ui::phase3::STAGE_MESSAGE_KEY).cloned());
        self.output_feed.set_stage_message(stage_message);
        self.output_feed
            .set_stage_state(self.core.network_snapshot().stage);
        let source = self.core.programme_source();
        let runtime = self
            .services
            .as_ref()
            .map(|services| services.snapshot().content.runtime.clone());
        let (preview_title, preview_subtitle, programme_title, programme_subtitle, black, cleared) =
            match source {
                ProgrammeSource::Studio => {
                    if let Some(runtime) = runtime.as_ref() {
                        let preview_presentation = runtime.preview_presentation();
                        let preview_slide = runtime.preview_slide();
                        let preview_state = runtime.preview_state();
                        let program_presentation = runtime.program_presentation();
                        let program_slide = runtime.program_slide();
                        let program_state = runtime.program_state();
                        (
                            preview_presentation
                                .map(|presentation| presentation.metadata.title.clone())
                                .unwrap_or_else(|| "No preview".to_owned()),
                            preview_slide
                                .map(|slide| {
                                    format!(
                                        "{} · {} of {}",
                                        slide.name,
                                        preview_state.slide_index.map_or(0, |index| index + 1),
                                        preview_state.slide_count
                                    )
                                })
                                .unwrap_or_default(),
                            program_presentation
                                .map(|presentation| presentation.metadata.title.clone())
                                .unwrap_or_else(|| "Nothing on air".to_owned()),
                            program_slide
                                .map(|slide| {
                                    format!(
                                        "{} · {} of {}",
                                        slide.name,
                                        program_state.slide_index.map_or(0, |index| index + 1),
                                        program_state.slide_count
                                    )
                                })
                                .unwrap_or_default(),
                            program_state.black,
                            program_state.cleared,
                        )
                    } else {
                        (
                            "No preview".to_owned(),
                            String::new(),
                            "Nothing on air".to_owned(),
                            String::new(),
                            false,
                            false,
                        )
                    }
                }
                ProgrammeSource::Scene => {
                    let preview_scene = self
                        .core
                        .preview_scene()
                        .map(|scene| scene.name.clone())
                        .unwrap_or_else(|| "No preview scene".to_owned());
                    let active_scene = self
                        .core
                        .active_scene()
                        .map(|scene| scene.name.clone())
                        .unwrap_or_else(|| "No active scene".to_owned());
                    let transition = self
                        .core
                        .active_transition()
                        .map(|active| format!("{} · {} ms", active.kind.label(), active.duration_ms))
                        .unwrap_or_else(|| "Scene programme".to_owned());
                    (
                        "Scene preview".to_owned(),
                        preview_scene,
                        active_scene,
                        transition,
                        false,
                        false,
                    )
                }
            };
        let preview = self
            .render_worker
            .feed_preview_frame()
            .or_else(|_| self.render_worker.preview_frame())
            .ok()
            .and_then(|frame| {
                crate::output_feed::OutputFeedFrame::from_frame(
                    frame.as_ref(),
                    preview_title,
                    preview_subtitle,
                    source,
                    false,
                    false,
                )
            });
        let programme = self
            .render_worker
            .feed_programme_frame()
            .or_else(|_| self.render_worker.programme_frame())
            .ok()
            .and_then(|frame| {
                crate::output_feed::OutputFeedFrame::from_frame(
                    frame.as_ref(),
                    programme_title,
                    programme_subtitle,
                    source,
                    black,
                    cleared,
                )
            });
        self.output_feed.update(preview, programme);
    }


    /// Publish the current authoritative state to the background render
    /// worker. This only clones scene/settings data; no pixels are composed on
    /// the UI thread.
    pub fn submit_render_state(&mut self) {
        if let Some(runtime) = self
            .services
            .as_ref()
            .map(|services| services.snapshot().content.runtime.clone())
        {
            let metadata = self.metadata_snapshot();
            let state = StudioOutputState {
                preview: studio_surface_from_runtime(&runtime, false, &metadata),
                programme: studio_surface_from_runtime(&runtime, true, &metadata),
                transition_override: runtime.transition_override().cloned(),
            };
            let now = self.now();
            self.core.set_studio_output_state(state, now);
        }
        let editor = if self.screen == Screen::Editor || self.scene_editor_open {
            self.editor_scene_id
                .as_deref()
                .and_then(|scene_id| self.core.scene(scene_id))
                .map(|scene| {
                    let (width, height) =
                        fit_editor_canvas(scene.canvas.width, scene.canvas.height);
                    EditorViewRequest {
                        scene_id: scene.id.clone(),
                        width: width.round().max(16.0) as u32,
                        height: height.round().max(16.0) as u32,
                    }
                })
        } else {
            None
        };
        let broadcast = self.core.broadcast_snapshot();
        let live = self.core.session().is_live()
            || broadcast.any_destination_active()
            || broadcast.recording_active()
            || self.core.network_snapshot().active_clients > 0;
        self.render_worker.submit(WorkerInput {
            state: Arc::new(self.core.render_state_snapshot()),
            editor,
            live,
            outputs: !self.output_windows.is_empty(),
        });
    }

    pub fn preview_frame(&self) -> Result<Arc<ComposedFrame>, String> {
        self.render_worker.preview_frame()
    }

    pub fn programme_frame(&self) -> Result<Arc<ComposedFrame>, String> {
        self.render_worker.programme_frame()
    }

    pub fn editor_frame(&self, scene_id: &str) -> Result<Arc<ComposedFrame>, String> {
        self.render_worker.editor_frame(scene_id)
    }

    pub fn render_worker_snapshot(&self) -> RenderWorkerSnapshot {
        self.render_worker.snapshot()
    }

    pub fn now(&self) -> u64 {
        now_millis()
    }

    // ----- Typed application core bridge and restored shell ------------------

    /// Queue a typed core command and surface queue failures in the banner.
    pub fn dispatch_command(&mut self, command: AppCommand) {
        let result = match &self.services {
            Some(services) => services.submit(command),
            None => Err("Application core is unavailable. Retry startup.".to_owned()),
        };
        if let Err(error) = result {
            self.set_error(error);
        }
    }

    /// Queue a typed durable content action through the core.
    pub fn dispatch_content(&mut self, action: ContentAction) {
        let takes_studio_live = matches!(
            &action,
            ContentAction::SendPreviewToProgram
                | ContentAction::TakeBibleVerseLive { .. }
                | ContentAction::ProgramNext
                | ContentAction::ProgramPrevious
                | ContentAction::ProgramGoto { .. }
                | ContentAction::UseBiblePassage { go_live: true, .. }
                | ContentAction::UseSong { usage: content::SongUsageAction::GoLive, .. }
                | ContentAction::AddMediaAssetToService { go_live: true, .. }
        );
        if takes_studio_live && self.core.set_programme_source(ProgrammeSource::Studio) {
            self.submit_render_state();
        }
        let result = match &self.services {
            Some(services) => services.content_action(action),
            None => Err("Application core is unavailable. Retry startup.".to_owned()),
        };
        if let Err(error) = result {
            self.set_error(error);
        }
    }

    /// Drain core events into the immutable UI projection, sync the theme and
    /// surface the latest typed notice.
    pub fn poll_core(&mut self) -> bool {
        let (changed, notice, light, has_services) = match self.services.as_mut() {
            Some(services) => {
                let changed = services.poll_events();
                let notice = services.take_notice();
                let light = services.is_light_theme();
                (changed, notice, light, true)
            }
            None => (false, None, false, false),
        };
        if has_services {
            crate::ui::theme::set_light(light);
        }
        let mut dirty = changed;
        if let Some(notice) = notice {
            self.notice = Some(Notice {
                tone: CoreServices::notice_tone(notice.tone),
                text: notice.message,
            });
            dirty = true;
        }
        dirty
    }

    /// Clone the durable metadata map for dialog initialisation.
    pub fn metadata_snapshot(&self) -> std::collections::BTreeMap<String, String> {
        self.services
            .as_ref()
            .map(|services| services.snapshot().metadata.clone())
            .unwrap_or_default()
    }

    /// Gracefully stop the application core, closing the SQLite session and
    /// flushing structured logs. Called by GPUI before the process exits.
    pub fn shutdown_core(&mut self) {
        if let Some(mut services) = self.services.take() {
            services.shutdown();
        }
        self.core.stop_media_engine();
    }

    /// Retry application-core bootstrap after a startup failure.
    pub fn retry_core_bootstrap(&mut self) {
        if let Some(mut services) = self.services.take() {
            services.shutdown();
        }
        match CoreServices::bootstrap() {
            Ok(services) => {
                crate::ui::theme::set_light(services.is_light_theme());
                self.services = Some(services);
                self.services_error = None;
                self.notice = None;
            }
            Err(error) => {
                self.services_error = Some(error.clone());
                self.set_error(error);
            }
        }
    }

    pub fn toggle_audience_show_broadcast(&mut self) {
        self.audience_show_broadcast = !self.audience_show_broadcast;
        self.dispatch_command(AppCommand::SetMetadata {
            key: "audience.show_broadcast".to_owned(),
            value: if self.audience_show_broadcast { "true" } else { "false" }.to_owned(),
        });
    }

    pub fn set_auto_advance_seconds(&mut self, seconds: u64) {
        self.auto_advance_seconds = seconds;
        self.last_auto_advance_ms = self.now();
    }

    /// Advance the preview slide and take it live at the selected interval.
    pub fn tick_auto_advance(&mut self, now: u64) -> bool {
        if self.auto_advance_seconds == 0 {
            return false;
        }
        if self.last_auto_advance_ms == 0 {
            self.last_auto_advance_ms = now;
            return false;
        }
        if now.saturating_sub(self.last_auto_advance_ms) < self.auto_advance_seconds.saturating_mul(1000) {
            return false;
        }
        self.last_auto_advance_ms = now;
        let Some(presentation) = self
            .services
            .as_ref()
            .and_then(|services| services.content().runtime.preview_presentation().cloned())
        else {
            return false;
        };
        if presentation.slides.is_empty() {
            return false;
        }
        let live_id = self
            .services
            .as_ref()
            .and_then(|services| services.content().runtime.program_state().slide_id.clone());
        let preview_id = self
            .services
            .as_ref()
            .and_then(|services| services.content().runtime.preview_state().slide_id.clone());
        let current = live_id.or(preview_id);
        let index = current
            .and_then(|id| presentation.slides.iter().position(|slide| slide.id == id))
            .unwrap_or(0);
        let next_index = if index + 1 < presentation.slides.len() {
            index + 1
        } else {
            0
        };
        let slide_id = presentation.slides[next_index].id.clone();
        if self.core.programme_source() != ProgrammeSource::Studio {
            self.core.set_programme_source(ProgrammeSource::Studio);
            self.submit_render_state();
        }
        self.dispatch_content(ContentAction::SelectPreviewSlide { slide_id });
        self.dispatch_content(ContentAction::SendPreviewToProgram);
        true
    }

    /// Advance the operator countdown timer once per second.
    pub fn tick_shell_timer(&mut self, now: u64) -> bool {
        if !self.shell_timer_running || self.shell_timer_remaining == 0 {
            return false;
        }
        if self.shell_timer_last_ms == 0 {
            self.shell_timer_last_ms = now;
            return false;
        }
        if now.saturating_sub(self.shell_timer_last_ms) >= 1000 {
            self.shell_timer_last_ms = now;
            if self.shell_timer_count_up {
                self.shell_timer_remaining = self.shell_timer_remaining.saturating_add(1);
            } else {
                self.shell_timer_remaining = self.shell_timer_remaining.saturating_sub(1);
                if self.shell_timer_remaining == 0 {
                    self.shell_timer_running = false;
                }
            }
            return true;
        }
        false
    }

    /// Open an existing scene/broadcast workspace for this screen. Phase 4/5
    /// fold these modules into the single authoritative Programme pipeline.
    pub fn open_workspace(&mut self, screen: Screen, cx: &mut Context<Self>) {
        self.workspace_overlay = Some(screen);
        self.more_menu_open = false;
        self.outputs_menu_open = false;
        self.settings_open = false;
        self.streaming.open = false;
        self.service_add_open = false;
        self.service_item_menu = None;
        self.go_to(screen, cx);
    }

    /// Return from a scene/broadcast workspace to the Live Psalms studio shell.
    pub fn close_workspace(&mut self, cx: &mut Context<Self>) {
        self.workspace_overlay = None;
        self.edit = None;
        self.edit_dragging = false;
        self.open_select = None;
        self.open_select_anchor = None;
        self.color_picker = None;
        self.notice = None;
        self.submit_render_state();
        cx.notify();
    }

    #[allow(dead_code)]
    pub fn close_shell_popovers(&mut self) {
        self.more_menu_open = false;
        self.outputs_menu_open = false;
        self.settings_open = false;
        self.streaming.open = false;
        self.service_add_open = false;
        self.service_item_menu = None;
        self.shell_timer_options_open = false;
        self.open_select = None;
        self.open_select_anchor = None;
        self.color_picker = None;
        self.edit = None;
        self.edit_dragging = false;
    }

    /// Render a presentation slide through the native `render` crate at the
    /// requested size, memoized per slide/document/theme identity.
    pub fn shell_slide_image(
        &mut self,
        key: String,
        theme: &content::Theme,
        slide: &content::PresentationSlide,
        width: u32,
        height: u32,
        context: render::RenderContext<'_>,
    ) -> Result<Arc<RenderImage>, String> {
        if let Some(image) = self.slide_cache.get(&key) {
            return Ok(image.clone());
        }
        let config = render::RenderConfig {
            resolution: content::OutputResolution { width, height },
            aspect_ratio: content::AspectRatio::Ratio16x9,
            letterbox: content::Color::BLACK,
        };
        let frame = render::render_slide_with_motion_and_context(
            theme,
            slide,
            &config,
            &self.render_fonts,
            None,
            context,
        )
        .map_err(|error| error.to_string())?;
        let image = crate::ui::widgets::render_frame_image(&frame)?;
        if self.slide_cache.len() > 256 {
            self.slide_cache.clear();
        }
        self.slide_cache.insert(key, image.clone());
        Ok(image)
    }

    /// Render a presentation slide with lyric/scripture entrance motion at
    /// the supplied animation timestamp. Used by the Slide settings preview
    /// and the live Studio outputs so motion settles to the static slide.
    pub fn shell_slide_image_motion(
        &mut self,
        key: String,
        theme: &content::Theme,
        slide: &content::PresentationSlide,
        width: u32,
        height: u32,
        elapsed_ms: Option<u64>,
        context: render::RenderContext<'_>,
    ) -> Result<Arc<RenderImage>, String> {
        if let Some(image) = self.slide_cache.get(&key) {
            return Ok(image.clone());
        }
        let config = render::RenderConfig {
            resolution: content::OutputResolution { width, height },
            aspect_ratio: content::AspectRatio::Ratio16x9,
            letterbox: content::Color::BLACK,
        };
        let frame = render::render_slide_with_motion_and_context(
            theme,
            slide,
            &config,
            &self.render_fonts,
            elapsed_ms,
            context,
        )
        .map_err(|error| error.to_string())?;
        let image = crate::ui::widgets::render_frame_image(&frame)?;
        if self.slide_cache.len() > 256 {
            self.slide_cache.clear();
        }
        self.slide_cache.insert(key, image.clone());
        Ok(image)
    }

    /// Render/caches a small 16:9 scene thumbnail for the Scenes drawer using
    /// the authoritative software compositor. Cache key includes scene update
    /// timestamp, element count and dimensions.
    pub fn shell_scene_image(
        &mut self,
        scene_id: &str,
        updated_at: u64,
        element_count: usize,
        width: u32,
        height: u32,
    ) -> Result<Arc<RenderImage>, String> {
        let key = format!(
            "scene:{scene_id}:{updated_at}:{element_count}:{width}x{height}"
        );
        if let Some(image) = self.scene_cache.get(&key) {
            return Ok(image.clone());
        }
        let now = self.now();
        let frame = self
            .core
            .render_scene_frame(scene_id, now, width, height)
            .map_err(|error| error.to_string())?;
        let (frame_w, frame_h, bytes) = frame.rgba().ok_or_else(|| "scene frame has no pixels".to_string())?;
        let image = crate::ui::widgets::raw_frame_image(frame_w, frame_h, bytes)?;
        if self.scene_cache.len() > 128 {
            self.scene_cache.clear();
        }
        self.scene_cache.insert(key, image.clone());
        Ok(image)
    }

    /// Register an operator-uploaded font file with the renderer and append it
    /// to the durable custom-font index so it stays available across restarts.
    pub fn import_user_font(&mut self, path: std::path::PathBuf) -> Result<String, String> {
        let fallback_family = path
            .file_stem()
            .map(|stem| {
                let cleaned: String = stem
                    .to_string_lossy()
                    .chars()
                    .map(|ch| if ch.is_ascii_alphanumeric() || ch == ' ' { ch } else { ' ' })
                    .collect();
                cleaned.split_whitespace().collect::<Vec<_>>().join(" ")
            })
            .filter(|value| !value.is_empty());
        let detected = render::FontBook::family_from_file(&path).ok();
        let family = detected
            .or(fallback_family)
            .ok_or_else(|| "Font file has no usable family name.".to_owned())?;
        self.render_fonts
            .add_font_file(&path)
            .map_err(|error| error.to_string())?;
        self.slide_cache.clear();
        let mut entries = self
            .metadata_snapshot()
            .get("legacy.font_index")
            .and_then(|raw| serde_json::from_str::<Vec<serde_json::Value>>(raw).ok())
            .unwrap_or_default();
        entries.retain(|entry| {
            entry.get("family").and_then(serde_json::Value::as_str) != Some(family.as_str())
        });
        entries.push(serde_json::json!({
            "family": family,
            "native_path": path.to_string_lossy(),
        }));
        if let Ok(value) = serde_json::to_string(&entries) {
            self.dispatch_command(app_commands::AppCommand::SetMetadata {
                key: "legacy.font_index".to_owned(),
                value,
            });
        }
        Ok(family)
    }

    // ----- Notices & navigation ---------------------------------------------

    pub fn set_error(&mut self, message: impl Into<String>) {
        self.notice = Some(Notice::error(message));
    }

    pub fn set_ok(&mut self, message: impl Into<String>) {
        self.notice = Some(Notice::ok(message));
    }

    pub fn set_warning(&mut self, message: impl Into<String>) {
        self.notice = Some(Notice::warning(message));
    }

    pub fn clear_notice(&mut self) {
        self.notice = None;
    }

    pub fn go_to(&mut self, screen: Screen, cx: &mut Context<Self>) {
        self.screen = screen;
        self.notice = None;
        self.edit = None;
        self.open_select = None;
        match screen {
            Screen::Editor => self.ensure_editor_state(),
            Screen::Outputs => {
                self.output_draft = OutputDraft::from_settings(self.core.output_settings());
                self.output_error = None;
                self.destination_draft = None;
                self.destination_error = None;
            }
            _ => {}
        }
        self.submit_render_state();
        cx.notify();
    }

    pub fn ensure_editor_state(&mut self) {
        let scene_ok = self
            .editor_scene_id
            .as_deref()
            .is_some_and(|id| self.core.scene(id).is_some());
        if !scene_ok {
            let fallback = self.core.library().preview_scene_id.clone();
            self.editor_scene_id = Some(fallback);
        }
        let element_ok = match (
            self.editor_scene_id.as_deref(),
            self.selected_element_id.as_deref(),
        ) {
            (Some(scene_id), Some(element_id)) => self
                .core
                .scene(scene_id)
                .is_some_and(|scene| scene.elements.iter().any(|el| el.id() == element_id)),
            _ => false,
        };
        if !element_ok {
            self.selected_element_id = self
                .editor_scene_id
                .as_deref()
                .and_then(|scene_id| self.core.scene(scene_id))
                .and_then(|scene| {
                    SceneLibrary::layers_top_first(scene)
                        .first()
                        .map(|el| el.id().to_string())
                });
        }
    }

    // ----- Inline form inputs ------------------------------------------------

    pub fn begin_edit(
        &mut self,
        id: impl Into<String>,
        _label: impl Into<String>,
        initial: impl Into<String>,
        on_change: Option<FieldChange>,
        commit: FieldCommit,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // Commit the previously focused field before moving focus, matching
        // normal form validation semantics.
        if let Some(prev) = self.edit.take() {
            let now = self.now();
            if let Err(error) = (prev.commit)(self, &prev.value, now) {
                self.set_error(error);
            }
        }
        self.notice = None;
        self.open_select = None;
        self.open_select_anchor = None;
        let original = initial.into();
        let cursor = original.len();
        self.edit = Some(InlineEdit {
            id: id.into(),
            value: original.clone(),
            original,
            cursor,
            anchor: None,
            multiline: false,
            on_change,
            commit,
            view_width: 280.0,
            scroll_handle: gpui::ScrollHandle::new(),
            last_scroll_line: 0,
        });
        self.edit_dragging = false;
        window.focus(&self.edit_focus, cx);
        cx.notify();
    }

    /// Begin a multi-line inline text editor (used for lyrics, outlines and notes).
    pub fn begin_multiline_edit(
        &mut self,
        id: impl Into<String>,
        _label: impl Into<String>,
        initial: impl Into<String>,
        on_change: Option<FieldChange>,
        commit: FieldCommit,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(prev) = self.edit.take() {
            let now = self.now();
            if let Err(error) = (prev.commit)(self, &prev.value, now) {
                self.set_error(error);
            }
        }
        self.notice = None;
        self.open_select = None;
        self.open_select_anchor = None;
        let original = initial.into();
        let cursor = original.len();
        self.edit = Some(InlineEdit {
            id: id.into(),
            value: original.clone(),
            original,
            cursor,
            anchor: None,
            multiline: true,
            on_change,
            commit,
            view_width: 280.0,
            scroll_handle: gpui::ScrollHandle::new(),
            last_scroll_line: 0,
        });
        self.edit_dragging = false;
        window.focus(&self.edit_focus, cx);
        cx.notify();
    }

    /// Secret-valued field: the edit buffer starts empty while `current_value`
    /// is retained only for cancel/restore, so an existing key is never shown.
    pub fn begin_secret_edit(
        &mut self,
        id: impl Into<String>,
        label: impl Into<String>,
        current_value: String,
        on_change: Option<FieldChange>,
        commit: FieldCommit,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(prev) = self.edit.take() {
            let now = self.now();
            if let Err(error) = (prev.commit)(self, &prev.value, now) {
                self.set_error(error);
            }
        }
        self.notice = None;
        self.open_select = None;
        self.open_select_anchor = None;
        let _ = label;
        self.edit = Some(InlineEdit {
            id: id.into(),
            original: current_value,
            value: String::new(),
            cursor: 0,
            anchor: None,
            multiline: false,
            on_change,
            commit,
            view_width: 280.0,
            scroll_handle: gpui::ScrollHandle::new(),
            last_scroll_line: 0,
        });
        self.edit_dragging = false;
        window.focus(&self.edit_focus, cx);
        cx.notify();
    }

    pub fn commit_edit(&mut self, cx: &mut Context<Self>) {
        self.edit_dragging = false;
        let Some(edit) = self.edit.take() else {
            return;
        };
        let now = self.now();
        if let Err(message) = (edit.commit)(self, &edit.value, now) {
            // Keep the field focused with the operator's input so validation
            // errors can be corrected without retyping.
            self.set_error(message);
            self.edit = Some(edit);
        }
        cx.notify();
    }

    pub fn cancel_edit(&mut self, cx: &mut Context<Self>) {
        self.edit_dragging = false;
        if let Some(edit) = self.edit.take() {
            if let Some(change) = &edit.on_change {
                change(self, &edit.original);
            }
        }
        cx.notify();
    }

    fn on_key_down(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let key = event.keystroke.key.to_ascii_lowercase();
        let ctrl = event.keystroke.modifiers.control || event.keystroke.modifiers.platform;
        if ctrl && key == "q" {
            window.remove_window();
            return;
        }
        if self.edit.is_none() && key == "escape" && self.color_picker.is_some() {
            self.color_picker = None;
            cx.notify();
            return;
        }
        if self.edit.is_none() {
            if ctrl && key == "k" {
                self.phase3.close_all();
                self.phase3.search_open = true;
                self.phase3.search_query.clear();
                cx.notify();
                return;
            }
            if key == "escape" {
                if self.scene_rename_id.is_some() {
                    self.scene_rename_id = None;
                    self.scene_rename_name.clear();
                    cx.notify();
                } else if self.scene_menu_scene_id.is_some() {
                    self.scene_menu_scene_id = None;
                    self.scene_menu_position = None;
                    cx.notify();
                } else if self.scene_editor_open {
                    self.scene_editor_open = false;
                    self.submit_render_state();
                    cx.notify();
                } else if self.confirm_end_stream {
                    self.confirm_end_stream = false;
                    cx.notify();
                } else if self.streaming.open {
                    self.streaming.open = false;
                    cx.notify();
                } else if self.phase3.any_overlay_open() {
                    self.phase3.close_all();
                    cx.notify();
                } else if self.settings_open {
                    self.settings_open = false;
                    cx.notify();
                } else if self.outputs_menu_open {
                    self.outputs_menu_open = false;
                    cx.notify();
                } else if self.open_select.is_some() {
                    self.open_select = None;
                    cx.notify();
                } else if self.shell_scenes_open {
                    self.shell_scenes_open = false;
                    cx.notify();
                } else if self.shell_backgrounds_open {
                    self.shell_backgrounds_open = false;
                    cx.notify();
                } else if self.shell_timer_options_open {
                    self.shell_timer_options_open = false;
                    cx.notify();
                } else if self.more_menu_open {
                    self.more_menu_open = false;
                    cx.notify();
                } else if self.service_add_open {
                    self.service_add_open = false;
                    cx.notify();
                } else if self.workspace_overlay.is_some() {
                    self.close_workspace(cx);
                }
                return;
            }
            if self.phase3.any_overlay_open()
                || self.settings_open
                || self.streaming.open
                || self.scene_editor_open
                || self.scene_rename_id.is_some()
                || self.confirm_end_stream
                || self.outputs_menu_open
                || self.workspace_overlay.is_some()
            {
                return;
            }
            let space = key == "space";
            let handled = match key.as_str() {
                "right" | "down" => {
                    self.dispatch_content(ContentAction::StepPreview { delta: 1 });
                    true
                }
                "left" | "up" => {
                    self.dispatch_content(ContentAction::StepPreview { delta: -1 });
                    true
                }
                "enter" => {
                    self.dispatch_content(ContentAction::SendPreviewToProgram);
                    true
                }
                "b" => {
                    // Toggle black through the authoritative Program state.
                    let black = self
                        .services
                        .as_ref()
                        .map(|services| services.content().runtime.program_state().black)
                        .unwrap_or(false);
                    self.dispatch_content(ContentAction::ProgramBlack { black: !black });
                    true
                }
                "n" => {
                    self.dispatch_content(ContentAction::ProgramNext);
                    true
                }
                "p" => {
                    self.dispatch_content(ContentAction::ProgramPrevious);
                    true
                }
                _ if space => {
                    self.dispatch_content(ContentAction::StepPreview { delta: 1 });
                    true
                }
                _ => false,
            };
            if handled {
                cx.notify();
            }
            return;
        }
        let shift = event.keystroke.modifiers.shift;
        let alt = event.keystroke.modifiers.alt;
        let key_char = event.keystroke.key_char.clone();
        let paste_text = if ctrl && key == "v" {
            cx.read_from_clipboard().and_then(|item| item.text())
        } else {
            None
        };
        let mut commit = false;
        let mut cancel = false;
        let mut changed = false;
        let mut copy_payload: Option<String> = None;
        if let Some(edit) = self.edit.as_mut() {
            if ctrl {
                match key.as_str() {
                    "a" => {
                        edit.anchor = Some(0);
                        edit.cursor = edit.value.len();
                    }
                    "c" => {
                        if let Some((start, end)) = edit_selection(edit) {
                            copy_payload = Some(edit.value[start..end].to_string());
                        }
                    }
                    "x" => {
                        if let Some((start, end)) = edit_selection(edit) {
                            copy_payload = Some(edit.value[start..end].to_string());
                            edit.value.replace_range(start..end, "");
                            edit.cursor = start;
                            edit.anchor = None;
                            changed = true;
                        }
                    }
                    "v" => {
                        if let Some(text) = paste_text {
                            let sanitized = if edit.multiline {
                                sanitize_multiline(&text)
                            } else {
                                sanitize_single_line(&text)
                            };
                            if insert_into_edit(edit, &sanitized) {
                                changed = true;
                            }
                        }
                    }
                    "left" => move_edit_cursor(edit, word_left(&edit.value, edit.cursor), shift),
                    "right" => move_edit_cursor(edit, word_right(&edit.value, edit.cursor), shift),
                    "backspace" => {
                        if let Some((start, end)) = edit_selection(edit) {
                            edit.value.replace_range(start..end, "");
                            edit.cursor = start;
                            edit.anchor = None;
                        } else {
                            let start = word_left(&edit.value, edit.cursor);
                            if start != edit.cursor {
                                let cursor = edit.cursor;
                                edit.value.replace_range(start..cursor, "");
                                edit.cursor = start;
                                edit.anchor = None;
                            }
                        }
                        changed = true;
                    }
                    "delete" => {
                        if let Some((start, end)) = edit_selection(edit) {
                            edit.value.replace_range(start..end, "");
                            edit.cursor = start;
                            edit.anchor = None;
                        } else {
                            let end = word_right(&edit.value, edit.cursor);
                            if end != edit.cursor {
                                let cursor = edit.cursor;
                                edit.value.replace_range(cursor..end, "");
                                edit.anchor = None;
                            }
                        }
                        changed = true;
                    }
                    _ => {}
                }
            } else {
                match key.as_str() {
                    "escape" => cancel = true,
                    "enter" => {
                        if edit.multiline {
                            if insert_into_edit(edit, "\n") {
                                changed = true;
                            }
                        } else {
                            commit = true;
                        }
                    }
                    "left" => {
                        move_edit_cursor(edit, prev_boundary(&edit.value, edit.cursor), shift)
                    }
                    "right" => {
                        move_edit_cursor(edit, next_boundary(&edit.value, edit.cursor), shift)
                    }
                    "home" => {
                        let line_start = edit
                            .value[..edit.cursor]
                            .rfind('\n')
                            .map_or(0, |index| index + 1);
                        set_edit_cursor(edit, line_start, shift);
                    }
                    "end" => {
                        let line_end = edit.value[edit.cursor..]
                            .find('\n')
                            .map_or(edit.value.len(), |offset| edit.cursor + offset);
                        set_edit_cursor(edit, line_end, shift);
                    }
                    "up" => {
                        if edit.multiline {
                            move_edit_line(edit, -1, shift);
                        } else {
                            set_edit_cursor(edit, 0, shift);
                        }
                    }
                    "down" => {
                        if edit.multiline {
                            move_edit_line(edit, 1, shift);
                        } else {
                            let end = edit.value.len();
                            set_edit_cursor(edit, end, shift);
                        }
                    }
                    "backspace" => {
                        if let Some((start, end)) = edit_selection(edit) {
                            edit.value.replace_range(start..end, "");
                            edit.cursor = start;
                            edit.anchor = None;
                        } else if edit.cursor > 0 {
                            let start = prev_boundary(&edit.value, edit.cursor);
                            let end = edit.cursor;
                            edit.value.replace_range(start..end, "");
                            edit.cursor = start;
                            edit.anchor = None;
                        }
                        changed = true;
                    }
                    "delete" => {
                        if let Some((start, end)) = edit_selection(edit) {
                            edit.value.replace_range(start..end, "");
                            edit.cursor = start;
                            edit.anchor = None;
                        } else {
                            let end = next_boundary(&edit.value, edit.cursor);
                            if end > edit.cursor {
                                let cursor = edit.cursor;
                                edit.value.replace_range(cursor..end, "");
                                edit.anchor = None;
                            }
                        }
                        changed = true;
                    }
                    "space" => {
                        if insert_into_edit(edit, " ") {
                            changed = true;
                        }
                    }
                    "tab" => {}
                    _ => {
                        if !alt {
                            if let Some(ch) = key_char.as_deref() {
                                if insert_into_edit(edit, ch) {
                                    changed = true;
                                }
                            }
                        }
                    }
                }
            }
        }
        if let Some(text) = copy_payload {
            cx.write_to_clipboard(ClipboardItem::new_string(text));
        }
        if cancel {
            self.cancel_edit(cx);
            return;
        }
        if commit {
            self.commit_edit(cx);
            return;
        }
        if changed {
            if let Some(edit) = self.edit.as_ref() {
                let value = edit.value.clone();
                let change = edit.on_change.clone();
                if let Some(change) = change {
                    change(self, &value);
                }
            }
        }
        cx.notify();
    }

    pub fn begin_new_scene(&mut self) {
        self.new_scene_open = true;
        self.new_scene_name.clear();
        self.edit = None;
        self.open_select = None;
        self.notice = None;
    }

    pub fn cancel_new_scene(&mut self) {
        self.new_scene_open = false;
        self.new_scene_name.clear();
    }

    pub fn commit_new_scene(&mut self) -> Result<(), String> {
        let name = self.new_scene_name.trim().to_string();
        if name.is_empty() {
            return Err("Enter a scene name.".into());
        }
        let now = self.now();
        let id = self.core.create_scene(&name, now);
        self.editor_scene_id = Some(id);
        self.new_scene_open = false;
        self.new_scene_name.clear();
        Ok(())
    }

    // ----- Scene library actions --------------------------------------------

    pub fn preview_scene(&mut self, scene_id: &str) {
        let now = self.now();
        if !self.core.select_preview_scene(scene_id, now) {
            self.set_error("That scene no longer exists.");
        }
    }

    pub fn duplicate_scene(&mut self, scene_id: &str) {
        let now = self.now();
        match self.core.duplicate_scene(scene_id, now) {
            Some(copy_id) => {
                let name = self
                    .core
                    .scene(&copy_id)
                    .map(|scene| scene.name.clone())
                    .unwrap_or_else(|| "scene".into());
                self.set_ok(format!("Duplicated as '{name}' and queued in Preview."));
            }
            None => self.set_error("That scene no longer exists."),
        }
    }

    pub fn delete_scene(&mut self, scene_id: &str) {
        let now = self.now();
        if !self.core.delete_scene(scene_id, now) {
            self.set_error("The last scene cannot be deleted, or the scene no longer exists.");
            return;
        }
        if self.editor_scene_id.as_deref() == Some(scene_id) {
            self.editor_scene_id = None;
            self.canvas_drag = None;
        }
        self.ensure_editor_state();
    }

    pub fn move_scene(&mut self, scene_id: &str, up: bool) {
        let now = self.now();
        if !self.core.move_scene(scene_id, up, now) {
            self.set_error("That scene is already at the edge of the library.");
        }
    }

    /// Add a scene from a built-in preset (`None` means Blank scene).
    pub fn add_scene_from_preset(&mut self, preset_name: Option<&str>) {
        let now = self.now();
        let scene = match preset_name {
            Some(name) => broadcast_core::scene::default_scenes()
                .into_iter()
                .find(|scene| scene.name == name)
                .unwrap_or_else(|| BroadcastCore::blank_scene(name)),
            None => BroadcastCore::blank_scene("Blank scene"),
        };
        let id = self.core.add_scene(scene, now);
        self.preview_scene(&id);
        self.set_programme_source(ProgrammeSource::Scene);
        self.scenes_add_menu_open = false;
        self.scenes_video_menu_open = false;
        self.scene_menu_scene_id = None;
        self.submit_render_state();
    }

    /// Create a full-frame scene from an existing camera/browser/capture input.
    pub fn add_scene_from_video_input(&mut self, mut element: SceneElement) {
        let now = self.now();
        let name = element.name().to_string();
        element.base_mut().frame = SceneFrame::new(0.0, 0.0, 1920.0, 1080.0);
        element.base_mut().z_index = 1;
        element.base_mut().visible = true;
        let mut scene = BroadcastCore::blank_scene(&name);
        scene.elements.push(element);
        let id = self.core.add_scene(scene, now);
        self.preview_scene(&id);
        self.set_programme_source(ProgrammeSource::Scene);
        self.scenes_video_menu_open = false;
        self.scenes_add_menu_open = false;
        self.submit_render_state();
    }

    pub fn begin_service_rename(&mut self, item_id: &str, title: String) {
        self.service_rename_id = Some(item_id.to_string());
        self.service_rename_title = title;
        self.service_item_menu = None;
        self.service_item_menu_position = None;
    }

    pub fn commit_service_rename(&mut self) -> Result<(), String> {
        let Some(item_id) = self.service_rename_id.clone() else {
            return Ok(());
        };
        let title = self.service_rename_title.trim().to_string();
        if title.is_empty() {
            return Err("Enter a service item title.".into());
        }
        let item = self
            .services
            .as_ref()
            .and_then(|services| {
                let content = &services.snapshot().content;
                content
                    .services
                    .iter()
                    .flat_map(|service| service.items.iter())
                    .find(|item| item.id == item_id)
                    .cloned()
            });
        if let Some(item) = item {
            self.dispatch_content(ContentAction::UpdateServiceItemFields {
                item_id,
                title,
                detail: item.detail,
                duration_minutes: item.duration_minutes,
                cue: item.cue,
                notes: item.notes,
            });
        }
        self.service_rename_id = None;
        self.service_rename_title.clear();
        Ok(())
    }

    pub fn edit_scene_in_editor(&mut self, scene_id: &str, cx: &mut Context<Self>) {
        self.editor_scene_id = Some(scene_id.to_string());
        self.selected_element_id = None;
        self.canvas_drag = None;
        self.scene_editor_open = true;
        self.scene_menu_scene_id = None;
        self.scene_menu_position = None;
        self.shell_scenes_open = false;
        self.shell_backgrounds_open = false;
        self.more_menu_open = false;
        self.outputs_menu_open = false;
        self.settings_open = false;
        self.ensure_editor_state();
        self.submit_render_state();
        cx.notify();
    }

    pub fn open_scene_editor_modal(&mut self, cx: &mut Context<Self>) {
        self.workspace_overlay = None;
        if self.editor_scene_id.as_deref().and_then(|id| self.core.scene(id)).is_none() {
            self.editor_scene_id = Some(self.core.library().preview_scene_id.clone());
        }
        self.scene_editor_open = true;
        self.scene_menu_scene_id = None;
        self.scene_menu_position = None;
        self.more_menu_open = false;
        self.outputs_menu_open = false;
        self.settings_open = false;
        self.shell_scenes_open = false;
        self.shell_backgrounds_open = false;
        self.ensure_editor_state();
        self.submit_render_state();
        cx.notify();
    }

    pub fn begin_scene_rename(&mut self, scene_id: &str) {
        let Some(scene) = self.core.scene(scene_id) else {
            self.set_error("That scene no longer exists.");
            return;
        };
        self.scene_rename_name = scene.name.clone();
        self.scene_rename_id = Some(scene_id.to_string());
        self.scene_menu_scene_id = None;
        self.scene_menu_position = None;
    }

    pub fn commit_scene_rename(&mut self) -> Result<(), String> {
        let Some(scene_id) = self.scene_rename_id.clone() else {
            return Ok(());
        };
        let name = self.scene_rename_name.trim().to_string();
        if name.is_empty() {
            return Err("Enter a scene name.".into());
        }
        let now = self.now();
        if self.core.rename_scene(&scene_id, &name, now) {
            self.scene_rename_id = None;
            self.scene_rename_name.clear();
            self.set_ok(format!("Renamed scene to '{name}'."));
            Ok(())
        } else {
            Err("That scene no longer exists.".into())
        }
    }

    pub fn select_editor_scene(&mut self, scene_id: &str) {
        self.editor_scene_id = Some(scene_id.to_string());
        self.selected_element_id = None;
        self.canvas_drag = None;
        self.ensure_editor_state();
        self.submit_render_state();
    }

    pub fn select_editor_element(&mut self, element_id: &str) {
        self.selected_element_id = Some(element_id.to_string());
    }

    // ----- Editor canvas: real render, dimension controls, drag/resize -----

    /// Begin a pointer-driven move or resize on the editor canvas. Locked
    /// layers can still be selected but are never moved. Only the scene open
    /// in the editor is affected; Programme is never touched.
    pub fn begin_canvas_drag(
        &mut self,
        scene_id: &str,
        element_id: &str,
        resize: bool,
        pointer: (f32, f32),
    ) {
        let Some(scene) = self.core.scene(scene_id) else {
            return;
        };
        let Some(element) = scene.elements.iter().find(|el| el.id() == element_id) else {
            return;
        };
        self.selected_element_id = Some(element_id.to_string());
        if element.locked() {
            self.canvas_drag = None;
            self.set_warning("Layer is locked; unlock it in the inspector to move or resize.");
            return;
        }
        let (display_w, _) = fit_editor_canvas(scene.canvas.width, scene.canvas.height);
        let scale = (display_w / scene.canvas.width.max(1.0)).max(0.0001);
        self.canvas_drag = Some(CanvasDrag {
            scene_id: scene_id.to_string(),
            element_id: element_id.to_string(),
            mode: if resize {
                CanvasDragMode::Resize
            } else {
                CanvasDragMode::Move
            },
            start_pointer: pointer,
            start_frame: element.frame().clone(),
            scale,
        });
    }

    /// Update the active drag from a window-space pointer position. Deltas
    /// are converted through the editor display scale into scene units.
    pub fn update_canvas_drag(&mut self, pointer: (f32, f32)) {
        let Some(drag) = self.canvas_drag.clone() else {
            return;
        };
        let Some(scene) = self.core.scene(&drag.scene_id).cloned() else {
            self.canvas_drag = None;
            return;
        };
        let Some(element) = scene.elements.iter().find(|el| el.id() == drag.element_id) else {
            self.canvas_drag = None;
            return;
        };
        if element.locked() {
            self.canvas_drag = None;
            return;
        }
        let dx = (pointer.0 - drag.start_pointer.0) / drag.scale;
        let dy = (pointer.1 - drag.start_pointer.1) / drag.scale;
        let scene_w = scene.canvas.width.max(1.0);
        let scene_h = scene.canvas.height.max(1.0);
        let now = self.now();
        let start = drag.start_frame.clone();
        let scene_id = drag.scene_id.clone();
        let element_id = drag.element_id.clone();
        let updated = match drag.mode {
            CanvasDragMode::Move => {
                let max_x = (scene_w - start.width).max(0.0);
                let max_y = (scene_h - start.height).max(0.0);
                let mut x = (start.x + dx).clamp(0.0, max_x);
                let mut y = (start.y + dy).clamp(0.0, max_y);
                if self.editor_snap_enabled {
                    x = (x / 10.0).round() * 10.0;
                    y = (y / 10.0).round() * 10.0;
                }
                self.core.update_element_quiet(
                    &scene_id,
                    &element_id,
                    move |el| {
                        let frame = el.frame_mut();
                        frame.x = x;
                        frame.y = y;
                    },
                    now,
                )
            }
            CanvasDragMode::Resize => {
                let mut width = (start.width + dx).clamp(8.0, 8192.0);
                let mut height = (start.height + dy).clamp(8.0, 8192.0);
                if self.editor_snap_enabled {
                    width = (width / 10.0).round() * 10.0;
                    height = (height / 10.0).round() * 10.0;
                }
                self.core.update_element_quiet(
                    &scene_id,
                    &element_id,
                    move |el| {
                        let frame = el.frame_mut();
                        frame.width = width;
                        frame.height = height;
                    },
                    now,
                )
            }
        };
        if !updated {
            self.canvas_drag = None;
        }
    }

    pub fn end_canvas_drag(&mut self) {
        self.canvas_drag = None;
    }

    pub fn set_scene_dimensions(&mut self, scene_id: &str, width: f32, height: f32) {
        let now = self.now();
        self.canvas_drag = None;
        if !self
            .core
            .set_scene_canvas_size(scene_id, width, height, now)
        {
            self.set_error("Scene dimensions must be between 16 and 8192 pixels.");
        }
    }

    pub fn start_preview_transition(&mut self) {
        let now = self.now();
        let settings = self.core.transition_settings().clone();
        if settings.kind == TransitionKind::Cut {
            self.set_warning("Select a transition other than Cut to preview it.");
            return;
        }
        if self
            .core
            .start_preview_transition(settings.kind, settings.duration_ms, now)
        {
            self.set_ok(format!(
                "Previewing {} ({} ms) on Preview only.",
                settings.kind.label(),
                settings.duration_ms
            ));
        } else {
            self.set_warning(
                "Choose a Preview scene that differs from Programme to preview a transition.",
            );
        }
    }

    pub fn cancel_preview_transition(&mut self) {
        let now = self.now();
        if self.core.cancel_preview_transition(now) {
            self.set_ok("Preview transition cancelled.");
        }
    }

    // ----- Transition & programme -------------------------------------------

    pub fn set_transition_kind(&mut self, kind: TransitionKind) {
        let now = self.now();
        let duration = self.core.transition_settings().duration_ms;
        self.core
            .set_transition_settings(TransitionSettings::new(kind, duration), now);
        self.persist_transition_settings();
    }

    pub fn set_transition_duration_ms(&mut self, ms: u32) {
        let now = self.now();
        let settings = self.core.transition_settings().clone();
        let next = ms.clamp(MIN_TRANSITION_MS, MAX_TRANSITION_MS);
        if next != settings.duration_ms {
            self.core
                .set_transition_settings(TransitionSettings::new(settings.kind, next), now);
            self.persist_transition_settings();
        }
    }

    pub fn persist_transition_settings(&mut self) {
        if let Ok(value) = serde_json::to_string(self.core.transition_settings()) {
            self.dispatch_command(AppCommand::SetMetadata {
                key: TRANSITION_SETTINGS_METADATA_KEY.to_owned(),
                value,
            });
        }
    }

    /// Switch the unified Programme source between Studio slides and the Scene
    /// engine. Both Preview and Programme plus encoder/recording/network
    /// consumers follow the selected source.
    pub fn set_programme_source(&mut self, source: ProgrammeSource) {
        if self.core.set_programme_source(source) {
            self.submit_render_state();
        }
    }

    /// Step the Scene Preview selection through the scene library.
    #[allow(dead_code)]
    pub fn step_scene_preview(&mut self, delta: i32) {
        let scenes = &self.core.library().scenes;
        if scenes.is_empty() {
            return;
        }
        let current = self.core.library().preview_scene_id.clone();
        let index = scenes
            .iter()
            .position(|scene| scene.id == current)
            .unwrap_or(0) as i32;
        let next = (index + delta).clamp(0, scenes.len() as i32 - 1) as usize;
        let Some(scene_id) = scenes.get(next).map(|scene| scene.id.clone()) else {
            return;
        };
        let now = self.now();
        if self.core.select_preview_scene(&scene_id, now) {
            self.submit_render_state();
        }
    }

    pub fn take_live(&mut self) {
        if self.core.set_programme_source(ProgrammeSource::Scene) {
            self.submit_render_state();
        }
        let now = self.now();
        match self.core.take_preview_live(now) {
            Some(result) => {
                if result.transition_started {
                    self.set_ok(format!(
                        "{} started: '{}' to '{}' ({} ms).",
                        result.kind.label(),
                        result.from_scene_name,
                        result.to_scene_name,
                        self.core
                            .active_transition()
                            .map(|active| active.duration_ms)
                            .unwrap_or(result.duration_ms)
                    ));
                } else {
                    self.set_ok(format!("Cut programme to '{}'.", result.to_scene_name));
                }
            }
            None => self.set_ok(
                "Preview already matches Programme. Select another scene in Preview first.",
            ),
        }
        self.submit_render_state();
    }

    // ----- Audio ---------------------------------------------------------------

    pub fn set_audio_source(&mut self, source: AudioSourceSetting) {
        let now = self.now();
        self.core.set_audio_source(source, now);
        self.persist_audio_settings();
    }

    pub fn set_microphone_gain(&mut self, gain: f32) {
        let now = self.now();
        self.core.set_microphone_gain(gain, now);
        self.persist_audio_settings();
    }

    pub fn set_microphone_muted(&mut self, muted: bool) {
        let now = self.now();
        self.core.set_microphone_muted(muted, now);
        self.persist_audio_settings();
    }

    pub fn set_scene_gain(&mut self, gain: f32) {
        let now = self.now();
        self.core.set_scene_gain(gain, now);
        self.persist_audio_settings();
    }

    pub fn set_scene_muted(&mut self, muted: bool) {
        let now = self.now();
        self.core.set_scene_muted(muted, now);
        self.persist_audio_settings();
    }

    pub fn set_audio_delay(&mut self, delay_ms: u32) {
        let now = self.now();
        self.core.set_audio_delay_ms(i64::from(delay_ms), now);
        self.persist_audio_settings();
    }

    pub fn set_audio_monitor_volume(&mut self, volume: f32) {
        let now = self.now();
        self.core.set_audio_monitor_volume(volume, now);
        self.persist_audio_settings();
    }

    pub fn set_output_encoder(&mut self, encoder: EncoderKind) {
        let now = self.now();
        let mut settings = self.core.output_settings().clone();
        settings.encoder = encoder;
        match self.core.set_output_settings(settings, now) {
            Ok(_) => {
                self.output_draft = OutputDraft::from_settings(self.core.output_settings());
                self.persist_output_settings();
            }
            Err(error) => self.set_error(error.to_string()),
        }
    }

    pub fn select_audio_input_device(&mut self, device_id: &str) {
        let now = self.now();
        self.core.select_audio_input_device(device_id, now);
        self.persist_audio_settings();
        self.submit_render_state();
    }

    pub fn refresh_media_devices(&mut self) {
        let now = self.now();
        self.core.refresh_media_devices(now);
        let catalog = self.core.media_device_catalog();
        self.set_ok(format!(
            "Devices refreshed: {} audio input(s), {} audio output(s), {} camera(s).",
            catalog.audio_inputs.len(),
            catalog.audio_outputs.len(),
            catalog.cameras.len()
        ));
    }

    pub fn toggle_audio_monitor(&mut self) {
        let now = self.now();
        let enabled = self.core.audio_monitor_settings().enabled;
        self.core.set_audio_monitor_enabled(!enabled, now);
        self.persist_audio_settings();
    }

    pub fn select_audio_monitor_device(&mut self, device_id: &str) {
        let now = self.now();
        self.core.select_audio_monitor_device(device_id, now);
        self.persist_audio_settings();
    }

    pub fn media_play(&mut self, element_id: &str) {
        let now = self.now();
        if let Err(error) = self.core.media_play_element(element_id, now) {
            self.set_error(error);
        }
    }

    pub fn media_pause(&mut self, element_id: &str) {
        let now = self.now();
        if let Err(error) = self.core.media_pause_element(element_id, now) {
            self.set_error(error);
        }
    }

    pub fn media_stop(&mut self, element_id: &str) {
        let now = self.now();
        if let Err(error) = self.core.media_stop_element(element_id, now) {
            self.set_error(error);
        }
    }

    pub fn media_restart_element(&mut self, element_id: &str) {
        let now = self.now();
        if let Err(error) = self.core.media_seek_element(element_id, 0, now) {
            self.set_error(error);
            return;
        }
        if let Err(error) = self.core.media_play_element(element_id, now) {
            self.set_error(error);
        }
    }

    pub fn media_seek_element_by(&mut self, element_id: &str, delta_ms: i64) {
        let now = self.now();
        let position = self
            .core
            .media_playback_for_element(element_id)
            .map(|snapshot| snapshot.position_ms)
            .unwrap_or(0);
        let next = if delta_ms < 0 {
            position.saturating_sub(delta_ms.unsigned_abs())
        } else {
            position.saturating_add(delta_ms as u64)
        };
        if let Err(error) = self.core.media_seek_element(element_id, next, now) {
            self.set_error(error);
        }
    }

    pub fn media_toggle_loop_element(&mut self, element_id: &str) {
        let now = self.now();
        let next = !self
            .core
            .media_playback_for_element(element_id)
            .is_some_and(|snapshot| snapshot.loop_playback);
        if let Err(error) = self.core.media_set_loop_element(element_id, next, now) {
            self.set_error(error);
        }
    }

    pub fn media_set_rate_element(&mut self, element_id: &str, rate: f32) {
        let now = self.now();
        if let Err(error) = self.core.media_set_rate_element(element_id, rate, now) {
            self.set_error(error);
        }
    }

    // ----- Media library, backgrounds and live transport --------------------

    /// Decode a local image (or generated video thumbnail) for GPUI tiles,
    /// caching a bounded thumbnail-sized image.
    pub fn media_cache_image(&mut self, path: &str) -> Option<Arc<RenderImage>> {
        let path = path.trim();
        if path.is_empty() {
            return None;
        }
        if let Some(image) = self.media_cache.get(path) {
            return Some(image.clone());
        }
        let decoded = image::open(path).ok()?;
        let thumbnail = decoded.thumbnail(960, 540).to_rgba8();
        let (width, height) = thumbnail.dimensions();
        let image = crate::ui::widgets::raw_frame_image(width, height, thumbnail.as_raw()).ok()?;
        if self.media_cache.len() >= 192 {
            self.media_cache.clear();
        }
        self.media_cache.insert(path.to_owned(), image.clone());
        Some(image)
    }

    /// Copy selected files into the native media vault and add them to the
    /// workspace media library with the correct Backgrounds/Media shelf.
    pub fn import_media_files(&mut self, paths: &[std::path::PathBuf], background_mode: bool) {
        let Some(services) = self.services.as_ref() else {
            self.set_error("Application core is unavailable.");
            return;
        };
        let media_dir = services.data_dir().join("media");
        if let Err(error) = std::fs::create_dir_all(&media_dir) {
            self.set_error(format!("Could not create media vault: {error}"));
            return;
        }
        let thumb_dir = media_dir.join("thumbs");
        let _ = std::fs::create_dir_all(&thumb_dir);
        let mut imported = 0usize;
        for path in paths {
            let id = content::presentation::new_id("vault");
            let extension = path
                .extension()
                .and_then(|ext| ext.to_str())
                .unwrap_or("bin")
                .to_ascii_lowercase();
            let target = media_dir.join(format!("{id}.{extension}"));
            if let Err(error) = std::fs::copy(path, &target) {
                self.set_error(format!("Could not import {}: {error}", path.display()));
                continue;
            }
            let source_text = path.to_string_lossy().to_string();
            let kind = content::infer_media_kind(&source_text);
            let name = path
                .file_stem()
                .and_then(|stem| stem.to_str())
                .filter(|stem| !stem.trim().is_empty())
                .unwrap_or("Media")
                .to_owned();
            let category = content::MediaCategory::from_usage(kind, background_mode);
            let mut asset = content::MediaAsset::new(
                id.clone(),
                name,
                kind,
                target.to_string_lossy().to_string(),
                category,
            );
            if kind == content::MediaAssetKind::Video {
                let thumbnail = thumb_dir.join(format!("{id}.jpg"));
                let status = std::process::Command::new("ffmpeg")
                    .args([
                        "-y",
                        "-hide_banner",
                        "-loglevel",
                        "error",
                        "-ss",
                        "0.4",
                        "-i",
                    ])
                    .arg(path)
                    .args(["-frames:v", "1", "-vf", "scale=480:-2"])
                    .arg(&thumbnail)
                    .status();
                if status.is_ok_and(|status| status.success()) {
                    asset.thumbnail = Some(thumbnail.to_string_lossy().to_string());
                }
            }
            self.dispatch_content(ContentAction::InstallMediaAsset { asset });
            imported += 1;
        }
        if imported > 0 {
            self.set_ok(format!(
                "Added {imported} media item{} to the {} shelf.",
                if imported == 1 { "" } else { "s" },
                if background_mode { "Backgrounds" } else { "Media" }
            ));
        }
    }

    pub fn apply_media_background(
        &mut self,
        asset: &content::MediaAsset,
        scope: BackgroundTargetScope,
    ) {
        let layer = content::MediaBackground::from_asset(asset);
        match scope {
            BackgroundTargetScope::Global => {
                self.dispatch_content(ContentAction::SetGlobalBackground {
                    background: Some(layer),
                });
            }
            BackgroundTargetScope::Item => {
                self.dispatch_content(ContentAction::SetServiceItemBackground {
                    item_id: None,
                    background: Some(layer),
                });
            }
            BackgroundTargetScope::Slide => {
                self.dispatch_content(ContentAction::SetSlideMediaBackground {
                    slide_id: None,
                    background: Some(layer),
                });
            }
        }
    }

    pub fn apply_media_background_to_slide(
        &mut self,
        asset: &content::MediaAsset,
        slide_id: &str,
    ) {
        self.dispatch_content(ContentAction::SetSlideMediaBackground {
            slide_id: Some(slide_id.to_owned()),
            background: Some(content::MediaBackground::from_asset(asset)),
        });
    }

    pub fn present_media_asset(&mut self, asset_id: &str) {
        self.dispatch_content(ContentAction::AddMediaAssetToService {
            asset_id: asset_id.to_owned(),
            after_item_id: None,
            go_live: true,
        });
    }

    pub fn media_transport_play_pause(&mut self) {
        let now = self.now();
        let playing = self
            .core
            .studio_media_playback()
            .is_some_and(|snapshot| snapshot.state == broadcast_core::media::PlaybackState::Playing);
        let result = if playing {
            self.core.studio_media_pause(now)
        } else {
            self.core.studio_media_play(now)
        };
        if let Err(error) = result {
            self.set_error(error);
        }
    }

    pub fn media_transport_restart(&mut self) {
        let now = self.now();
        if let Err(error) = self.core.studio_media_restart(now) {
            self.set_error(error);
        }
    }

    pub fn media_transport_stop_and_clear(&mut self) {
        let now = self.now();
        let _ = self.core.studio_media_stop(now);
        self.dispatch_content(ContentAction::ProgramClear { cleared: true });
    }

    pub fn media_transport_seek(&mut self, position_ms: u64) {
        let now = self.now();
        if let Err(error) = self.core.studio_media_seek(position_ms, now) {
            self.set_error(error);
        }
    }

    pub fn media_transport_skip(&mut self, delta_ms: i64) {
        let snapshot = self.core.studio_media_playback();
        let current = snapshot.as_ref().map(|s| s.position_ms).unwrap_or(0);
        let duration = snapshot.as_ref().map(|s| s.duration_ms).unwrap_or(0);
        let next = if delta_ms < 0 {
            current.saturating_sub(delta_ms.unsigned_abs())
        } else {
            let next = current.saturating_add(delta_ms as u64);
            if duration > 0 { next.min(duration) } else { next }
        };
        self.media_transport_seek(next);
    }

    pub fn media_transport_toggle_loop(&mut self) {
        let current = self
            .core
            .studio_media_playback()
            .is_some_and(|snapshot| snapshot.loop_playback);
        let next = !current;
        if let Err(error) = self.core.studio_media_set_loop(next) {
            self.set_error(error);
        }
        if next {
            self.media_end_behavior = MediaEndBehavior::Loop;
        } else if self.media_end_behavior == MediaEndBehavior::Loop {
            self.media_end_behavior = MediaEndBehavior::Clear;
        }
    }

    pub fn set_media_end_behavior(&mut self, behavior: MediaEndBehavior) {
        self.media_end_behavior = behavior;
        self.media_end_handled_for = None;
        let loop_playback = behavior == MediaEndBehavior::Loop;
        if let Err(error) = self.core.studio_media_set_loop(loop_playback) {
            // No active media session yet; the next playback inherits the
            // configured loop behavior through the transport state.
            let _ = error;
        }
    }

    pub fn set_media_rate(&mut self, rate: f32) {
        let now = self.now();
        if let Err(error) = self.core.studio_media_set_rate(rate, now) {
            let _ = error;
        }
    }

    pub fn set_media_volume(&mut self, volume: f32) {
        let now = self.now();
        let volume = volume.clamp(0.0, 1.0);
        self.media_volume = if volume > 0.0 { volume } else { self.media_volume };
        self.media_muted = volume <= 0.0;
        if let Err(error) = self.core.studio_media_set_volume(volume, now) {
            let _ = error;
        }
    }

    pub fn toggle_media_mute(&mut self) {
        let now = self.now();
        if self.media_muted {
            self.media_muted = false;
            let volume = if self.media_volume > 0.0 {
                self.media_volume
            } else {
                0.8
            };
            self.media_volume = volume;
            if let Err(error) = self.core.studio_media_set_volume(volume, now) {
                let _ = error;
            }
        } else {
            self.media_muted = true;
            if let Err(error) = self.core.studio_media_set_volume(0.0, now) {
                let _ = error;
            }
        }
    }

    /// Handle live media end behavior. Returns true when UI state changed.
    pub fn tick_media_transport(&mut self, _now: u64) -> bool {
        let Some(services) = self.services.as_ref() else {
            return false;
        };
        let content = services.content();
        let slide = content.runtime.program_slide();
        let effective = content::resolve_effective_background(
            slide,
            content.runtime.program_theme(),
            content.runtime.program_item_background(),
            content.runtime.global_background(),
        );
        let active_key = slide.and_then(|slide| {
            effective
                .as_ref()
                .filter(|background| background.is_video() && background.is_pure_media)
                .map(|_| slide.id.clone())
        });
        let Some(active_key) = active_key else {
            self.media_end_handled_for = None;
            return false;
        };
        let Some(snapshot) = self.core.studio_media_playback() else {
            return false;
        };
        if snapshot.state != broadcast_core::media::PlaybackState::Ended {
            if self.media_end_handled_for.as_deref() == Some(active_key.as_str()) {
                self.media_end_handled_for = None;
            }
            return false;
        }
        if self.media_end_handled_for.as_deref() == Some(active_key.as_str()) {
            return false;
        }
        match self.media_end_behavior {
            MediaEndBehavior::Loop => {
                self.media_end_handled_for = Some(active_key);
                if self.core.studio_media_restart(_now).is_ok() {
                    self.media_end_handled_for = None;
                }
                true
            }
            MediaEndBehavior::Hold => {
                self.media_end_handled_for = Some(active_key);
                false
            }
            MediaEndBehavior::Clear => {
                self.media_end_handled_for = Some(active_key);
                self.dispatch_content(ContentAction::ProgramClear { cleared: true });
                true
            }
            MediaEndBehavior::Logo => {
                self.media_end_handled_for = Some(active_key);
                self.dispatch_content(ContentAction::ProgramLogo { logo: true });
                true
            }
        }
    }

    // ----- Session, streaming & recording ------------------------------------

    pub fn start_stream(&mut self) {
        let now = self.now();
        match self.core.start_broadcast_streaming(now) {
            Ok(()) => {
                self.set_ok("Streaming requested for enabled destinations.");
                self.submit_render_state();
            }
            Err(error) => self.set_error(error.to_string()),
        }
    }

    pub fn stop_stream(&mut self) {
        let now = self.now();
        match self.core.stop_broadcast_streaming(now) {
            Ok(()) => {
                self.set_ok("Streaming stop requested; destinations are closing.");
            }
            Err(error) => self.set_error(error.to_string()),
        }
    }

    pub fn toggle_destination_enabled(&mut self, id: &str) {
        let now = self.now();
        let Some(mut destination) = self.core.outputs().destination(id).cloned() else {
            self.set_error("That destination no longer exists.");
            return;
        };
        destination.enabled = !destination.enabled;
        match self.core.update_destination(destination.clone(), now) {
            Ok(()) => self.set_ok(format!(
                "Destination '{}' {}.",
                destination.name,
                if destination.enabled {
                    "enabled"
                } else {
                    "disabled"
                }
            )),
            Err(error) => self.set_error(error.to_string()),
        }
    }

    pub fn start_recording(&mut self) {
        let now = self.now();
        match self.core.start_broadcast_recording(now) {
            Ok(()) => {
                self.set_ok("Recording requested; the FFmpeg muxer is starting.");
                self.submit_render_state();
            }
            Err(error) => self.set_error(error.to_string()),
        }
    }

    pub fn stop_recording(&mut self) {
        let now = self.now();
        match self.core.stop_broadcast_recording(now) {
            Ok(()) => self.set_ok("Recording stop requested; finalizing container."),
            Err(error) => self.set_error(error.to_string()),
        }
    }

    // ----- Outputs & destinations --------------------------------------------

    pub fn apply_output_settings(&mut self) {
        let now = self.now();
        self.output_error = None;
        match self.output_draft.build() {
            Err(error) => {
                self.set_error(error.to_string());
                self.output_error = Some(error);
            }
            Ok(settings) => match self.core.set_output_settings(settings, now) {
                Ok(validated) => {
                    self.output_draft = OutputDraft::from_settings(self.core.output_settings());
                    self.output_error = None;
                    let mut message = format!(
                        "Output settings applied: {} at {} fps, {} kbps, {}.",
                        validated.resolution,
                        validated.fps,
                        validated.bitrate_kbps,
                        self.core.output_settings().encoder.label()
                    );
                    if validated.non_standard_fps {
                        message.push_str(" Non-standard frame rate.");
                    }
                    self.persist_output_settings();
                    self.set_ok(message);
                }
                Err(error) => {
                    self.output_error = Some(error.clone());
                    self.set_error(error.to_string());
                }
            },
        }
    }

    pub fn revert_output_settings(&mut self) {
        self.output_draft = OutputDraft::from_settings(self.core.output_settings());
        self.output_error = None;
        self.clear_notice();
    }

    pub fn begin_new_destination(&mut self) {
        self.destination_draft = Some(DestinationDraft::new_draft());
        self.destination_error = None;
        self.clear_notice();
    }

    pub fn begin_edit_destination(&mut self, id: &str) {
        let Some(destination) = self.core.outputs().destination(id) else {
            self.set_error("That destination no longer exists.");
            return;
        };
        self.destination_draft = Some(DestinationDraft::from_destination(destination));
        self.destination_error = None;
        self.clear_notice();
    }

    pub fn cancel_destination_draft(&mut self) {
        self.destination_draft = None;
        self.destination_error = None;
        self.clear_notice();
    }

    pub fn save_destination_draft(&mut self) {
        let now = self.now();
        let Some(draft) = self.destination_draft.clone() else {
            return;
        };
        let destination = match draft.to_destination() {
            Ok(destination) => destination,
            Err(message) => {
                let error = ConfigError::new("destination_video", message);
                self.destination_error = Some(error.clone());
                self.set_error(error.to_string());
                return;
            }
        };
        self.destination_error = None;
        let result = if draft.id.is_some() {
            self.core.update_destination(destination, now).map(|()| ())
        } else {
            self.core.add_destination(destination, now).map(|_id| ())
        };
        match result {
            Ok(()) => {
                let name = draft.name.trim().to_string();
                self.destination_draft = None;
                if self.screen == Screen::Outputs {
                    self.set_ok(format!("Saved destination '{name}'."));
                }
            }
            Err(error) => {
                self.destination_error = Some(error.clone());
                self.set_error(error.to_string());
            }
        }
    }

    pub fn select_destination(&mut self, id: &str) {
        let now = self.now();
        if let Err(error) = self.core.select_destination(id, now) {
            self.set_error(error.to_string());
        } else {
            self.clear_notice();
        }
    }

    pub fn remove_destination(&mut self, id: &str) {
        let now = self.now();
        if let Err(error) = self.core.remove_destination(id, now) {
            self.set_error(error.to_string());
            return;
        }
        if self
            .destination_draft
            .as_ref()
            .and_then(|draft| draft.id.as_deref())
            == Some(id)
        {
            self.destination_draft = None;
            self.destination_error = None;
        }
    }

    pub fn refresh_diagnostics(&mut self) {
        let now = self.now();
        let _ = self.core.diagnostics_snapshot(now);
        self.clear_notice();
    }

    pub fn clear_diagnostics(&mut self) {
        let now = self.now();
        self.core.clear_diagnostics(now);
    }

    // ----- Element edits (scene editor) --------------------------------------

    pub fn set_layer_visible(&mut self, scene_id: &str, element_id: &str, visible: bool) {
        let now = self.now();
        self.core
            .set_element_visible(scene_id, element_id, visible, now);
    }

    pub fn set_layer_locked(&mut self, scene_id: &str, element_id: &str, locked: bool) {
        let now = self.now();
        if locked {
            self.canvas_drag = None;
        }
        self.core
            .set_element_locked(scene_id, element_id, locked, now);
    }

    pub fn move_layer(&mut self, scene_id: &str, element_id: &str, forward: bool) {
        let now = self.now();
        if !self
            .core
            .reorder_element(scene_id, element_id, forward, now)
        {
            self.set_error(if forward {
                "That layer is already at the top of the stack."
            } else {
                "That layer is already at the bottom of the stack."
            });
        }
    }

    pub fn remove_layer(&mut self, scene_id: &str, element_id: &str) {
        let now = self.now();
        if self.core.remove_element(scene_id, element_id, now) {
            if self.selected_element_id.as_deref() == Some(element_id) {
                self.selected_element_id = None;
            }
            self.ensure_editor_state();
        } else {
            self.set_error("That layer no longer exists.");
        }
    }

    pub fn add_layer(&mut self, kind: ElementKind) {
        let Some(scene_id) = self.editor_scene_id.clone() else {
            self.set_error("Open a scene first.");
            return;
        };
        let other_scene = self
            .core
            .library()
            .scenes
            .iter()
            .find(|scene| scene.id != scene_id)
            .map(|scene| scene.id.clone())
            .unwrap_or_default();
        let element = match kind {
            ElementKind::Text => SceneElement::Text(create_text_element(|text| {
                text.base.name = "Text".into();
                text.content = "New text".into();
                text.base.frame = SceneFrame::new(660.0, 440.0, 600.0, 160.0);
            })),
            ElementKind::Image => SceneElement::Image(create_image_element(|image| {
                image.base.name = "Image".into();
                image.src = "asset://mock-image".into();
            })),
            ElementKind::Shape => SceneElement::Shape(create_shape_element(|shape| {
                shape.base.name = "Shape".into();
            })),
            ElementKind::Camera => {
                let device = self
                    .core
                    .media_device_catalog()
                    .cameras
                    .first()
                    .map(|camera| camera.id.clone())
                    .unwrap_or_default();
                SceneElement::Camera(create_camera_element(|camera| {
                    camera.device_id = device;
                }))
            }
            ElementKind::Display => create_capture_element(ElementKind::Display, |capture| {
                capture.source_id = "mock-display-1".into();
                capture.base.name = "Display capture".into();
            }),
            ElementKind::Window => create_capture_element(ElementKind::Window, |capture| {
                capture.source_id = "mock-window-1".into();
                capture.base.name = "Window capture".into();
            }),
            ElementKind::VideoDevice => {
                let device_id = self
                    .core
                    .media_device_catalog()
                    .cameras
                    .first()
                    .map(|camera| camera.id.clone())
                    .unwrap_or_default();
                SceneElement::VideoDevice(create_video_device_element(|device| {
                    device.device_id = device_id;
                }))
            }
            ElementKind::AudioInput => {
                let device_id = self
                    .core
                    .media_device_catalog()
                    .audio_inputs
                    .first()
                    .map(|device| device.id.clone())
                    .unwrap_or_default();
                SceneElement::AudioInput(create_audio_input_element(|input| {
                    input.device_id = device_id;
                    // Audio inputs carry no pixels; `visible` is their on-air
                    // gate in the activation graph, so new ones start enabled.
                    input.base.visible = true;
                }))
            }
            ElementKind::Media => SceneElement::Media(create_media_element(|media| {
                media.base.name = "Media".into();
                media.src = String::new();
            })),
            ElementKind::Scene => SceneElement::Scene(create_scene_source_element(|source| {
                source.base.name = "Nested scene".into();
                source.scene_id = other_scene.clone();
            })),
            ElementKind::Browser => SceneElement::Browser(create_browser_element(|browser| {
                browser.base.name = "Browser".into();
                browser.url = "https://example.invalid".into();
            })),
            ElementKind::Presentation => {
                SceneElement::Presentation(create_presentation_element(|presentation| {
                    presentation.base.name = "Presentation".into();
                }))
            }
        };
        self.insert_layer(scene_id, element);
    }

    pub fn add_ndi_layer(&mut self) {
        let Some(scene_id) = self.editor_scene_id.clone() else {
            return;
        };
        let element = SceneElement::Browser(create_ndi_element("Mock NDI source", |browser| {
            browser.base.name = "NDI source".into();
        }));
        self.insert_layer(scene_id, element);
    }

    pub fn add_ndi_source_layer(&mut self, source_name: &str) {
        let scene_id = self
            .editor_scene_id
            .clone()
            .or_else(|| Some(self.core.library().active_scene_id.clone()));
        let Some(scene_id) = scene_id else {
            self.set_error("Open or create a scene first.");
            return;
        };
        let name = source_name.to_string();
        let element = SceneElement::Browser(create_ndi_element(source_name, move |browser| {
            browser.base.name = format!("NDI · {name}");
        }));
        self.insert_layer(scene_id, element);
        self.set_ok(format!("Added NDI source '{source_name}' to the scene."));
    }

    fn insert_layer(&mut self, scene_id: String, element: SceneElement) {
        let now = self.now();
        let kind = element.kind();
        let name = element.name().to_string();
        match self.core.add_element(&scene_id, element, now) {
            Some(id) => {
                self.selected_element_id = Some(id);
                self.clear_notice();
                let _ = (kind, name);
            }
            None => self.set_error("Could not add the layer to this scene."),
        }
    }

    // ----- Rendering -----------------------------------------------------------

    fn render_header(&self, cx: &mut Context<Self>) -> AnyElement {
        let mut tabs = div().flex().items_center().gap(px(4.));
        for screen in Screen::ALL {
            let selected = self.screen == screen;
            tabs = tabs.child(components::choice(
                format!("nav-{}", screen.label()),
                screen.label(),
                selected,
                cx.listener(move |this, _, _, cx| this.go_to(screen, cx)),
            ));
        }
        let broadcast = self.core.broadcast_snapshot();
        let legacy_phase = self.core.session().phase;
        let (status_label, tone) = match broadcast.phase {
            BroadcastSessionPhase::Active if broadcast.streaming_active() => {
                ("Streaming", Tone::Live)
            }
            BroadcastSessionPhase::Active if broadcast.recording_active() => {
                ("Recording", Tone::Warning)
            }
            BroadcastSessionPhase::Starting => ("Starting", Tone::Warning),
            BroadcastSessionPhase::Stopping => ("Stopping", Tone::Warning),
            BroadcastSessionPhase::Failed => ("Broadcast error", Tone::Live),
            _ => {
                let _ = legacy_phase;
                ("Idle", Tone::Neutral)
            }
        };
        div()
            .flex()
            .flex_none()
            .items_center()
            .justify_between()
            .h(px(t::HEADER_H))
            .px(px(t::GAP_3))
            .bg(rgb(t::card()))
            .border_b_1()
            .border_color(rgb(t::border()))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(t::GAP_3))
                    .child(components::btn(
                        "workspace-studio",
                        "Studio",
                        BtnKind::Secondary,
                        cx.listener(|this, _, _, cx| this.close_workspace(cx)),
                    ))
                    .child(
                        div()
                            .text_size(px(t::TEXT_BASE))
                            .font_weight(t::WEIGHT_SEMIBOLD)
                            .text_color(rgb(t::fg()))
                            .child("Live Psalms"),
                    )
                    .child(tabs),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(t::GAP_2))
                    .child(components::meta("Native workspace · unified shell + engine"))
                    .child(components::badge(status_label, tone)),
            )
            .into_any_element()
    }

    fn render_notice(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let notice = self.notice.as_ref()?;
        let (fg, bg) = match notice.tone {
            NoticeTone::Success => (t::success(), t::success_bg()),
            NoticeTone::Warning => (t::warning(), t::warning_bg()),
            NoticeTone::Error => (t::live(), t::live_bg()),
        };
        Some(
            div()
                .flex()
                .flex_none()
                .items_center()
                .justify_between()
                .gap(px(t::GAP_2))
                .min_h(px(34.))
                .px(px(t::GAP_3))
                .py(px(6.))
                .bg(rgba(bg))
                .border_b_1()
                .border_color(rgb(t::border()))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .text_size(px(t::TEXT_SM))
                        .text_color(rgb(fg))
                        .text_ellipsis()
                        .child(notice.text.clone()),
                )
                .child(components::btn(
                    "notice-dismiss",
                    "Dismiss",
                    BtnKind::Ghost,
                    cx.listener(|this, _, _, cx| {
                        this.clear_notice();
                        cx.notify();
                    }),
                ))
                .into_any_element(),
        )
    }
}

fn clamp_boundary(value: &str, mut index: usize) -> usize {
    index = index.min(value.len());
    while index > 0 && !value.is_char_boundary(index) {
        index -= 1;
    }
    index
}

fn prev_boundary(value: &str, index: usize) -> usize {
    let index = clamp_boundary(value, index);
    value[..index]
        .chars()
        .next_back()
        .map(|ch| index - ch.len_utf8())
        .unwrap_or(0)
}

fn next_boundary(value: &str, index: usize) -> usize {
    let index = clamp_boundary(value, index);
    value[index..]
        .chars()
        .next()
        .map(|ch| index + ch.len_utf8())
        .unwrap_or(value.len())
}

fn word_left(value: &str, index: usize) -> usize {
    let mut i = clamp_boundary(value, index);
    while i > 0 {
        let prev = prev_boundary(value, i);
        if !value[prev..i].chars().all(char::is_whitespace) {
            break;
        }
        i = prev;
    }
    while i > 0 {
        let prev = prev_boundary(value, i);
        let ch = value[prev..i].chars().next().unwrap_or(' ');
        if ch.is_alphanumeric() || ch == '_' {
            i = prev;
        } else {
            break;
        }
    }
    i
}

fn word_right(value: &str, index: usize) -> usize {
    let mut i = clamp_boundary(value, index);
    while i < value.len() {
        let next = next_boundary(value, i);
        let ch = value[i..next].chars().next().unwrap_or(' ');
        if !ch.is_alphanumeric() && ch != '_' {
            break;
        }
        i = next;
    }
    while i < value.len() {
        let next = next_boundary(value, i);
        let ch = value[i..next].chars().next().unwrap_or(' ');
        if ch.is_whitespace() {
            i = next;
        } else {
            break;
        }
    }
    i
}

fn edit_selection(edit: &InlineEdit) -> Option<(usize, usize)> {
    let anchor = edit.anchor?;
    if anchor == edit.cursor {
        return None;
    }
    Some((
        clamp_boundary(&edit.value, anchor.min(edit.cursor)),
        clamp_boundary(&edit.value, anchor.max(edit.cursor)),
    ))
}

fn set_edit_cursor(edit: &mut InlineEdit, target: usize, extend: bool) {
    let target = clamp_boundary(&edit.value, target);
    if extend {
        if edit.anchor.is_none() {
            edit.anchor = Some(edit.cursor);
        }
        edit.cursor = target;
        if edit.anchor == Some(target) {
            edit.anchor = None;
        }
    } else {
        edit.anchor = None;
        edit.cursor = target;
    }
}

fn move_edit_cursor(edit: &mut InlineEdit, target: usize, extend: bool) {
    if !extend {
        if let Some((start, end)) = edit_selection(edit) {
            let collapsed = if target < edit.cursor {
                start
            } else if target > edit.cursor {
                end
            } else {
                start
            };
            edit.anchor = None;
            edit.cursor = collapsed;
            return;
        }
    }
    set_edit_cursor(edit, target, extend);
}

fn insert_into_edit(edit: &mut InlineEdit, text: &str) -> bool {
    if text.is_empty() {
        return false;
    }
    let (start, end) = edit_selection(edit).unwrap_or((edit.cursor, edit.cursor));
    edit.value.replace_range(start..end, text);
    edit.cursor = start + text.len();
    edit.anchor = None;
    true
}

fn sanitize_multiline(text: &str) -> String {
    text.replace("\r\n", "\n").replace('\r', "\n")
}

fn move_edit_line(edit: &mut InlineEdit, delta: i32, extend: bool) {
    let value = &edit.value;
    let line_start = value[..edit.cursor].rfind('\n').map_or(0, |index| index + 1);
    let column = edit.cursor - line_start;
    let target_start = if delta < 0 {
        if line_start == 0 {
            return;
        }
        let previous_end = line_start - 1;
        value[..previous_end].rfind('\n').map_or(0, |index| index + 1)
    } else {
        let Some(next_nl) = value[edit.cursor..].find('\n') else {
            return;
        };
        edit.cursor + next_nl + 1
    };
    let target_end = value[target_start..]
        .find('\n')
        .map_or(value.len(), |offset| target_start + offset);
    let target = (target_start + column).min(target_end);
    set_edit_cursor(edit, target, extend);
}

fn sanitize_single_line(text: &str) -> String {
    text.chars()
        .map(|ch| match ch {
            '\n' | '\r' | '\t' => ' ',
            other => other,
        })
        .collect()
}

impl Render for BroadcastApp {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let focus_root = |inner: AnyElement, app: &Self, cx: &mut Context<Self>| {
            div()
                .track_focus(&app.edit_focus)
                .on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                    this.on_key_down(event, window, cx)
                }))
                .size_full()
                .overflow_hidden()
                .child(inner)
        };
        if self.workspace_overlay.is_none() {
            let viewport_width = window.viewport_size().width.as_f32();
            let shell = shell::render(self, viewport_width, cx);
            return focus_root(shell, self, cx).into_any_element();
        }
        if self.screen == Screen::Editor {
            self.ensure_editor_state();
        }
        let content: AnyElement = match self.screen {
            Screen::Broadcast => ui::broadcast::render(self, cx),
            Screen::Editor => ui::editor::render(self, cx),
            Screen::Outputs => ui::outputs::render(self, cx),
            Screen::Network => ui::network::render(self, cx),
            Screen::Diagnostics => ui::diagnostics::render(self, cx),
        };
        let mut root = div()
            .flex()
            .flex_col()
            .size_full()
            .font_family("Inter")
            .bg(rgb(t::bg()))
            .text_color(rgb(t::fg()))
            .text_size(px(t::TEXT_SM))
            .overflow_hidden()
            .child(self.render_header(cx));
        if let Some(notice) = self.render_notice(cx) {
            root = root.child(notice);
        }
        root = root.child(content);
        focus_root(root.into_any_element(), self, cx).into_any_element()
    }
}
