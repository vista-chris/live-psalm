//! Broadcast core orchestration.
//!
//! Owns the scene library, Preview/Programme routing, transition state,
//! compositor backend, activation graph, audio configuration, output/session
//! state, diagnostics and mock adapters. The GPUI app is a thin view over this
//! type; every behaviour covered by tests can be exercised without GPUI.

use std::collections::{HashMap, HashSet};
use std::time::Instant;

use serde::{Deserialize, Serialize};
use tokio::sync::broadcast;

use crate::activation::{ActivationSnapshot, SceneActivationGraph, collect_visible_elements};
use crate::audio::{
    AudioChannel, AudioChannelKind, AudioConfig, AudioInputStatus, AudioMixer, AudioSourceSetting, MixLevels,
    ResolvedAudioInput, clamp_audio_delay_ms,
};
use crate::broadcast_engine::{
    BroadcastEngine, BroadcastEngineConfig, BroadcastSnapshot, ProgrammeInputHub,
    ProgrammeVideoFrame,
};
use crate::compositor::{
    BackgroundPlan, ComposedFrame, CompositionOptions, CompositionPlan, CompositorBackend,
    CompositorDiagnostics, CompositorError, FrameData, RenderRequest, RenderWarning,
    SlideBindings, SourceSnapshot, SurfaceKind, TransitionOverlay,
};
use crate::config::{
    ConfigError, Destination, OutputSettings, ValidatedStreamSettings, normalize_stream_settings,
    parse_resolution,
};
use crate::diagnostics::{DiagnosticSeverity, Diagnostics, DiagnosticsSnapshot, RuntimeTelemetry};
use crate::frame_output::{
    BoundedFrameQueue, ColorSpaceInfo, FrameMetadata, FramePixels, FrameQueueStats, OutputFrame,
    PixelFormat,
};
use crate::library::SceneLibrary;
use crate::media::{
    AudioChannelRequirement, AudioChannelSource, AudioEngineSettings, AudioMonitorSettings,
    MediaDeviceCatalog, MediaDiagnostics, MediaEngine, MediaFrameStore, MediaPlatform,
    MediaPlaybackSnapshot, MediaRequirements, NativePlatform, NdiReceiveConfig, VideoSourceKind,
    VideoSourceRequirement,
};
use crate::mock::{MOCK_ADAPTERS_NOTE, MockDeviceCatalog};
use crate::network::{
    ClientKind, NdiSummary, NetworkCommand, NetworkConfig, NetworkLinks, NetworkServer,
    NetworkSnapshot, PROTOCOL, PROTOCOL_VERSION, PendingCommand, RemoteState, StageState,
};
use crate::output::{DestinationStatus, OutputManager, RecordingState, RecordingStatus};
use crate::render::SoftwareBackend;
use crate::scene::model::create_scene as make_blank_scene;
use crate::scene::model::{
    BackgroundKind, SceneDocument, SceneElement, TransitionKind, TransitionSettings, now_millis,
};
use crate::studio::{ProgrammeSource, StudioOutputState, StudioSurface, StudioTransition};
use crate::transition::{ActiveTransition, TransitionController, clamp_transition_duration_ms};
use crate::transport::OutputTransport;

/// The two live compositor surfaces. They are routed independently.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Surface {
    Preview,
    Programme,
}

impl Surface {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Preview => "preview",
            Self::Programme => "programme",
        }
    }

    pub fn title(self) -> &'static str {
        match self {
            Self::Preview => "Preview",
            Self::Programme => "Programme",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BroadcastSettings {
    pub transition: TransitionSettings,
}

impl Default for BroadcastSettings {
    fn default() -> Self {
        Self {
            transition: TransitionSettings::default(),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SessionPhase {
    Offline,
    Connecting,
    Live,
    Reconnecting,
    Ended,
    Error,
}

impl SessionPhase {
    pub fn label(self) -> &'static str {
        match self {
            Self::Offline => "Offline",
            Self::Connecting => "Connecting",
            Self::Live => "Live",
            Self::Reconnecting => "Reconnecting",
            Self::Ended => "Ended",
            Self::Error => "Error",
        }
    }

    pub fn is_active(self) -> bool {
        matches!(self, Self::Connecting | Self::Live | Self::Reconnecting)
    }

    pub fn is_live(self) -> bool {
        self == Self::Live
    }
}

/// Broadcast session state machine. Mirrors the states exposed by
/// `src/services/streamStatus.ts` plus an explicit `Reconnecting` phase used
/// by stream recovery.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BroadcastSession {
    pub phase: SessionPhase,
    pub destination_id: Option<String>,
    pub started_at_ms: Option<u64>,
    pub live_since_ms: Option<u64>,
    pub ended_at_ms: Option<u64>,
    pub error: Option<String>,
}

impl Default for BroadcastSession {
    fn default() -> Self {
        Self {
            phase: SessionPhase::Offline,
            destination_id: None,
            started_at_ms: None,
            live_since_ms: None,
            ended_at_ms: None,
            error: None,
        }
    }
}

impl BroadcastSession {
    pub fn is_active(&self) -> bool {
        self.phase.is_active()
    }

    pub fn is_live(&self) -> bool {
        self.phase.is_live()
    }

    fn start_connecting(&mut self, now_ms: u64, destination_id: &str) -> Result<(), String> {
        if self.phase.is_active() {
            return Err("A broadcast session is already active.".into());
        }
        self.phase = SessionPhase::Connecting;
        self.destination_id = Some(destination_id.to_string());
        self.started_at_ms = Some(now_ms);
        self.live_since_ms = None;
        self.ended_at_ms = None;
        self.error = None;
        Ok(())
    }

    fn mark_live(&mut self, now_ms: u64) -> Result<String, String> {
        if !matches!(
            self.phase,
            SessionPhase::Connecting | SessionPhase::Reconnecting
        ) {
            return Err(format!(
                "Cannot go live from {}; connect first.",
                self.phase.label()
            ));
        }
        self.phase = SessionPhase::Live;
        if self.live_since_ms.is_none() {
            self.live_since_ms = Some(now_ms);
        }
        self.error = None;
        self.destination_id
            .clone()
            .ok_or_else(|| "No destination is attached to the session.".to_string())
    }

    fn connection_lost(&mut self, reason: &str) -> Result<String, String> {
        if self.phase != SessionPhase::Live {
            return Err("Connection can only be lost from a live session.".into());
        }
        self.phase = SessionPhase::Reconnecting;
        self.error = Some(reason.to_string());
        self.destination_id
            .clone()
            .ok_or_else(|| "No destination is attached to the session.".to_string())
    }

    fn reconnect(&mut self) -> Result<(), String> {
        if self.phase != SessionPhase::Reconnecting {
            return Err("Only a reconnecting session can reconnect.".into());
        }
        self.phase = SessionPhase::Live;
        self.error = None;
        Ok(())
    }

    fn stop(&mut self, now_ms: u64) -> Result<String, String> {
        if !self.phase.is_active() {
            return Err("No broadcast session is active.".into());
        }
        self.phase = SessionPhase::Ended;
        self.ended_at_ms = Some(now_ms);
        self.destination_id
            .clone()
            .ok_or_else(|| "No destination is attached to the session.".to_string())
    }

    fn fail(&mut self, message: &str, now_ms: u64) -> Result<String, String> {
        if !self.phase.is_active() {
            return Err("No broadcast session is active.".into());
        }
        self.phase = SessionPhase::Error;
        self.error = Some(message.to_string());
        self.ended_at_ms = Some(now_ms);
        self.destination_id
            .clone()
            .ok_or_else(|| "No destination is attached to the session.".to_string())
    }

    pub fn reset(&mut self) {
        if matches!(self.phase, SessionPhase::Ended | SessionPhase::Error) {
            self.phase = SessionPhase::Offline;
            self.destination_id = None;
            self.started_at_ms = None;
            self.live_since_ms = None;
            self.ended_at_ms = None;
            self.error = None;
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum BroadcastError {
    Config(ConfigError),
    InvalidState(String),
    Transport(String),
    Compositor(CompositorError),
}

impl std::fmt::Display for BroadcastError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Config(err) => write!(f, "{err}"),
            Self::InvalidState(message) => f.write_str(message),
            Self::Transport(message) => write!(f, "{message}"),
            Self::Compositor(err) => write!(f, "{err}"),
        }
    }
}

impl std::error::Error for BroadcastError {}

impl From<ConfigError> for BroadcastError {
    fn from(value: ConfigError) -> Self {
        Self::Config(value)
    }
}

impl From<CompositorError> for BroadcastError {
    fn from(value: CompositorError) -> Self {
        Self::Compositor(value)
    }
}

/// Events published on the Tokio broadcast channel so views/adapters can react
/// without polling every field.
#[derive(Clone, Debug, PartialEq)]
pub enum CoreEvent {
    LibraryChanged,
    PreviewChanged(String),
    ProgrammeChanged {
        scene_id: String,
        transition_started: bool,
    },
    TransitionCompleted,
    AudioChanged,
    OutputSettingsChanged,
    DestinationsChanged,
    SessionChanged(SessionPhase),
    RecordingChanged(RecordingStatus),
    DiagnosticsChanged,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TakeResult {
    pub from_scene_id: String,
    pub to_scene_id: String,
    pub from_scene_name: String,
    pub to_scene_name: String,
    pub kind: TransitionKind,
    pub duration_ms: u32,
    pub transition_started: bool,
}

/// Default number of completed Programme frames retained for output consumers.
pub const DEFAULT_PROGRAMME_QUEUE_CAPACITY: usize = 2;
const MAX_PLAN_CACHE_ENTRIES: usize = 32;

/// Counters for the core-level static composition-plan cache. Static plans
/// (no time-varying animation) are reused across frames until the scene
/// library generation, surface, scene or output size changes.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PlanCacheStats {
    pub hits: u64,
    pub misses: u64,
    pub entries: usize,
    pub capacity: usize,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
struct PlanCacheKey {
    surface: SurfaceKind,
    scene_id: String,
    generation: u64,
    width: u32,
    height: u32,
}

pub struct BroadcastCore {
    library: SceneLibrary,
    settings: BroadcastSettings,
    transition: TransitionController,
    compositor: Box<dyn CompositorBackend>,
    transport: Box<dyn OutputTransport>,
    activation: SceneActivationGraph,
    audio: AudioMixer,
    outputs: OutputManager,
    output_settings: OutputSettings,
    session: BroadcastSession,
    telemetry: RuntimeTelemetry,
    diagnostics: Diagnostics,
    diagnostics_counter: u64,
    mock_catalog: MockDeviceCatalog,
    generation: u64,
    events: broadcast::Sender<CoreEvent>,
    programme_queue: BoundedFrameQueue,
    frame_sequence: u64,
    plan_cache: HashMap<PlanCacheKey, CompositionPlan>,
    plan_cache_hits: u64,
    plan_cache_misses: u64,
    logged_warnings: HashSet<String>,
    preview_transition: Option<ActiveTransition>,
    media: MediaEngine,
    ndi_config: NdiReceiveConfig,
    render_media_frames: std::sync::Arc<MediaFrameStore>,
    media_editor_scene_id: Option<String>,
    programme_hub: std::sync::Arc<ProgrammeInputHub>,
    broadcast: BroadcastEngine,
    network: NetworkServer,
    network_stage_message: Option<String>,
    network_stage_message_flash: bool,
    network_speaker_notes: String,
    network_countdown_base: i64,
    network_countdown_anchor_ms: Option<u64>,
    network_countdown_running: bool,
    network_countdown_target: String,
    network_countdown_title: String,
    programme_source: ProgrammeSource,
    studio_state: StudioOutputState,
    studio_transition: Option<StudioTransition>,
    studio_preview_motion: Option<(String, u64)>,
    studio_programme_motion: Option<(String, u64)>,
    studio_fonts: render::FontBook,
    studio_media_volume: f32,
    studio_media_rate: f32,
    studio_media_loop: Option<bool>,
    /// First observed timestamp, used to express the scene animation clock as
    /// a small offset that fits losslessly in `f32`. Absolute epoch
    /// milliseconds (~1.7e12) cannot represent sub-100 ms deltas in `f32`.
    clock_origin_ms: Option<u64>,
}

/// A cheaply cloned snapshot of the authoritative core state needed to render
/// Preview, Programme and editor views on a different thread.
///
/// The desktop app keeps all scene mutations on its UI thread and hands this
/// snapshot to a background render worker. The worker applies it to a private
/// [`BroadcastCore`] mirror that owns the software compositor caches, so pixel
/// rendering never blocks operator input. Live Programme pixels produced by the
/// worker are handed back through
/// [`BroadcastCore::publish_rendered_programme_frame`] and published to the
/// authoritative bounded output queue with monotonic metadata.
#[derive(Clone, Debug, PartialEq)]
pub struct RenderStateSnapshot {
    library: SceneLibrary,
    settings: BroadcastSettings,
    transition: TransitionController,
    output_settings: OutputSettings,
    preview_transition: Option<ActiveTransition>,
    generation: u64,
    clock_origin_ms: Option<u64>,
    session_phase: SessionPhase,
    media_frames: std::sync::Arc<MediaFrameStore>,
    programme_source: ProgrammeSource,
    studio_state: StudioOutputState,
    studio_transition: Option<StudioTransition>,
}

impl RenderStateSnapshot {
    /// Whether the session was live when this snapshot was taken.
    pub fn is_live(&self) -> bool {
        self.session_phase == SessionPhase::Live
    }

    /// Output dimensions derived from the configured output resolution.
    pub fn output_dimensions(&self) -> (u32, u32) {
        parse_resolution(&self.output_settings.resolution).unwrap_or((1920, 1080))
    }
}

impl Default for BroadcastCore {
    fn default() -> Self {
        Self::new()
    }
}

impl BroadcastCore {
    /// Production wiring for Phase 2: real CPU software compositor backend and
    /// mock transport. The software backend produces RGBA8 frames; only the
    /// encoder/transport layer remains simulated until Phase 3.
    pub fn new() -> Self {
        Self::with_parts(
            Box::new(SoftwareBackend::new()),
            Box::new(crate::mock::MockTransport::new()),
        )
    }

    /// Build a core with the real software compositor/mock transport and an
    /// injected media platform. Used by deterministic media integration tests.
    pub fn with_media_platform(media_platform: Box<dyn MediaPlatform>) -> Self {
        Self::with_parts_and_media(
            Box::new(SoftwareBackend::new()),
            Box::new(crate::mock::MockTransport::new()),
            media_platform,
        )
    }

    /// Inject a compositor backend and transport (used by tests and custom
    /// integrations).
    pub fn with_parts(
        compositor: Box<dyn CompositorBackend>,
        transport: Box<dyn OutputTransport>,
    ) -> Self {
        Self::with_parts_and_media(compositor, transport, Box::new(NativePlatform::new()))
    }

    /// Production/test wiring with an injected media platform (tests use
    /// deterministic mock devices; the app uses [`NativePlatform`]).
    pub fn with_parts_and_media(
        compositor: Box<dyn CompositorBackend>,
        transport: Box<dyn OutputTransport>,
        media_platform: Box<dyn MediaPlatform>,
    ) -> Self {
        let library = SceneLibrary::fresh();
        let settings = BroadcastSettings::default();
        let transition = TransitionController::new(settings.transition.clone());
        let output_settings = OutputSettings::default();
        let audio = AudioMixer::new(AudioConfig::default());
        let telemetry = RuntimeTelemetry::simulated_idle(
            output_settings.fps,
            output_settings.bitrate_kbps,
            audio.config.delay_ms,
        );
        let (events, _) = broadcast::channel(128);
        let programme_hub = std::sync::Arc::new(ProgrammeInputHub::new());
        let mut media = MediaEngine::new(media_platform);
        media.set_programme_audio_sink(Some(programme_hub.audio_sink()));
        let render_media_frames = media.frames();
        let broadcast = BroadcastEngine::new(programme_hub.clone());
        let mut compositor = compositor;
        compositor.set_media_frame_store(render_media_frames.clone());
        let mut core = Self {
            library,
            settings,
            transition,
            compositor,
            transport,
            activation: SceneActivationGraph::new(),
            audio,
            outputs: OutputManager::with_samples(),
            output_settings,
            session: BroadcastSession::default(),
            telemetry,
            diagnostics: Diagnostics::new(),
            diagnostics_counter: 0,
            mock_catalog: MockDeviceCatalog::default(),
            generation: 1,
            events,
            programme_queue: BoundedFrameQueue::new(DEFAULT_PROGRAMME_QUEUE_CAPACITY),
            frame_sequence: 0,
            plan_cache: HashMap::new(),
            plan_cache_hits: 0,
            plan_cache_misses: 0,
            logged_warnings: HashSet::new(),
            preview_transition: None,
            clock_origin_ms: None,
            media,
            ndi_config: NdiReceiveConfig::default(),
            render_media_frames,
            media_editor_scene_id: None,
            programme_hub,
            broadcast,
            network: NetworkServer::new(),
            network_stage_message: None,
            network_stage_message_flash: false,
            network_speaker_notes: String::new(),
            network_countdown_base: 0,
            network_countdown_anchor_ms: None,
            network_countdown_running: false,
            network_countdown_target: "both".into(),
            network_countdown_title: "SERVICE STARTING IN".into(),
            programme_source: ProgrammeSource::Scene,
            studio_state: StudioOutputState::default(),
            studio_transition: None,
            studio_preview_motion: None,
            studio_programme_motion: None,
            studio_fonts: render::FontBook::embedded_only(),
            studio_media_volume: 1.0,
            studio_media_rate: 1.0,
            studio_media_loop: None,
        };
        let now = now_millis();
        let backend = core.compositor.name().to_string();
        let renders_pixels = core.compositor.produces_pixels();
        core.log(
            DiagnosticSeverity::Info,
            "Session",
            format!(
                "Workspace ready. {} Compositor: {backend}{}.",
                MOCK_ADAPTERS_NOTE,
                if renders_pixels {
                    " (real RGBA8 frame output)"
                } else {
                    " (plan-only; no pixels)"
                }
            ),
            now,
        );
        core.emit(CoreEvent::DiagnosticsChanged);
        core
    }

    // ----- Accessors --------------------------------------------------------

    pub fn library(&self) -> &SceneLibrary {
        &self.library
    }

    pub fn scene(&self, id: &str) -> Option<&SceneDocument> {
        self.library.scene(id)
    }

    pub fn active_scene(&self) -> Option<&SceneDocument> {
        self.library.active_scene()
    }

    pub fn preview_scene(&self) -> Option<&SceneDocument> {
        self.library.preview_scene()
    }

    pub fn transition(&self) -> &TransitionController {
        &self.transition
    }

    pub fn active_transition(&self) -> Option<&ActiveTransition> {
        self.transition.active()
    }

    pub fn transition_settings(&self) -> &TransitionSettings {
        &self.settings.transition
    }

    pub fn session(&self) -> &BroadcastSession {
        &self.session
    }

    pub fn outputs(&self) -> &OutputManager {
        &self.outputs
    }

    pub fn output_settings(&self) -> &OutputSettings {
        &self.output_settings
    }

    pub fn audio_config(&self) -> &AudioConfig {
        &self.audio.config
    }

    pub fn audio_mixer(&self) -> &AudioMixer {
        &self.audio
    }

    pub fn telemetry(&self) -> &RuntimeTelemetry {
        &self.telemetry
    }

    pub fn diagnostics(&self) -> &Diagnostics {
        &self.diagnostics
    }

    pub fn mock_catalog(&self) -> &MockDeviceCatalog {
        &self.mock_catalog
    }

    pub fn backend_name(&self) -> &str {
        self.compositor.name()
    }

    pub fn backend_produces_pixels(&self) -> bool {
        self.compositor.produces_pixels()
    }

    pub fn transport_name(&self) -> &str {
        self.transport.name()
    }

    pub fn transport_is_mock(&self) -> bool {
        self.transport.is_mock()
    }

    pub fn transport_is_connected(&self) -> bool {
        self.transport.is_connected()
    }

    pub fn subscribe(&self) -> broadcast::Receiver<CoreEvent> {
        self.events.subscribe()
    }

    fn emit(&self, event: CoreEvent) {
        let _ = self.events.send(event);
    }

    fn bump_generation(&mut self) {
        self.generation = self.generation.wrapping_add(1);
        self.plan_cache.clear();
        self.logged_warnings.clear();
    }

    fn log(
        &mut self,
        severity: DiagnosticSeverity,
        category: &str,
        message: impl Into<String>,
        now_ms: u64,
    ) {
        self.diagnostics_counter += 1;
        self.diagnostics.record(severity, category, message, now_ms);
    }

    // ----- Scene library operations ----------------------------------------

    /// Select a scene in Preview. Programme (`active_scene_id`) is untouched.
    pub fn select_preview_scene(&mut self, id: &str, now_ms: u64) -> bool {
        let name = match self.library.scene(id) {
            Some(scene) => scene.name.clone(),
            None => return false,
        };
        let changed = self.library.preview_scene_id != id;
        if !self.library.set_preview_scene(id) {
            return false;
        }
        if changed {
            self.preview_transition = None;
        }
        self.log(
            DiagnosticSeverity::Info,
            "Preview",
            format!("Preview scene selected: {name}"),
            now_ms,
        );
        self.emit(CoreEvent::PreviewChanged(id.to_string()));
        true
    }

    /// Create a blank scene and queue it in Preview. Returns its id.
    pub fn create_scene(&mut self, name: &str, now_ms: u64) -> String {
        let id = self.library.create_scene(name);
        let scene_name = self
            .library
            .scene(&id)
            .map(|scene| scene.name.clone())
            .unwrap_or_else(|| name.to_string());
        self.bump_generation();
        self.log(
            DiagnosticSeverity::Info,
            "Scene library",
            format!("Created scene '{scene_name}' in Preview"),
            now_ms,
        );
        self.emit(CoreEvent::LibraryChanged);
        self.emit(CoreEvent::PreviewChanged(id.clone()));
        id
    }

    /// Add an existing/normalised scene document and queue it in Preview.
    pub fn add_scene(&mut self, scene: SceneDocument, now_ms: u64) -> String {
        let id = self.library.add_scene(scene);
        let name = self
            .library
            .scene(&id)
            .map(|scene| scene.name.clone())
            .unwrap_or_default();
        self.bump_generation();
        self.log(
            DiagnosticSeverity::Info,
            "Scene library",
            format!("Added scene '{name}' to the library"),
            now_ms,
        );
        self.emit(CoreEvent::LibraryChanged);
        self.emit(CoreEvent::PreviewChanged(id.clone()));
        id
    }

    /// Build a blank scene with the default canvas. Useful for UI and tests.
    pub fn blank_scene(name: &str) -> SceneDocument {
        make_blank_scene(name)
    }

    pub fn rename_scene(&mut self, id: &str, name: &str, now_ms: u64) -> bool {
        let old_name = self.library.scene(id).map(|scene| scene.name.clone());
        if !self.library.rename_scene(id, name) {
            return false;
        }
        let new_name = self
            .library
            .scene(id)
            .map(|scene| scene.name.clone())
            .unwrap_or_default();
        self.bump_generation();
        self.log(
            DiagnosticSeverity::Info,
            "Scene library",
            format!(
                "Renamed scene '{}' to '{new_name}'",
                old_name.as_deref().unwrap_or("scene")
            ),
            now_ms,
        );
        self.emit(CoreEvent::LibraryChanged);
        true
    }

    pub fn duplicate_scene(&mut self, id: &str, now_ms: u64) -> Option<String> {
        let source_name = self.library.scene(id)?.name.clone();
        let copy_id = self.library.duplicate_scene(id)?;
        let copy_name = self
            .library
            .scene(&copy_id)
            .map(|scene| scene.name.clone())
            .unwrap_or_default();
        self.bump_generation();
        self.log(
            DiagnosticSeverity::Info,
            "Scene library",
            format!("Duplicated '{source_name}' as '{copy_name}' (queued in Preview)"),
            now_ms,
        );
        self.emit(CoreEvent::LibraryChanged);
        self.emit(CoreEvent::PreviewChanged(copy_id.clone()));
        Some(copy_id)
    }

    pub fn delete_scene(&mut self, id: &str, now_ms: u64) -> bool {
        let Some(name) = self.library.scene(id).map(|scene| scene.name.clone()) else {
            return false;
        };
        if !self.library.delete_scene(id) {
            return false;
        }
        // Drop transitions whose outgoing/incoming scene no longer exists.
        if let Some(active) = self.transition.active() {
            if self.library.scene(&active.from_scene_id).is_none()
                || self.library.scene(&active.to_scene_id).is_none()
            {
                self.transition.clear();
            }
        }
        if let Some(active) = &self.preview_transition {
            if self.library.scene(&active.from_scene_id).is_none()
                || self.library.scene(&active.to_scene_id).is_none()
            {
                self.preview_transition = None;
            }
        }
        self.bump_generation();
        self.log(
            DiagnosticSeverity::Info,
            "Scene library",
            format!("Removed scene '{name}'"),
            now_ms,
        );
        self.emit(CoreEvent::LibraryChanged);
        self.emit(CoreEvent::PreviewChanged(
            self.library.preview_scene_id.clone(),
        ));
        true
    }

    pub fn move_scene(&mut self, id: &str, up: bool, now_ms: u64) -> bool {
        let Some(name) = self.library.scene(id).map(|scene| scene.name.clone()) else {
            return false;
        };
        if !self.library.move_scene(id, up) {
            return false;
        }
        self.log(
            DiagnosticSeverity::Info,
            "Scene library",
            format!("Moved scene '{name}' {}", if up { "up" } else { "down" }),
            now_ms,
        );
        self.emit(CoreEvent::LibraryChanged);
        true
    }

    /// Update the scene's own saved transition preference.
    pub fn update_scene_transition(
        &mut self,
        scene_id: &str,
        settings: TransitionSettings,
        now_ms: u64,
    ) -> bool {
        let normalized = settings.normalized();
        let applied = self.library.update_scene(scene_id, |scene| {
            scene.transition = normalized.clone();
        });
        if applied {
            self.bump_generation();
            self.log(
                DiagnosticSeverity::Info,
                "Scene editor",
                format!(
                    "Scene transition set to {} ({} ms)",
                    normalized.kind.label(),
                    normalized.duration_ms
                ),
                now_ms,
            );
            self.emit(CoreEvent::LibraryChanged);
        }
        applied
    }

    /// Update a scene's canvas dimensions. Values are validated to a positive
    /// finite range so invalid geometry never reaches the compositor.
    pub fn set_scene_canvas_size(
        &mut self,
        scene_id: &str,
        width: f32,
        height: f32,
        now_ms: u64,
    ) -> bool {
        if !width.is_finite()
            || !height.is_finite()
            || width < 16.0
            || height < 16.0
            || width > 8192.0
            || height > 8192.0
        {
            return false;
        }
        let Some(name) = self.library.scene(scene_id).map(|scene| scene.name.clone()) else {
            return false;
        };
        let changed = self.library.scene(scene_id).is_some_and(|scene| {
            (scene.canvas.width - width).abs() > f32::EPSILON
                || (scene.canvas.height - height).abs() > f32::EPSILON
        });
        if !changed {
            return false;
        }
        let applied = self.library.update_scene(scene_id, |scene| {
            scene.canvas.width = width;
            scene.canvas.height = height;
        });
        if applied {
            self.bump_generation();
            self.log(
                DiagnosticSeverity::Info,
                "Scene editor",
                format!("Scene '{name}' canvas set to {width:.0}×{height:.0}"),
                now_ms,
            );
            self.emit(CoreEvent::LibraryChanged);
        }
        applied
    }

    /// Replace a scene's background configuration.
    pub fn set_scene_background(
        &mut self,
        scene_id: &str,
        background: crate::scene::model::SceneBackground,
        now_ms: u64,
    ) -> bool {
        let Some(name) = self.library.scene(scene_id).map(|scene| scene.name.clone()) else {
            return false;
        };
        let applied = self.library.update_scene(scene_id, |scene| {
            scene.canvas.background = background;
        });
        if applied {
            self.bump_generation();
            self.log(
                DiagnosticSeverity::Info,
                "Scene editor",
                format!("Scene '{name}' background updated"),
                now_ms,
            );
            self.emit(CoreEvent::LibraryChanged);
        }
        applied
    }

    pub fn add_element(
        &mut self,
        scene_id: &str,
        element: SceneElement,
        now_ms: u64,
    ) -> Option<String> {
        let scene_name = self.library.scene(scene_id)?.name.clone();
        let element_name = element.name().to_string();
        let element_id = self.library.add_element(scene_id, element)?;
        self.bump_generation();
        self.log(
            DiagnosticSeverity::Info,
            "Scene editor",
            format!("Added layer '{element_name}' to '{scene_name}'"),
            now_ms,
        );
        self.emit(CoreEvent::LibraryChanged);
        Some(element_id)
    }

    pub fn update_element<F>(
        &mut self,
        scene_id: &str,
        element_id: &str,
        update: F,
        now_ms: u64,
    ) -> bool
    where
        F: FnOnce(&mut SceneElement),
    {
        if !self.library.update_element(scene_id, element_id, update) {
            return false;
        }
        self.bump_generation();
        let name = self
            .library
            .scene(scene_id)
            .and_then(|scene| {
                scene
                    .elements
                    .iter()
                    .find(|element| element.id() == element_id)
                    .map(|element| element.name().to_string())
            })
            .unwrap_or_else(|| "layer".into());
        self.log(
            DiagnosticSeverity::Info,
            "Scene editor",
            format!("Updated layer '{name}'"),
            now_ms,
        );
        self.emit(CoreEvent::LibraryChanged);
        true
    }

    /// Interactive geometry edit (canvas drag/resize) that updates the scene
    /// and render generation without writing a diagnostic entry per pointer
    /// move. The editor notifies the operator UI directly; the resulting state
    /// is still emitted through `LibraryChanged`.
    pub fn update_element_quiet<F>(
        &mut self,
        scene_id: &str,
        element_id: &str,
        update: F,
        _now_ms: u64,
    ) -> bool
    where
        F: FnOnce(&mut SceneElement),
    {
        if !self.library.update_element(scene_id, element_id, update) {
            return false;
        }
        self.bump_generation();
        self.emit(CoreEvent::LibraryChanged);
        true
    }

    pub fn remove_element(&mut self, scene_id: &str, element_id: &str, now_ms: u64) -> bool {
        let name = self
            .library
            .scene(scene_id)
            .and_then(|scene| scene.elements.iter().find(|e| e.id() == element_id))
            .map(|element| element.name().to_string())
            .unwrap_or_else(|| "layer".into());
        if !self.library.remove_element(scene_id, element_id) {
            return false;
        }
        self.bump_generation();
        self.log(
            DiagnosticSeverity::Info,
            "Scene editor",
            format!("Removed layer '{name}'"),
            now_ms,
        );
        self.emit(CoreEvent::LibraryChanged);
        true
    }

    pub fn reorder_element(
        &mut self,
        scene_id: &str,
        element_id: &str,
        forward: bool,
        now_ms: u64,
    ) -> bool {
        if !self.library.reorder_element(scene_id, element_id, forward) {
            return false;
        }
        self.bump_generation();
        let name = self
            .library
            .scene(scene_id)
            .and_then(|scene| scene.elements.iter().find(|e| e.id() == element_id))
            .map(|element| element.name().to_string())
            .unwrap_or_else(|| "layer".into());
        self.log(
            DiagnosticSeverity::Info,
            "Scene editor",
            format!(
                "Moved layer '{name}' {}",
                if forward { "forward" } else { "backward" }
            ),
            now_ms,
        );
        self.emit(CoreEvent::LibraryChanged);
        true
    }

    pub fn set_element_visible(
        &mut self,
        scene_id: &str,
        element_id: &str,
        visible: bool,
        now_ms: u64,
    ) -> bool {
        self.update_element(
            scene_id,
            element_id,
            |element| element.base_mut().visible = visible,
            now_ms,
        )
    }

    pub fn set_element_locked(
        &mut self,
        scene_id: &str,
        element_id: &str,
        locked: bool,
        now_ms: u64,
    ) -> bool {
        self.update_element(
            scene_id,
            element_id,
            |element| element.base_mut().locked = locked,
            now_ms,
        )
    }

    // ----- Transition & taking Preview live ---------------------------------

    pub fn set_transition_settings(&mut self, settings: TransitionSettings, now_ms: u64) -> bool {
        let normalized = settings.normalized();
        let changed = self.settings.transition != normalized;
        self.settings.transition = normalized.clone();
        self.transition.set_default_settings(normalized.clone());
        if changed {
            self.log(
                DiagnosticSeverity::Info,
                "Transition",
                format!(
                    "Transition set to {} ({} ms)",
                    normalized.kind.label(),
                    normalized.duration_ms
                ),
                now_ms,
            );
            self.emit(CoreEvent::OutputSettingsChanged);
        }
        changed
    }

    /// Put the Preview scene on air. `Cut` completes immediately and never
    /// creates an active transition; other kinds start a timed overlay from the
    /// outgoing scene to the incoming scene. Programme switches to the target
    /// immediately, while Preview selection itself is untouched.
    pub fn take_preview_live(&mut self, now_ms: u64) -> Option<TakeResult> {
        let from_id = self.library.active_scene_id.clone();
        let to_id = self.library.preview_scene_id.clone();
        if from_id == to_id {
            return None;
        }
        let (Some(from_scene), Some(to_scene)) = (
            self.library.scene(&from_id).cloned(),
            self.library.scene(&to_id).cloned(),
        ) else {
            return None;
        };
        let settings = self.settings.transition.normalized();
        let started = self.transition.begin(
            settings.kind,
            settings.duration_ms,
            &from_id,
            &to_id,
            now_ms,
        );
        // Programme now targets the incoming scene even while the timed visual
        // transition is still blending out of the old scene.
        self.library.set_active_scene(&to_id);
        self.bump_generation();
        let message = if started {
            format!(
                "{} to '{}' from '{}' ({} ms)",
                settings.kind.label(),
                to_scene.name,
                from_scene.name,
                self.transition
                    .active()
                    .map(|t| t.duration_ms)
                    .unwrap_or(settings.duration_ms)
            )
        } else {
            format!("Cut programme to '{}'", to_scene.name)
        };
        self.log(DiagnosticSeverity::Info, "Programme", message, now_ms);
        self.emit(CoreEvent::ProgrammeChanged {
            scene_id: to_id.clone(),
            transition_started: started,
        });
        self.emit(CoreEvent::LibraryChanged);
        Some(TakeResult {
            from_scene_id: from_id,
            to_scene_id: to_id,
            from_scene_name: from_scene.name,
            to_scene_name: to_scene.name,
            kind: settings.kind,
            duration_ms: settings.duration_ms,
            transition_started: started,
        })
    }

    /// Preview the configured transition on the Preview surface only. The
    /// blend runs from the current Programme scene to the current Preview
    /// scene without touching Programme or starting a Programme transition.
    /// Returns `false` for `Cut`, identical scenes or missing scenes.
    pub fn start_preview_transition(
        &mut self,
        kind: TransitionKind,
        duration_ms: u32,
        now_ms: u64,
    ) -> bool {
        let from_id = self.library.active_scene_id.clone();
        let to_id = self.library.preview_scene_id.clone();
        if kind == TransitionKind::Cut
            || from_id == to_id
            || self.library.scene(&from_id).is_none()
            || self.library.scene(&to_id).is_none()
        {
            self.preview_transition = None;
            return false;
        }
        let duration_ms = clamp_transition_duration_ms(duration_ms);
        self.preview_transition = Some(ActiveTransition {
            kind,
            duration_ms,
            from_scene_id: from_id,
            to_scene_id: to_id,
            started_at_ms: now_ms,
        });
        self.log(
            DiagnosticSeverity::Info,
            "Preview",
            format!(
                "Previewing {} transition ({} ms) on Preview only",
                kind.label(),
                duration_ms
            ),
            now_ms,
        );
        self.emit(CoreEvent::PreviewChanged(
            self.library.preview_scene_id.clone(),
        ));
        true
    }

    /// Cancel an in-flight Preview-only transition preview.
    pub fn cancel_preview_transition(&mut self, now_ms: u64) -> bool {
        if self.preview_transition.take().is_some() {
            self.log(
                DiagnosticSeverity::Info,
                "Preview",
                "Preview transition cancelled".to_string(),
                now_ms,
            );
            self.emit(CoreEvent::PreviewChanged(
                self.library.preview_scene_id.clone(),
            ));
            true
        } else {
            false
        }
    }

    pub fn preview_transition_active(&self) -> Option<&ActiveTransition> {
        self.preview_transition.as_ref()
    }

    pub fn preview_transition_progress(&self, now_ms: u64) -> Option<f32> {
        self.preview_transition
            .as_ref()
            .map(|transition| transition.progress(now_ms))
    }

    /// Advance the programme and preview transition clocks. Clears finished
    /// transitions and returns `true` when either completed.
    pub fn tick(&mut self, now_ms: u64) -> bool {
        let mut completed = false;
        if let Some(active) = self.transition.active().cloned() {
            if active.is_complete(now_ms) {
                let to_scene = self
                    .library
                    .scene(&active.to_scene_id)
                    .map(|scene| scene.name.clone())
                    .unwrap_or_else(|| active.to_scene_id.clone());
                self.transition.tick(now_ms);
                self.log(
                    DiagnosticSeverity::Info,
                    "Transition",
                    format!("{} to '{to_scene}' complete", active.kind.label()),
                    now_ms,
                );
                self.emit(CoreEvent::TransitionCompleted);
                completed = true;
            }
        }
        if let Some(active) = self.preview_transition.clone() {
            if active.is_complete(now_ms) {
                self.preview_transition = None;
                let to_scene = self
                    .library
                    .scene(&active.to_scene_id)
                    .map(|scene| scene.name.clone())
                    .unwrap_or_else(|| active.to_scene_id.clone());
                self.log(
                    DiagnosticSeverity::Info,
                    "Preview",
                    format!("Preview {} to '{to_scene}' complete", active.kind.label()),
                    now_ms,
                );
                self.emit(CoreEvent::PreviewChanged(
                    self.library.preview_scene_id.clone(),
                ));
                completed = true;
            }
        }
        if self.media.is_started() {
            self.sync_media(now_ms);
        }
        self.process_network_commands(now_ms);
        self.sync_network_state(now_ms);
        completed
    }

    // ----- Rendering data flow ---------------------------------------------

    /// Snapshot the render-relevant authoritative state for another thread.
    /// This never touches the compositor or the Programme output queue.
    /// Active Programme source under the unified Studio/Scene coordinator.
    #[must_use]
    pub const fn programme_source(&self) -> ProgrammeSource {
        self.programme_source
    }

    /// Current Studio Preview/Programme snapshot.
    #[must_use]
    pub const fn studio_output_state(&self) -> &StudioOutputState {
        &self.studio_state
    }

    /// In-flight Studio transition, when present.
    #[must_use]
    pub const fn studio_transition(&self) -> Option<&StudioTransition> {
        self.studio_transition.as_ref()
    }

    /// Switch the authoritative Programme source. Returns whether it changed.
    pub fn set_programme_source(&mut self, source: ProgrammeSource) -> bool {
        if self.programme_source == source {
            return false;
        }
        self.programme_source = source;
        self.studio_transition = None;
        self.generation = self.generation.wrapping_add(1);
        true
    }

    /// Update the Studio Preview/Programme snapshot and detect slide changes so
    /// a transition starts from the previously live Studio slide. Returns
    /// whether the state changed.
    pub fn set_studio_output_state(
        &mut self,
        state: StudioOutputState,
        now_ms: u64,
    ) -> bool {
        if self.studio_state == state {
            return false;
        }
        let old_programme = self.studio_state.programme.clone();
        let new_programme = state.programme.clone();
        let slide_changed = match (&old_programme, &new_programme) {
            (Some(old), Some(new)) => {
                old.presentation_id != new.presentation_id || old.slide_id != new.slide_id
            }
            (None, Some(_)) => true,
            _ => false,
        };
        if slide_changed {
            if let (Some(from), Some(to)) = (old_programme, new_programme) {
                let transition = state
                    .transition_override
                    .clone()
                    .unwrap_or_else(|| to.slide.transition.clone());
                if transition.kind != content::TransitionKind::None
                    && transition.duration_ms > 0
                {
                    self.studio_transition = Some(StudioTransition {
                        from,
                        transition,
                        started_ms: now_ms,
                    });
                } else {
                    self.studio_transition = None;
                }
            } else {
                self.studio_transition = None;
            }
        }
        self.studio_state = state;
        self.generation = self.generation.wrapping_add(1);
        true
    }

    fn render_studio_surface(
        &mut self,
        surface: Surface,
        now_ms: u64,
        width: u32,
        height: u32,
    ) -> Result<ComposedFrame, CompositorError> {
        let snapshot: Option<StudioSurface> = match surface {
            Surface::Preview => self.studio_state.preview.clone(),
            Surface::Programme => self.studio_state.programme.clone(),
        };
        let config = render::RenderConfig {
            resolution: content::OutputResolution {
                width: width.max(2),
                height: height.max(2),
            },
            aspect_ratio: content::AspectRatio::Ratio16x9,
            letterbox: content::Color::BLACK,
        };
        let frame_result = match &snapshot {
            None => Ok(render::render_blank(&config, true)),
            Some(studio) if studio.black => Ok(render::render_blank(&config, true)),
            Some(studio) if surface == Surface::Programme && studio.show_logo => {
                let logo = studio.logo.as_ref();
                render::render_logo_screen(
                    logo.map(|logo| logo.name.as_str()).unwrap_or(""),
                    logo.map(|logo| logo.tagline.as_str()).unwrap_or(""),
                    logo.and_then(|logo| logo.source.as_deref()),
                    &config,
                    &self.studio_fonts,
                )
            }
            Some(studio) if studio.cleared => Ok(render::render_blank(&config, false)),
            Some(studio) => {
                let surface_key = match surface {
                    Surface::Preview => "studio:preview:bg",
                    Surface::Programme => "studio:programme:bg",
                };
                let effective = content::resolve_effective_background(
                    Some(&studio.slide),
                    &studio.theme,
                    studio.item_background.as_ref(),
                    studio.global_background.as_ref(),
                );
                let video_frame = effective
                    .as_ref()
                    .filter(|background| background.is_video())
                    .and_then(|_| self.render_media_frames.latest(surface_key));
                let render_context = render::RenderContext {
                    item_background: studio.item_background.as_ref(),
                    global_background: studio.global_background.as_ref(),
                    video_frame: video_frame.as_ref().map(|frame| render::VideoFrameView {
                        width: frame.width,
                        height: frame.height,
                        rgba: &frame.rgba,
                    }),
                };
                if surface == Surface::Programme
                    && let Some(transition) = &self.studio_transition
                    && !transition.is_complete(now_ms)
                    && transition.from.slide_id != studio.slide_id
                {
                    render::render_transition_with_context(
                        &studio.theme,
                        Some(&transition.from.slide),
                        &studio.slide,
                        &transition.transition,
                        transition.progress(now_ms),
                        &config,
                        &self.studio_fonts,
                        render_context,
                    )
                } else {
                    let main_text = studio
                        .slide
                        .elements
                        .iter()
                        .filter(|element| element.visible && element.is_text())
                        .find(|element| {
                            !matches!(
                                element.name.to_ascii_lowercase().as_str(),
                                "song title" | "scripture reference" | "song footer" | "translation"
                            )
                        })
                        .and_then(|element| match &element.kind {
                            content::ElementKind::Text(text) => Some(text.content.clone()),
                            _ => None,
                        })
                        .unwrap_or_default();
                    let motion_key = format!(
                        "{}:{}:{}:{}",
                        studio.presentation_id,
                        studio.slide_id,
                        studio.theme.lyric_motion.timing_key(&main_text),
                        main_text
                    );
                    let slot = match surface {
                        Surface::Preview => &mut self.studio_preview_motion,
                        Surface::Programme => &mut self.studio_programme_motion,
                    };
                    let started = match slot {
                        Some((key, started)) if key == &motion_key => *started,
                        _ => {
                            *slot = Some((motion_key, now_ms));
                            now_ms
                        }
                    };
                    let elapsed = now_ms.saturating_sub(started);
                    render::render_slide_with_motion_and_context(
                        &studio.theme,
                        &studio.slide,
                        &config,
                        &self.studio_fonts,
                        Some(elapsed),
                        render_context,
                    )
                }
            }
        };
        let frame = frame_result.map_err(|error| CompositorError::Backend(error.to_string()))?;
        let scene_id = snapshot
            .as_ref()
            .map(|studio| format!("studio:{}:{}", studio.presentation_id, studio.slide_id))
            .unwrap_or_else(|| "studio:blank".to_owned());
        let scene_name = snapshot
            .as_ref()
            .map(|studio| studio.presentation_title.clone())
            .unwrap_or_else(|| "Studio".to_owned());
        let plan = CompositionPlan {
            scene_id: scene_id.clone(),
            scene_name,
            canvas_width: content::presentation::SLIDE_WIDTH,
            canvas_height: content::presentation::SLIDE_HEIGHT,
            output_width: frame.width,
            output_height: frame.height,
            background: BackgroundPlan {
                kind: BackgroundKind::Solid,
                color: Some("#000000".to_owned()),
                from: None,
                to: None,
                angle: None,
                src: None,
            },
            layers: Vec::new(),
            source_keys: Vec::new(),
            animation_time_ms: 0.0,
            has_animation: false,
        };
        Ok(ComposedFrame {
            surface: match surface {
                Surface::Preview => SurfaceKind::Preview,
                Surface::Programme => SurfaceKind::Programme,
            },
            scene_id,
            plan,
            from_plan: None,
            transition: None,
            data: FrameData::Rgba {
                width: frame.width,
                height: frame.height,
                bytes: std::sync::Arc::from(frame.rgba.into_boxed_slice()),
            },
            backend: "studio-render".to_owned(),
            generation: self.generation,
            timestamp_ms: now_ms,
            sequence: 0,
            pixel_format: PixelFormat::Rgba8Srgb,
            color_space: ColorSpaceInfo::srgb(),
            render_duration_us: 0,
            warnings: Vec::new(),
        })
    }

    pub fn render_state_snapshot(&self) -> RenderStateSnapshot {
        RenderStateSnapshot {
            library: self.library.clone(),
            settings: self.settings.clone(),
            transition: self.transition.clone(),
            output_settings: self.output_settings.clone(),
            preview_transition: self.preview_transition.clone(),
            generation: self.generation,
            clock_origin_ms: self.clock_origin_ms,
            session_phase: self.session.phase,
            media_frames: self.render_media_frames.clone(),
            programme_source: self.programme_source,
            studio_state: self.studio_state.clone(),
            studio_transition: self.studio_transition.clone(),
        }
    }

    /// Apply a snapshot produced by another core to this render mirror.
    /// Compositor/backend caches are deliberately preserved: the frame cache
    /// is keyed by generation and scene id, so unchanged scenes stay cached
    /// while edits invalidate naturally.
    pub fn apply_render_state_snapshot(&mut self, snapshot: &RenderStateSnapshot) {
        self.library = snapshot.library.clone();
        self.settings = snapshot.settings.clone();
        self.transition = snapshot.transition.clone();
        self.output_settings = snapshot.output_settings.clone();
        self.preview_transition = snapshot.preview_transition.clone();
        self.generation = snapshot.generation;
        if snapshot.clock_origin_ms.is_some() {
            self.clock_origin_ms = snapshot.clock_origin_ms;
        }
        self.session.phase = snapshot.session_phase;
        self.render_media_frames = snapshot.media_frames.clone();
        self.programme_source = snapshot.programme_source;
        self.studio_state = snapshot.studio_state.clone();
        self.studio_transition = snapshot.studio_transition.clone();
        self.compositor
            .set_media_frame_store(self.render_media_frames.clone());
    }

    /// Publish a Programme frame rendered by an external render worker into
    /// the authoritative output queue. Assigns the authoritative monotonic
    /// sequence and timestamp, records warnings, updates simulated live
    /// telemetry and applies bounded queue backpressure. Returns `false` when
    /// the frame has no pixels or is not a Programme frame.
    pub fn publish_rendered_programme_frame(
        &mut self,
        mut frame: ComposedFrame,
        now_ms: u64,
    ) -> bool {
        if frame.surface != SurfaceKind::Programme || frame.rgba().is_none() {
            return false;
        }
        self.frame_sequence = self.frame_sequence.wrapping_add(1);
        frame.sequence = self.frame_sequence;
        frame.timestamp_ms = now_ms;
        let warnings = frame.warnings.clone();
        self.log_render_warnings(&warnings, now_ms);
        self.publish_programme_frame(&frame);
        self.observe_programme_frame(now_ms);
        true
    }

    /// Build and submit a render request for a surface using the configured
    /// output resolution. Preview and Programme use independent scene ids and
    /// plans; Programme may additionally carry the outgoing plan and
    /// transition overlay while a transition is in flight.
    pub fn render_surface(
        &mut self,
        surface: Surface,
        now_ms: u64,
    ) -> Result<ComposedFrame, CompositorError> {
        let (width, height) =
            parse_resolution(&self.output_settings.resolution).unwrap_or((1920, 1080));
        self.render_surface_sized(surface, now_ms, width, height)
    }

    /// Render a surface at an explicit size. Programme frames rendered through
    /// this method are still published to the bounded Programme queue (with
    /// the requested dimensions recorded in metadata), so output consumers can
    /// request a preview-sized or full-resolution render explicitly.
    pub fn render_surface_sized(
        &mut self,
        surface: Surface,
        now_ms: u64,
        width: u32,
        height: u32,
    ) -> Result<ComposedFrame, CompositorError> {
        self.compose_surface(surface, now_ms, width, height, true)
    }

    /// Render a surface at an explicit size for operator display (monitors and
    /// diagnostics) without publishing it to the Programme output queue or
    /// advancing live encoder telemetry. This lets the UI draw real composited
    /// frames at screen resolution while authoritative Programme output keeps
    /// the configured output resolution and queue contract.
    pub fn render_surface_view(
        &mut self,
        surface: Surface,
        now_ms: u64,
        width: u32,
        height: u32,
    ) -> Result<ComposedFrame, CompositorError> {
        self.compose_surface(surface, now_ms, width, height, false)
    }

    fn compose_surface(
        &mut self,
        surface: Surface,
        now_ms: u64,
        width: u32,
        height: u32,
        publish_programme: bool,
    ) -> Result<ComposedFrame, CompositorError> {
        let started = Instant::now();
        self.tick(now_ms);
        if self.programme_source == ProgrammeSource::Studio {
            let mut frame = self.render_studio_surface(surface, now_ms, width, height)?;
            self.frame_sequence = self.frame_sequence.wrapping_add(1);
            frame.sequence = self.frame_sequence;
            frame.timestamp_ms = now_ms;
            frame.render_duration_us =
                started.elapsed().as_micros().min(u64::MAX as u128) as u64;
            if surface == Surface::Programme && publish_programme {
                self.publish_programme_frame(&frame);
                self.observe_programme_frame(now_ms);
            }
            return Ok(frame);
        }
        let scene_time_ms = self.scene_clock_ms(now_ms);
        let options = CompositionOptions {
            time_ms: scene_time_ms,
            width,
            height,
            bindings: SlideBindings::default(),
        };
        let generation = self.generation;
        let request = match surface {
            Surface::Preview => {
                let scene_id = self.library.preview_scene_id.clone();
                let plan = self.plan_for(SurfaceKind::Preview, &scene_id, &options)?;
                let active = self
                    .preview_transition
                    .clone()
                    .filter(|transition| transition.to_scene_id == scene_id);
                let (from_plan, overlay) = if let Some(transition) = active {
                    match self
                        .plan_for(SurfaceKind::Preview, &transition.from_scene_id, &options)
                        .ok()
                    {
                        Some(from_plan) => (
                            Some(from_plan),
                            Some(TransitionOverlay {
                                kind: transition.kind,
                                progress: transition.progress(now_ms),
                                duration_ms: transition.duration_ms,
                                from_scene_id: transition.from_scene_id.clone(),
                                to_scene_id: transition.to_scene_id.clone(),
                            }),
                        ),
                        None => (None, None),
                    }
                } else {
                    (None, None)
                };
                RenderRequest {
                    surface: SurfaceKind::Preview,
                    scene_id,
                    plan,
                    from_plan,
                    transition: overlay,
                    time_ms: scene_time_ms,
                    generation,
                }
            }
            Surface::Programme => {
                let scene_id = self.library.active_scene_id.clone();
                let plan = self.plan_for(SurfaceKind::Programme, &scene_id, &options)?;
                let active_transition = self
                    .transition
                    .active()
                    .filter(|transition| transition.to_scene_id == scene_id)
                    .cloned();
                let (from_plan, overlay) = if let Some(transition) = active_transition {
                    match self
                        .plan_for(SurfaceKind::Programme, &transition.from_scene_id, &options)
                        .ok()
                    {
                        Some(from_plan) => (
                            Some(from_plan),
                            Some(TransitionOverlay {
                                kind: transition.kind,
                                progress: transition.progress(now_ms),
                                duration_ms: transition.duration_ms,
                                from_scene_id: transition.from_scene_id.clone(),
                                to_scene_id: transition.to_scene_id.clone(),
                            }),
                        ),
                        None => (None, None),
                    }
                } else {
                    (None, None)
                };
                RenderRequest {
                    surface: SurfaceKind::Programme,
                    scene_id,
                    plan,
                    from_plan,
                    transition: overlay,
                    time_ms: scene_time_ms,
                    generation,
                }
            }
        };
        let mut frame = self.compositor.compose(request)?;
        self.frame_sequence = self.frame_sequence.wrapping_add(1);
        frame.sequence = self.frame_sequence;
        frame.timestamp_ms = now_ms;
        frame.render_duration_us = started.elapsed().as_micros().min(u64::MAX as u128) as u64;
        let warnings = frame.warnings.clone();
        self.log_render_warnings(&warnings, now_ms);
        if surface == Surface::Programme && publish_programme {
            self.publish_programme_frame(&frame);
            self.observe_programme_frame(now_ms);
        }
        Ok(frame)
    }

    /// Render a specific scene on the Preview side at an explicit size without
    /// changing which scene is live on Programme. Used by the editor canvas.
    pub fn render_scene_frame(
        &mut self,
        scene_id: &str,
        now_ms: u64,
        width: u32,
        height: u32,
    ) -> Result<ComposedFrame, CompositorError> {
        let started = Instant::now();
        self.tick(now_ms);
        let scene_time_ms = self.scene_clock_ms(now_ms);
        let options = CompositionOptions {
            time_ms: scene_time_ms,
            width,
            height,
            bindings: SlideBindings::default(),
        };
        let plan = self.plan_for(SurfaceKind::Preview, scene_id, &options)?;
        let generation = self.generation;
        let request = RenderRequest {
            surface: SurfaceKind::Preview,
            scene_id: scene_id.to_string(),
            plan,
            from_plan: None,
            transition: None,
            time_ms: scene_time_ms,
            generation,
        };
        let mut frame = self.compositor.compose(request)?;
        self.frame_sequence = self.frame_sequence.wrapping_add(1);
        frame.sequence = self.frame_sequence;
        frame.timestamp_ms = now_ms;
        frame.render_duration_us = started.elapsed().as_micros().min(u64::MAX as u128) as u64;
        let warnings = frame.warnings.clone();
        self.log_render_warnings(&warnings, now_ms);
        Ok(frame)
    }

    /// Scene animation clock in milliseconds relative to the first timestamp
    /// observed by this core. Relative time keeps sub-frame deltas exact in
    /// `f32` and makes animations independent of the caller's epoch.
    fn scene_clock_ms(&mut self, now_ms: u64) -> f32 {
        let origin = *self.clock_origin_ms.get_or_insert(now_ms);
        now_ms.saturating_sub(origin) as f32
    }

    fn plan_for(
        &mut self,
        surface: SurfaceKind,
        scene_id: &str,
        options: &CompositionOptions,
    ) -> Result<CompositionPlan, CompositorError> {
        let key = PlanCacheKey {
            surface,
            scene_id: scene_id.to_string(),
            generation: self.generation,
            width: options.width,
            height: options.height,
        };
        if let Some(cached) = self.plan_cache.get(&key) {
            self.plan_cache_hits = self.plan_cache_hits.saturating_add(1);
            return Ok(cached.clone());
        }
        self.plan_cache_misses = self.plan_cache_misses.saturating_add(1);
        let Some(scene) = self.library.scene(scene_id) else {
            return Err(CompositorError::SceneNotFound(scene_id.to_string()));
        };
        let plan = CompositionPlan::build(scene, &self.library.scenes, options);
        if !plan.has_animation {
            if self.plan_cache.len() >= MAX_PLAN_CACHE_ENTRIES {
                if let Some(oldest) = self.plan_cache.keys().next().cloned() {
                    self.plan_cache.remove(&oldest);
                }
            }
            self.plan_cache.insert(key, plan.clone());
        }
        Ok(plan)
    }

    fn log_render_warnings(&mut self, warnings: &[RenderWarning], now_ms: u64) {
        for warning in warnings {
            if self.logged_warnings.insert(warning.dedup_key()) {
                self.log(
                    DiagnosticSeverity::Warning,
                    "Renderer",
                    warning.message.clone(),
                    now_ms,
                );
            }
        }
    }

    fn publish_programme_frame(&mut self, frame: &ComposedFrame) {
        let Some((width, height, bytes)) = frame.rgba_arc() else {
            return;
        };
        let Some(pixels) = FramePixels::from_arc_rgba8(width, height, bytes.clone()) else {
            return;
        };
        let transition = frame.transition.as_ref().map(|overlay| {
            format!(
                "{}@{:.2}",
                overlay.kind.as_str(),
                overlay.progress.clamp(0.0, 1.0)
            )
        });
        let output = OutputFrame {
            metadata: FrameMetadata {
                sequence: frame.sequence,
                surface: SurfaceKind::Programme,
                scene_id: frame.scene_id.clone(),
                width,
                height,
                pixel_format: frame.pixel_format,
                color_space: frame.color_space,
                timestamp_ms: frame.timestamp_ms,
                generation: frame.generation,
                backend: frame.backend.clone(),
                render_duration_us: frame.render_duration_us,
                transition,
            },
            pixels: std::sync::Arc::new(pixels),
            warnings: frame.warnings.clone(),
        };
        self.programme_hub.publish_video(ProgrammeVideoFrame {
            width,
            height,
            rgba: bytes.clone(),
            timestamp_ms: frame.timestamp_ms,
            sequence: frame.sequence,
        });
        self.network.publish_frame(
            width,
            height,
            bytes.clone(),
            frame.sequence,
            frame.timestamp_ms,
        );
        let outcome = self.programme_queue.push(output);
        if outcome.dropped()
            && self
                .logged_warnings
                .insert("programme-queue-drop".to_string())
        {
            let stats = self.programme_queue.stats();
            self.log(
                DiagnosticSeverity::Warning,
                "Output queue",
                format!(
                    "Programme frame queue full (capacity {}); dropping oldest frames so the compositor never blocks (total dropped: {}).",
                    stats.capacity, stats.dropped_frames
                ),
                frame.timestamp_ms,
            );
        }
    }

    // ----- Programme frame output queue ------------------------------------

    /// Sequence number assigned to the most recently composed frame.
    pub fn last_frame_sequence(&self) -> u64 {
        self.frame_sequence
    }

    pub fn programme_queue_stats(&self) -> FrameQueueStats {
        self.programme_queue.stats()
    }

    pub fn set_programme_queue_capacity(&mut self, capacity: usize) {
        self.programme_queue.set_capacity(capacity);
    }

    pub fn take_programme_frame(&mut self) -> Option<OutputFrame> {
        self.programme_queue.try_pop()
    }

    pub fn drain_programme_frames(&mut self, max: usize) -> Vec<OutputFrame> {
        self.programme_queue.drain(max)
    }

    pub fn latest_programme_frame(&self) -> Option<OutputFrame> {
        self.programme_queue.latest().cloned()
    }

    pub fn compositor_diagnostics(&self) -> CompositorDiagnostics {
        self.compositor.diagnostics()
    }

    pub fn source_snapshot(&self) -> SourceSnapshot {
        self.compositor.source_snapshot()
    }

    pub fn plan_cache_stats(&self) -> PlanCacheStats {
        PlanCacheStats {
            hits: self.plan_cache_hits,
            misses: self.plan_cache_misses,
            entries: self.plan_cache.len(),
            capacity: MAX_PLAN_CACHE_ENTRIES,
        }
    }

    /// Build a composition plan without submitting it to the compositor.
    pub fn plan_for_scene(&self, scene_id: &str, time_ms: f32) -> Option<CompositionPlan> {
        let scene = self.library.scene(scene_id)?;
        let (width, height) =
            parse_resolution(&self.output_settings.resolution).unwrap_or((1920, 1080));
        let options = CompositionOptions {
            time_ms,
            width,
            height,
            bindings: SlideBindings::default(),
        };
        Some(CompositionPlan::build(
            scene,
            &self.library.scenes,
            &options,
        ))
    }

    /// Simulated frame/telemetry observation for a live programme surface.
    fn observe_programme_frame(&mut self, now_ms: u64) {
        if self.session.phase == SessionPhase::Live {
            self.telemetry.simulated = true;
            self.telemetry.active = true;
            self.telemetry.frames_encoded = self.telemetry.frames_encoded.saturating_add(1);
            self.telemetry.fps = self.output_settings.fps as f32;
            self.telemetry.bitrate_kbps = self.output_settings.bitrate_kbps;
            self.telemetry.transport_packets_sent = self.transport.packets_sent();
            self.telemetry.audio_queue = 0;
            self.telemetry.encoder_queue = 0;
            self.telemetry.set_updated_at_ms(now_ms);
        }
    }

    /// Current activation graph for Preview and Programme surfaces.
    pub fn activation_snapshot(&mut self) -> ActivationSnapshot {
        if let Some(preview) = self.library.preview_scene().cloned() {
            self.activation
                .update_surface("preview", preview, &self.library.scenes);
        } else {
            self.activation.remove_surface("preview");
        }
        if let Some(active) = self.library.active_scene().cloned() {
            self.activation
                .update_surface("programme", active, &self.library.scenes);
        } else {
            self.activation.remove_surface("programme");
        }
        if let Some(editor) = self
            .media_editor_scene_id
            .as_deref()
            .and_then(|id| self.library.scene(id).cloned())
        {
            self.activation
                .update_surface("editor", editor, &self.library.scenes);
        } else {
            self.activation.remove_surface("editor");
        }
        self.activation.snapshot().clone()
    }

    /// Set the scene currently open in the editor so camera/media sources used
    /// by the editor preview are activated without pulling them into Programme.
    pub fn set_media_editor_scene(&mut self, scene_id: Option<String>) {
        self.media_editor_scene_id = scene_id;
    }

    // ----- Audio ------------------------------------------------------------

    pub fn set_audio_config(&mut self, config: AudioConfig, now_ms: u64) {
        let normalized = config.normalized();
        self.audio.set_config(normalized.clone());
        self.telemetry.audio_delay_ms = normalized.delay_ms;
        self.log(
            DiagnosticSeverity::Info,
            "Audio",
            format!(
                "Audio input: {} · gain {:.0}% · scene gain {:.0}% · delay {} ms",
                normalized.source.label(),
                normalized.effective_microphone_gain() * 100.0,
                normalized.effective_scene_gain() * 100.0,
                normalized.delay_ms
            ),
            now_ms,
        );
        self.emit(CoreEvent::AudioChanged);
    }

    pub fn update_audio_config<F>(&mut self, update: F, now_ms: u64)
    where
        F: FnOnce(&mut AudioConfig),
    {
        let mut config = self.audio.config.clone();
        update(&mut config);
        self.set_audio_config(config, now_ms);
    }

    pub fn set_audio_source(&mut self, source: AudioSourceSetting, now_ms: u64) {
        self.update_audio_config(|config| config.source = source, now_ms);
    }

    pub fn set_audio_delay_ms(&mut self, delay_ms: i64, now_ms: u64) {
        let clamped = clamp_audio_delay_ms(delay_ms);
        self.update_audio_config(|config| config.delay_ms = clamped, now_ms);
    }

    pub fn set_microphone_gain(&mut self, gain: f32, now_ms: u64) {
        self.update_audio_config(|config| config.gain = gain, now_ms);
    }

    pub fn set_scene_gain(&mut self, gain: f32, now_ms: u64) {
        self.update_audio_config(|config| config.scene_gain = gain, now_ms);
    }

    pub fn set_microphone_muted(&mut self, muted: bool, now_ms: u64) {
        self.update_audio_config(|config| config.muted = muted, now_ms);
    }

    pub fn set_scene_muted(&mut self, muted: bool, now_ms: u64) {
        self.update_audio_config(|config| config.scene_muted = muted, now_ms);
    }

    /// Audio channels discovered from the Programme (active) scene graph.
    pub fn programme_audio_channels(&self) -> Vec<AudioChannel> {
        match self.library.active_scene() {
            Some(scene) => self.audio.discover_channels(scene, &self.library.scenes),
            None => Vec::new(),
        }
    }

    /// Audio channels discovered from the Preview scene graph.
    pub fn preview_audio_channels(&self) -> Vec<AudioChannel> {
        match self.library.preview_scene() {
            Some(scene) => self.audio.discover_channels(scene, &self.library.scenes),
            None => Vec::new(),
        }
    }

    pub fn programme_mix_levels(&self) -> MixLevels {
        let channels = self.programme_audio_channels();
        self.audio.mix_levels(&channels)
    }

    pub fn preview_mix_levels(&self) -> MixLevels {
        let channels = self.preview_audio_channels();
        self.audio.mix_levels(&channels)
    }

    pub fn set_channel_gain(&mut self, key: &str, gain: f32, now_ms: u64) {
        self.audio.set_channel_gain(key, gain);
        self.log(
            DiagnosticSeverity::Info,
            "Audio",
            format!(
                "Channel gain set to {:.0}%",
                crate::audio::clamp_gain(gain) * 100.0
            ),
            now_ms,
        );
        self.emit(CoreEvent::AudioChanged);
    }

    pub fn set_channel_muted(&mut self, key: &str, muted: bool, now_ms: u64) {
        self.audio.set_channel_muted(key, muted);
        self.log(
            DiagnosticSeverity::Info,
            "Audio",
            format!("Mixer channel {}", if muted { "muted" } else { "unmuted" }),
            now_ms,
        );
        self.emit(CoreEvent::AudioChanged);
    }

    /// Whether the Programme scene has any audible scene audio.
    pub fn programme_has_scene_audio(&self) -> bool {
        match self.library.active_scene() {
            Some(scene) => self.audio.has_scene_audio(scene, &self.library.scenes),
            None => false,
        }
    }

    /// The encoder-facing input chosen by the current audio setting.
    pub fn encoder_audio_input(&self) -> Option<ResolvedAudioInput> {
        self.audio
            .config
            .resolve_encoder_input(self.programme_has_scene_audio())
    }

    pub fn audio_status(&self) -> AudioInputStatus {
        let has_scene_audio = self.programme_has_scene_audio();
        let graph_source = self.audio.config.graph_source(has_scene_audio);
        let engine_started = self.media.is_started();
        let has_input = if engine_started {
            self.encoder_audio_input().is_some()
                && self.session.phase != SessionPhase::Error
                && (matches!(
                    self.audio.config.source,
                    AudioSourceSetting::Device | AudioSourceSetting::Mix
                ) || (matches!(self.audio.config.source, AudioSourceSetting::Program)
                    && has_scene_audio))
        } else {
            self.session.is_live() && self.encoder_audio_input().is_some()
        };
        AudioInputStatus {
            active: has_input,
            source: graph_source.unwrap_or(crate::audio::AudioGraphSource::Device),
            device_id: self.audio.config.device_id.clone(),
            delay_ms: self.audio.config.delay_ms,
            restarts: self.media.total_audio_restarts() as u32,
            error: None,
            mock: !engine_started,
        }
    }

    // ----- Native media engine (audio/video, capture, decoding, sync) -----

    pub fn media_engine_started(&self) -> bool {
        self.media.is_started()
    }

    pub fn start_media_engine(&mut self, now_ms: u64) {
        if self.media.is_started() {
            return;
        }
        self.media.start(now_ms);
        if let Some(frame_store) = self.media.frames_payload() {
            self.render_media_frames = frame_store;
            self.compositor
                .set_media_frame_store(self.render_media_frames.clone());
        }
        self.sync_media(now_ms);
        let catalog = self.media.catalog();
        self.log(
            DiagnosticSeverity::Info,
            "Media",
            format!(
                "Native media engine started ({}): {} audio input(s), {} audio output(s), {} camera(s){}.",
                self.media.platform_name(),
                catalog.audio_inputs.len(),
                catalog.audio_outputs.len(),
                catalog.cameras.len(),
                if catalog.errors.is_empty() {
                    String::new()
                } else {
                    format!(" · {}", catalog.errors.join("; "))
                }
            ),
            now_ms,
        );
        self.emit(CoreEvent::AudioChanged);
        self.emit(CoreEvent::DiagnosticsChanged);
    }

    pub fn stop_media_engine(&mut self) {
        self.media.stop();
        self.emit(CoreEvent::AudioChanged);
    }

    pub fn refresh_media_devices(&mut self, now_ms: u64) {
        self.media.refresh_catalog(now_ms);
        self.log(
            DiagnosticSeverity::Info,
            "Media",
            format!(
                "Device catalog refreshed: {} inputs, {} outputs, {} cameras",
                self.media.catalog().audio_inputs.len(),
                self.media.catalog().audio_outputs.len(),
                self.media.catalog().cameras.len()
            ),
            now_ms,
        );
        if self.media.is_started() {
            self.sync_media(now_ms);
        }
        self.emit(CoreEvent::AudioChanged);
        self.emit(CoreEvent::DiagnosticsChanged);
    }

    pub fn media_device_catalog(&self) -> &MediaDeviceCatalog {
        self.media.catalog()
    }

    /// Persisted NDI receive options applied to all native NDI capture sessions.
    pub fn ndi_receive_config(&self) -> &NdiReceiveConfig {
        &self.ndi_config
    }

    /// Update NDI receive options. Changing bandwidth/format/audio recreates
    /// affected NDI sessions so the new settings take effect immediately.
    pub fn set_ndi_receive_config(&mut self, config: NdiReceiveConfig, now_ms: u64) -> bool {
        let normalized = config.normalized();
        if self.ndi_config == normalized {
            return false;
        }
        self.ndi_config = normalized.clone();
        self.log(
            DiagnosticSeverity::Info,
            "Media",
            format!(
                "NDI receive settings: {} · {} · audio {}",
                normalized.bandwidth.label(),
                normalized.color_format.label(),
                if normalized.audio_enabled {
                    "enabled"
                } else {
                    "disabled"
                }
            ),
            now_ms,
        );
        if self.media.is_started() {
            self.sync_media(now_ms);
        }
        self.sync_network_state(now_ms);
        self.emit(CoreEvent::AudioChanged);
        self.emit(CoreEvent::DiagnosticsChanged);
        true
    }

    pub fn audio_monitor_settings(&self) -> &AudioMonitorSettings {
        self.media.monitor_settings()
    }

    pub fn set_audio_monitor_enabled(&mut self, enabled: bool, now_ms: u64) {
        self.media
            .update_monitor_settings(|settings| settings.enabled = enabled);
        self.log(
            DiagnosticSeverity::Info,
            "Audio",
            format!(
                "Audio monitoring {}",
                if enabled { "enabled" } else { "disabled" }
            ),
            now_ms,
        );
        if self.media.is_started() {
            self.sync_media(now_ms);
        }
        self.emit(CoreEvent::AudioChanged);
    }

    pub fn select_audio_monitor_device(&mut self, device_id: &str, now_ms: u64) {
        let device = device_id.trim().to_string();
        self.media
            .update_monitor_settings(|settings| settings.device_id = device.clone());
        let name = self
            .media
            .catalog()
            .output_device(&device)
            .map(|device| device.name.clone())
            .unwrap_or_else(|| {
                if device.is_empty() {
                    "system default".into()
                } else {
                    device
                }
            });
        self.log(
            DiagnosticSeverity::Info,
            "Audio",
            format!("Monitor output selected: {name}"),
            now_ms,
        );
        if self.media.is_started() {
            self.sync_media(now_ms);
        }
        self.emit(CoreEvent::AudioChanged);
    }

    pub fn set_audio_monitor_volume(&mut self, volume: f32, now_ms: u64) {
        self.media
            .update_monitor_settings(|settings| settings.volume = volume);
        let volume = self.media.monitor_settings().volume;
        self.log(
            DiagnosticSeverity::Info,
            "Audio",
            format!("Monitor volume set to {:.0}%", volume * 100.0),
            now_ms,
        );
        if self.media.is_started() {
            self.sync_media(now_ms);
        }
        self.emit(CoreEvent::AudioChanged);
    }

    pub fn select_audio_input_device(&mut self, device_id: &str, now_ms: u64) {
        let device = device_id.trim().to_string();
        self.update_audio_config(|config| config.device_id = device, now_ms);
        if self.media.is_started() {
            self.sync_media(now_ms);
        }
    }

    /// Build the current scene/config source requirements and reconcile the
    /// native media engine. Called every tick while the engine is running.
    pub fn sync_media(&mut self, now_ms: u64) {
        if !self.media.is_started() {
            return;
        }
        let requirements = self.build_media_requirements(now_ms);
        self.media.sync(&requirements, now_ms);
        self.telemetry.audio_restarts = self.media.total_audio_restarts() as u32;
        self.telemetry.av_sync_offset_ms =
            self.media
                .latest_av_offset_ms()
                .round()
                .clamp(i32::MIN as f32, i32::MAX as f32) as i32;
        self.programme_hub
            .set_configured_audio_offset_ms(self.audio.config.delay_ms);
        self.telemetry.set_updated_at_ms(now_ms);
    }

    fn build_media_requirements(&self, now_ms: u64) -> MediaRequirements {
        let scenes_by_id: HashMap<String, SceneDocument> = self.library.scene_map();
        let mut video_sources: HashMap<String, VideoSourceRequirement> = HashMap::new();
        let mut roots: Vec<SceneDocument> = Vec::new();
        if let Some(active) = self.library.active_scene() {
            roots.push(active.clone());
            if let Some(transition) = self.transition.active() {
                if let Some(from_scene) = self.library.scene(&transition.from_scene_id) {
                    roots.push(from_scene.clone());
                }
            }
        }
        if let Some(preview) = self.library.preview_scene() {
            roots.push(preview.clone());
        }
        if let Some(editor) = self
            .media_editor_scene_id
            .as_deref()
            .and_then(|id| self.library.scene(id))
        {
            roots.push(editor.clone());
        }
        for root in roots {
            for (_, element) in collect_visible_elements(&root, &scenes_by_id) {
                let base = element.base();
                match element {
                    SceneElement::Camera(camera) => {
                        let device = if camera.device_id.is_empty() {
                            "default".to_string()
                        } else {
                            camera.device_id.clone()
                        };
                        let key = format!("camera:{device}");
                        video_sources.entry(key.clone()).or_insert_with(|| {
                            VideoSourceRequirement {
                                key,
                                label: base.name.clone(),
                                kind: VideoSourceKind::Camera,
                                device_id: camera.device_id.clone(),
                                element_id: base.id.clone(),
                                src: String::new(),
                                requested_width: camera.width,
                                requested_height: camera.height,
                                requested_fps: camera.fps,
                                loop_playback: false,
                                audio_enabled: false,
                                volume: 0.0,
                                playback_rate: 1.0,
                            }
                        });
                    }
                    SceneElement::VideoDevice(video) => {
                        let device = if video.device_id.is_empty() {
                            "default".to_string()
                        } else {
                            video.device_id.clone()
                        };
                        let key = format!("video:{device}");
                        video_sources.entry(key.clone()).or_insert_with(|| {
                            VideoSourceRequirement {
                                key,
                                label: base.name.clone(),
                                kind: VideoSourceKind::VideoDevice,
                                device_id: video.device_id.clone(),
                                element_id: base.id.clone(),
                                src: String::new(),
                                requested_width: video.width,
                                requested_height: video.height,
                                requested_fps: video.fps,
                                loop_playback: false,
                                audio_enabled: false,
                                volume: 0.0,
                                playback_rate: 1.0,
                            }
                        });
                    }
                    SceneElement::Media(media) => {
                        let key = format!("media:{}", base.id);
                        video_sources.entry(key.clone()).or_insert_with(|| {
                            VideoSourceRequirement {
                                key,
                                label: base.name.clone(),
                                kind: VideoSourceKind::MediaFile,
                                device_id: String::new(),
                                element_id: base.id.clone(),
                                src: media.src.clone(),
                                requested_width: 0,
                                requested_height: 0,
                                requested_fps: 0,
                                loop_playback: media.loop_playback,
                                audio_enabled: media.audio_enabled,
                                volume: media.volume,
                                playback_rate: 1.0,
                            }
                        });
                    }
                    SceneElement::Display(capture) | SceneElement::Window(capture) => {
                        if !capture.source_id.trim().is_empty() {
                            let is_window = matches!(element, SceneElement::Window(_));
                            let key = format!("desktop:{}", capture.source_id);
                            let requested_width = base.frame.width.round().max(0.0) as u32;
                            let requested_height = base.frame.height.round().max(0.0) as u32;
                            video_sources.entry(key.clone()).or_insert_with(|| {
                                VideoSourceRequirement {
                                    key,
                                    label: base.name.clone(),
                                    kind: if is_window {
                                        VideoSourceKind::Window
                                    } else {
                                        VideoSourceKind::Display
                                    },
                                    device_id: capture.source_id.clone(),
                                    element_id: base.id.clone(),
                                    src: capture.source_name.clone().unwrap_or_default(),
                                    requested_width: if requested_width >= 160 {
                                        requested_width
                                    } else {
                                        0
                                    },
                                    requested_height: if requested_height >= 90 {
                                        requested_height
                                    } else {
                                        0
                                    },
                                    requested_fps: 30,
                                    loop_playback: false,
                                    audio_enabled: false,
                                    volume: 0.0,
                                    playback_rate: 1.0,
                                }
                            });
                        }
                    }
                    SceneElement::Browser(browser) => {
                        let key = format!("browser:{}:{}", base.id, browser.url);
                        let kind = if element.ndi_source().is_some() {
                            VideoSourceKind::Ndi
                        } else {
                            VideoSourceKind::Browser
                        };
                        let requested_width = base.frame.width.round().max(0.0) as u32;
                        let requested_height = base.frame.height.round().max(0.0) as u32;
                        let requested_fps =
                            browser.frame_rate.unwrap_or(30.0).round().clamp(1.0, 60.0) as u32;
                        let ndi_name = element.ndi_source().unwrap_or_default();
                        video_sources.entry(key.clone()).or_insert_with(|| {
                            VideoSourceRequirement {
                                key,
                                label: base.name.clone(),
                                kind,
                                device_id: ndi_name,
                                element_id: base.id.clone(),
                                src: if kind == VideoSourceKind::Ndi {
                                    String::new()
                                } else {
                                    browser.url.clone()
                                },
                                requested_width: if requested_width >= 160 {
                                    requested_width
                                } else {
                                    0
                                },
                                requested_height: if requested_height >= 90 {
                                    requested_height
                                } else {
                                    0
                                },
                                requested_fps,
                                loop_playback: false,
                                audio_enabled: false,
                                volume: 0.0,
                                playback_rate: 1.0,
                            }
                        });
                    }
                    _ => {}
                }
            }
        }
        // Studio slide media backgrounds/foreground media use the same native
        // file decoder; the render mirror reads their frames from the shared
        // frame store just like scene media layers.
        for (label, studio) in [
            ("preview", self.studio_state.preview.as_ref()),
            ("programme", self.studio_state.programme.as_ref()),
        ] {
            let Some(studio) = studio else {
                continue;
            };
            let Some(effective) = content::resolve_effective_background(
                Some(&studio.slide),
                &studio.theme,
                studio.item_background.as_ref(),
                studio.global_background.as_ref(),
            ) else {
                continue;
            };
            if !effective.is_video() {
                continue;
            }
            let key = format!("studio:{label}:bg");
            let is_programme = label == "programme";
            let pure = effective.is_pure_media;
            let audio_enabled = is_programme && pure;
            let volume = if is_programme {
                self.studio_media_volume.clamp(0.0, 1.0)
            } else {
                0.0
            };
            let playback_rate = if is_programme && pure {
                self.studio_media_rate.clamp(0.25, 4.0)
            } else {
                1.0
            };
            let loop_playback = if pure {
                self.studio_media_loop.unwrap_or(false)
            } else {
                true
            };
            video_sources.entry(key.clone()).or_insert_with(|| VideoSourceRequirement {
                key,
                label: if pure {
                    "Live media".to_owned()
                } else {
                    "Slide background".to_owned()
                },
                kind: VideoSourceKind::MediaFile,
                device_id: String::new(),
                element_id: format!("studio-{label}-background"),
                src: effective.source.clone(),
                requested_width: 0,
                requested_height: 0,
                requested_fps: 0,
                loop_playback,
                audio_enabled,
                volume,
                playback_rate,
            });
        }
        let mut video_list: Vec<VideoSourceRequirement> = video_sources.into_values().collect();
        video_list.sort_by(|a, b| a.key.cmp(&b.key));

        let mut audio_channels = Vec::new();
        if let Some(active) = self.library.active_scene() {
            for channel in self.audio.discover_channels(active, &self.library.scenes) {
                let source = match channel.kind {
                    crate::audio::AudioChannelKind::AudioInput => {
                        let device_id = self
                            .library
                            .scene(&channel.scene_id)
                            .and_then(|scene| {
                                scene
                                    .elements
                                    .iter()
                                    .find(|element| element.id() == channel.element_id)
                            })
                            .and_then(|element| match element {
                                SceneElement::AudioInput(input) => Some(input.device_id.clone()),
                                _ => None,
                            })
                            .unwrap_or_default();
                        AudioChannelSource::SceneInput { device_id }
                    }
                    crate::audio::AudioChannelKind::Media => AudioChannelSource::Media {
                        source_key: format!("media:{}", channel.element_id),
                    },
                    crate::audio::AudioChannelKind::Ndi => {
                        let source_key = self
                            .library
                            .scene(&channel.scene_id)
                            .and_then(|scene| {
                                scene
                                    .elements
                                    .iter()
                                    .find(|element| element.id() == channel.element_id)
                            })
                            .and_then(|element| match element {
                                SceneElement::Browser(browser)
                                    if browser.url.to_ascii_lowercase().starts_with("ndi://") =>
                                {
                                    Some(format!("browser:{}:{}", browser.base.id, browser.url))
                                }
                                _ => None,
                            })
                            .unwrap_or_default();
                        AudioChannelSource::Ndi { source_key }
                    }
                };
                audio_channels.push(AudioChannelRequirement {
                    key: channel.key,
                    label: channel.name,
                    kind: channel.kind,
                    source,
                    gain: channel.gain,
                    muted: channel.muted,
                    on_air: channel.on_air,
                });
            }
        }
        if self.programme_source == ProgrammeSource::Studio
            && let Some(studio) = self.studio_state.programme.as_ref()
            && !studio.black
            && !studio.cleared
            && let Some(effective) = content::resolve_effective_background(
                Some(&studio.slide),
                &studio.theme,
                studio.item_background.as_ref(),
                studio.global_background.as_ref(),
            )
            && effective.is_video()
            && effective.is_pure_media
        {
            let gain = self.studio_media_volume.clamp(0.0, 1.0);
            audio_channels.push(AudioChannelRequirement {
                key: "studio:programme:media".to_owned(),
                label: "Live media audio".to_owned(),
                kind: AudioChannelKind::Media,
                source: AudioChannelSource::Media {
                    source_key: "studio:programme:bg".to_owned(),
                },
                gain,
                muted: gain <= 0.0,
                on_air: true,
            });
        }
        audio_channels.sort_by(|a, b| a.key.cmp(&b.key));
        let monitor = self.media.monitor_settings().clone();
        MediaRequirements {
            video_sources: video_list,
            audio_channels,
            audio: AudioEngineSettings {
                mode: self.audio.config.source,
                input_device_id: self.audio.config.device_id.clone(),
                mic_gain: self.audio.config.gain,
                mic_muted: self.audio.config.muted,
                scene_gain: self.audio.config.scene_gain,
                scene_muted: self.audio.config.scene_muted,
                delay_ms: self.audio.config.delay_ms,
                monitor,
            },
            ndi: self.ndi_config.clone(),
            timestamp_ms: now_ms,
        }
    }

    pub fn media_diagnostics(&mut self) -> MediaDiagnostics {
        self.media.diagnostics()
    }

    pub fn media_source_status(
        &self,
        key: &str,
    ) -> Option<(crate::media::MediaSourcePhase, Option<String>)> {
        self.media.source_status(key)
    }

    pub fn media_source_diagnostics(
        &self,
        key: &str,
    ) -> Option<crate::media::VideoSourceDiagnostics> {
        self.media.source_diagnostics(key)
    }

    pub fn media_playback_for_element(&self, element_id: &str) -> Option<MediaPlaybackSnapshot> {
        self.media.media_playback(&format!("media:{element_id}"))
    }

    pub fn media_play_element(&mut self, element_id: &str, now_ms: u64) -> Result<(), String> {
        let key = format!("media:{element_id}");
        let result = self.media.media_play(&key);
        if result.is_ok() {
            self.log(
                DiagnosticSeverity::Info,
                "Media",
                "Media playback started",
                now_ms,
            );
        }
        result
    }

    pub fn media_pause_element(&mut self, element_id: &str, now_ms: u64) -> Result<(), String> {
        let key = format!("media:{element_id}");
        let result = self.media.media_pause(&key);
        if result.is_ok() {
            self.log(
                DiagnosticSeverity::Info,
                "Media",
                "Media playback paused",
                now_ms,
            );
        }
        result
    }

    pub fn media_stop_element(&mut self, element_id: &str, now_ms: u64) -> Result<(), String> {
        let key = format!("media:{element_id}");
        let result = self.media.media_stop(&key);
        if result.is_ok() {
            self.log(
                DiagnosticSeverity::Info,
                "Media",
                "Media playback stopped",
                now_ms,
            );
        }
        result
    }

    pub fn media_seek_element(
        &mut self,
        element_id: &str,
        position_ms: u64,
        now_ms: u64,
    ) -> Result<(), String> {
        let key = format!("media:{element_id}");
        let result = self.media.media_seek(&key, position_ms);
        if result.is_ok() {
            self.log(
                DiagnosticSeverity::Info,
                "Media",
                format!("Media seek to {position_ms} ms"),
                now_ms,
            );
        }
        result
    }

    pub fn media_set_loop_element(
        &mut self,
        element_id: &str,
        loop_playback: bool,
        now_ms: u64,
    ) -> Result<(), String> {
        let key = format!("media:{element_id}");
        let result = self.media.media_set_loop(&key, loop_playback);
        if result.is_ok() {
            self.log(
                DiagnosticSeverity::Info,
                "Media",
                format!("Media loop {}", if loop_playback { "on" } else { "off" }),
                now_ms,
            );
        }
        result
    }

    pub fn media_set_rate_element(
        &mut self,
        element_id: &str,
        rate: f32,
        now_ms: u64,
    ) -> Result<(), String> {
        let key = format!("media:{element_id}");
        let result = self.media.media_set_rate(&key, rate);
        if result.is_ok() {
            self.log(
                DiagnosticSeverity::Info,
                "Media",
                format!("Media speed {rate:.2}x"),
                now_ms,
            );
        }
        result
    }

    // ----- Live Studio media transport -------------------------------------

    fn studio_media_transport_key() -> &'static str {
        "studio:programme:bg"
    }

    /// Current playback snapshot for the live foreground media/background video.
    pub fn studio_media_playback(&self) -> Option<MediaPlaybackSnapshot> {
        self.media.media_playback(Self::studio_media_transport_key())
    }

    /// Latest decoded video frame for a Studio surface background (used by
    /// previews/thumbnails when a video background is active).
    pub fn studio_background_frame(
        &self,
        surface: Surface,
    ) -> Option<std::sync::Arc<crate::media::VideoFrame>> {
        let key = match surface {
            Surface::Preview => "studio:preview:bg",
            Surface::Programme => "studio:programme:bg",
        };
        self.render_media_frames.latest(key)
    }

    pub fn studio_media_play(&mut self, now_ms: u64) -> Result<(), String> {
        let result = self.media.media_play(Self::studio_media_transport_key());
        if result.is_ok() {
            self.log(DiagnosticSeverity::Info, "Media", "Live media playback started", now_ms);
        }
        result
    }

    pub fn studio_media_pause(&mut self, now_ms: u64) -> Result<(), String> {
        let result = self.media.media_pause(Self::studio_media_transport_key());
        if result.is_ok() {
            self.log(DiagnosticSeverity::Info, "Media", "Live media playback paused", now_ms);
        }
        result
    }

    pub fn studio_media_stop(&mut self, now_ms: u64) -> Result<(), String> {
        let result = self.media.media_stop(Self::studio_media_transport_key());
        if result.is_ok() {
            self.log(DiagnosticSeverity::Info, "Media", "Live media playback stopped", now_ms);
        }
        result
    }

    pub fn studio_media_restart(&mut self, now_ms: u64) -> Result<(), String> {
        self.media.media_seek(Self::studio_media_transport_key(), 0)?;
        self.media.media_play(Self::studio_media_transport_key())?;
        self.log(DiagnosticSeverity::Info, "Media", "Live media restart", now_ms);
        Ok(())
    }

    pub fn studio_media_seek(&mut self, position_ms: u64, now_ms: u64) -> Result<(), String> {
        let result = self.media.media_seek(Self::studio_media_transport_key(), position_ms);
        if result.is_ok() {
            self.log(
                DiagnosticSeverity::Info,
                "Media",
                format!("Live media seek to {position_ms} ms"),
                now_ms,
            );
        }
        result
    }

    pub fn studio_media_set_loop(&mut self, loop_playback: bool) -> Result<(), String> {
        self.studio_media_loop = Some(loop_playback);
        let _ = self
            .media
            .media_set_loop(Self::studio_media_transport_key(), loop_playback);
        Ok(())
    }

    pub fn studio_media_volume(&self) -> f32 {
        self.studio_media_volume
    }

    pub fn studio_media_set_volume(&mut self, volume: f32, now_ms: u64) -> Result<(), String> {
        let volume = if volume.is_finite() {
            volume.clamp(0.0, 1.0)
        } else {
            1.0
        };
        self.studio_media_volume = volume;
        let result = self.media.media_set_volume(Self::studio_media_transport_key(), volume);
        if self.media.is_started() {
            self.sync_media(now_ms);
        }
        result
    }

    pub fn studio_media_rate(&self) -> f32 {
        self.studio_media_rate
    }

    pub fn studio_media_set_rate(&mut self, rate: f32, now_ms: u64) -> Result<(), String> {
        let rate = if rate.is_finite() {
            rate.clamp(0.25, 4.0)
        } else {
            1.0
        };
        self.studio_media_rate = rate;
        let result = self.media.media_set_rate(Self::studio_media_transport_key(), rate);
        if self.media.is_started() {
            self.sync_media(now_ms);
        }
        result
    }

    // ----- Output & recording settings --------------------------------------

    /// Validate and replace output/recording settings. Changing settings while
    /// a session is active is refused so the running encoder configuration
    /// never silently diverges from what the UI shows.
    pub fn set_output_settings(
        &mut self,
        settings: OutputSettings,
        now_ms: u64,
    ) -> Result<ValidatedStreamSettings, ConfigError> {
        let broadcast = self.broadcast.snapshot();
        if self.session.is_active() || broadcast.streaming_active() || broadcast.recording_active()
        {
            return Err(ConfigError::new(
                "session",
                "Stop the broadcast or recording before changing output settings.",
            ));
        }
        let validated = settings.validate()?;
        self.output_settings = settings;
        self.telemetry.target_fps = validated.fps;
        self.telemetry.bitrate_kbps = self.output_settings.bitrate_kbps;
        self.telemetry.simulated = true;
        self.log(
            DiagnosticSeverity::Info,
            "Output",
            format!(
                "Output set to {} at {} fps, {} kbps, {}, recording {} ({})",
                validated.resolution,
                validated.fps,
                validated.bitrate_kbps,
                self.output_settings.encoder.label(),
                self.output_settings.recording_format.label(),
                self.output_settings.recording_quality.label()
            ),
            now_ms,
        );
        self.emit(CoreEvent::OutputSettingsChanged);
        Ok(validated)
    }

    pub fn update_output_settings<F>(
        &mut self,
        update: F,
        now_ms: u64,
    ) -> Result<ValidatedStreamSettings, ConfigError>
    where
        F: FnOnce(&mut OutputSettings),
    {
        let mut draft = self.output_settings.clone();
        update(&mut draft);
        self.set_output_settings(draft, now_ms)
    }

    pub fn select_destination(&mut self, id: &str, now_ms: u64) -> Result<(), ConfigError> {
        self.outputs.select_destination(id)?;
        let name = self
            .outputs
            .selected_destination()
            .map(|destination| destination.name.clone())
            .unwrap_or_default();
        self.log(
            DiagnosticSeverity::Info,
            "Output",
            format!("Destination selected: {name}"),
            now_ms,
        );
        self.emit(CoreEvent::DestinationsChanged);
        Ok(())
    }

    pub fn add_destination(
        &mut self,
        destination: Destination,
        now_ms: u64,
    ) -> Result<String, ConfigError> {
        let name = destination.name.clone();
        let id = self.outputs.add_destination(destination)?;
        self.log(
            DiagnosticSeverity::Info,
            "Output",
            format!("Added destination '{name}'"),
            now_ms,
        );
        self.emit(CoreEvent::DestinationsChanged);
        Ok(id)
    }

    pub fn update_destination(
        &mut self,
        destination: Destination,
        now_ms: u64,
    ) -> Result<(), ConfigError> {
        let name = destination.name.clone();
        self.outputs.update_destination(destination)?;
        self.log(
            DiagnosticSeverity::Info,
            "Output",
            format!("Updated destination '{name}'"),
            now_ms,
        );
        self.emit(CoreEvent::DestinationsChanged);
        Ok(())
    }

    pub fn remove_destination(&mut self, id: &str, now_ms: u64) -> Result<(), ConfigError> {
        let name = self
            .outputs
            .destination(id)
            .map(|destination| destination.name.clone())
            .unwrap_or_default();
        self.outputs.remove_destination(id)?;
        self.log(
            DiagnosticSeverity::Info,
            "Output",
            format!("Removed destination '{name}'"),
            now_ms,
        );
        self.emit(CoreEvent::DestinationsChanged);
        Ok(())
    }

    // ----- Broadcast session ------------------------------------------------

    /// Begin a broadcast session: validate configuration, move to
    /// `Connecting`, and ask the transport to connect.
    pub fn start_stream(&mut self, now_ms: u64) -> Result<(), BroadcastError> {
        if self.session.is_active() {
            return Err(BroadcastError::InvalidState(
                "A broadcast session is already active.".into(),
            ));
        }
        let destination = self
            .outputs
            .selected_destination()
            .cloned()
            .ok_or_else(|| ConfigError::new("destination", "Select a destination first."))?;
        destination.validate()?;
        let validated = self.output_settings.validate()?;
        self.session
            .start_connecting(now_ms, &destination.id)
            .map_err(BroadcastError::InvalidState)?;
        if let Err(error) = self.transport.connect(&destination, &validated) {
            let message = error.to_string();
            let _ = self.session.fail(&message, now_ms);
            self.outputs.set_destination_status(
                &destination.id,
                DestinationStatus::Error,
                Some(message.clone()),
            );
            self.log(
                DiagnosticSeverity::Error,
                "Session",
                format!("Could not connect to '{}': {message}", destination.name),
                now_ms,
            );
            self.emit(CoreEvent::SessionChanged(self.session.phase));
            return Err(BroadcastError::Transport(message));
        }
        self.outputs
            .set_destination_status(&destination.id, DestinationStatus::Connecting, None);
        self.telemetry = RuntimeTelemetry::simulated_idle(
            validated.fps,
            validated.bitrate_kbps,
            self.audio.config.delay_ms,
        );
        self.telemetry.reconnects = 0;
        self.telemetry.audio_restarts = 0;
        self.log(
            DiagnosticSeverity::Info,
            "Session",
            format!(
                "Connecting to '{}' via {} ({} fps, {} kbps, {})",
                destination.name,
                self.transport.name(),
                validated.fps,
                validated.bitrate_kbps,
                validated.resolution
            ),
            now_ms,
        );
        self.emit(CoreEvent::SessionChanged(self.session.phase));
        self.emit(CoreEvent::DestinationsChanged);
        Ok(())
    }

    /// Mark the connected session live (called when the transport confirms the
    /// stream is up; the mock transport is immediate).
    pub fn confirm_live(&mut self, now_ms: u64) -> Result<(), BroadcastError> {
        let destination_id = self
            .session
            .mark_live(now_ms)
            .map_err(BroadcastError::InvalidState)?;
        self.outputs
            .set_destination_status(&destination_id, DestinationStatus::Live, None);
        self.telemetry.active = true;
        self.telemetry.simulated = true;
        self.telemetry.fps = self.output_settings.fps as f32;
        self.telemetry.bitrate_kbps = self.output_settings.bitrate_kbps;
        self.telemetry.set_updated_at_ms(now_ms);
        let name = self
            .outputs
            .destination(&destination_id)
            .map(|destination| destination.name.clone())
            .unwrap_or_else(|| "destination".into());
        self.log(
            DiagnosticSeverity::Success,
            "Session",
            format!("Live to '{name}' (simulated with mock transport)"),
            now_ms,
        );
        self.emit(CoreEvent::SessionChanged(self.session.phase));
        self.emit(CoreEvent::DestinationsChanged);
        Ok(())
    }

    /// Convenience for the mock adapter path: connect then immediately go live.
    pub fn go_live(&mut self, now_ms: u64) -> Result<(), BroadcastError> {
        self.start_stream(now_ms)?;
        self.confirm_live(now_ms)
    }

    /// Report a transport drop while live, moving to `Reconnecting`.
    pub fn connection_lost(
        &mut self,
        reason: impl Into<String>,
        now_ms: u64,
    ) -> Result<(), BroadcastError> {
        let reason = reason.into();
        let destination_id = self
            .session
            .connection_lost(&reason)
            .map_err(BroadcastError::InvalidState)?;
        let _ = self.transport.close();
        self.outputs.set_destination_status(
            &destination_id,
            DestinationStatus::Reconnecting,
            Some(reason.clone()),
        );
        self.telemetry.simulated = true;
        self.telemetry.reconnects = self.telemetry.reconnects.saturating_add(1);
        self.telemetry.fps = 0.0;
        self.telemetry.set_updated_at_ms(now_ms);
        self.log(
            DiagnosticSeverity::Warning,
            "Session",
            format!("Connection lost: {reason}. Reconnecting."),
            now_ms,
        );
        self.emit(CoreEvent::SessionChanged(self.session.phase));
        self.emit(CoreEvent::DestinationsChanged);
        Ok(())
    }

    /// Re-establish a dropped transport and return to `Live`.
    pub fn reconnect(&mut self, now_ms: u64) -> Result<(), BroadcastError> {
        if self.session.phase != SessionPhase::Reconnecting {
            return Err(BroadcastError::InvalidState(
                "Only a reconnecting session can reconnect.".into(),
            ));
        }
        let destination_id =
            self.session.destination_id.clone().ok_or_else(|| {
                BroadcastError::InvalidState("No destination is attached.".into())
            })?;
        let destination = self
            .outputs
            .destination(&destination_id)
            .cloned()
            .ok_or_else(|| ConfigError::new("destination", "The destination no longer exists."))?;
        let validated = self.output_settings.validate()?;
        let _ = self.transport.close();
        if let Err(error) = self.transport.connect(&destination, &validated) {
            let message = error.to_string();
            self.outputs.set_destination_status(
                &destination_id,
                DestinationStatus::Error,
                Some(message.clone()),
            );
            self.log(
                DiagnosticSeverity::Warning,
                "Session",
                format!("Reconnect attempt failed: {message}"),
                now_ms,
            );
            self.emit(CoreEvent::DestinationsChanged);
            return Err(BroadcastError::Transport(message));
        }
        self.session
            .reconnect()
            .map_err(BroadcastError::InvalidState)?;
        self.outputs
            .set_destination_status(&destination_id, DestinationStatus::Live, None);
        self.telemetry.active = true;
        self.telemetry.fps = self.output_settings.fps as f32;
        self.telemetry.set_updated_at_ms(now_ms);
        self.log(
            DiagnosticSeverity::Success,
            "Session",
            format!("Reconnected to '{}'", destination.name),
            now_ms,
        );
        self.emit(CoreEvent::SessionChanged(self.session.phase));
        self.emit(CoreEvent::DestinationsChanged);
        Ok(())
    }

    /// Stop the active session cleanly. Recording, if running, is independent
    /// and remains active until stopped explicitly.
    pub fn stop_stream(&mut self, now_ms: u64) -> Result<(), BroadcastError> {
        let destination_id = self
            .session
            .stop(now_ms)
            .map_err(BroadcastError::InvalidState)?;
        let _ = self.transport.close();
        self.outputs
            .set_destination_status(&destination_id, DestinationStatus::Offline, None);
        self.telemetry.active = false;
        self.telemetry.fps = 0.0;
        self.telemetry.encoder_queue = 0;
        self.telemetry.audio_queue = 0;
        self.telemetry.set_updated_at_ms(now_ms);
        self.log(
            DiagnosticSeverity::Info,
            "Session",
            "Broadcast stopped",
            now_ms,
        );
        self.emit(CoreEvent::SessionChanged(self.session.phase));
        self.emit(CoreEvent::DestinationsChanged);
        Ok(())
    }

    /// Fatal error path: end the session in the `Error` phase.
    pub fn fail_stream(
        &mut self,
        message: impl Into<String>,
        now_ms: u64,
    ) -> Result<(), BroadcastError> {
        let message = message.into();
        let destination_id = self
            .session
            .fail(&message, now_ms)
            .map_err(BroadcastError::InvalidState)?;
        let _ = self.transport.close();
        self.outputs.set_destination_status(
            &destination_id,
            DestinationStatus::Error,
            Some(message.clone()),
        );
        self.telemetry.active = false;
        self.telemetry.fps = 0.0;
        self.telemetry.set_updated_at_ms(now_ms);
        self.log(
            DiagnosticSeverity::Error,
            "Session",
            format!("Broadcast failed: {message}"),
            now_ms,
        );
        self.emit(CoreEvent::SessionChanged(self.session.phase));
        self.emit(CoreEvent::DestinationsChanged);
        Ok(())
    }

    /// Return an ended or failed session to Offline so it can be restarted.
    pub fn reset_session(&mut self, now_ms: u64) {
        self.session.reset();
        self.log(
            DiagnosticSeverity::Info,
            "Session",
            "Session reset to offline",
            now_ms,
        );
        self.emit(CoreEvent::SessionChanged(self.session.phase));
    }

    // ----- Recording --------------------------------------------------------

    /// Start a simulated local recording. The planned path is recorded and a
    /// future RecordingWriter adapter will own the file.
    pub fn start_recording(&mut self, now_ms: u64) -> Result<RecordingState, BroadcastError> {
        let recording = self
            .outputs
            .begin_recording(&self.output_settings, now_ms)?;
        let path = recording.path.clone().unwrap_or_default();
        self.log(
            DiagnosticSeverity::Success,
            "Recording",
            format!("Recording started (mock file writer): {path}"),
            now_ms,
        );
        self.emit(CoreEvent::RecordingChanged(self.outputs.recording().status));
        Ok(recording)
    }

    pub fn stop_recording(&mut self, now_ms: u64) -> Result<RecordingState, BroadcastError> {
        let recording = self.outputs.finish_recording(now_ms)?;
        let path = recording.path.clone().unwrap_or_default();
        self.log(
            DiagnosticSeverity::Success,
            "Recording",
            format!("Recording finalized (mock file writer): {path}"),
            now_ms,
        );
        self.emit(CoreEvent::RecordingChanged(self.outputs.recording().status));
        Ok(recording)
    }

    pub fn fail_recording(&mut self, message: impl Into<String>, now_ms: u64) {
        let message = message.into();
        self.outputs.fail_recording(message.clone(), now_ms);
        self.log(
            DiagnosticSeverity::Error,
            "Recording",
            format!("Recording failed: {message}"),
            now_ms,
        );
        self.emit(CoreEvent::RecordingChanged(self.outputs.recording().status));
    }

    pub fn clear_recording(&mut self, now_ms: u64) {
        self.outputs.clear_recording();
        self.log(
            DiagnosticSeverity::Info,
            "Recording",
            "Recording status cleared",
            now_ms,
        );
        self.emit(CoreEvent::RecordingChanged(self.outputs.recording().status));
    }

    // ----- Phase 4 native broadcast engine (encode/stream/record) ------------

    pub fn broadcast_snapshot(&self) -> BroadcastSnapshot {
        self.broadcast.snapshot()
    }

    pub fn set_broadcast_engine_config(
        &mut self,
        config: BroadcastEngineConfig,
    ) -> Result<(), String> {
        self.broadcast.set_config(config)
    }

    /// Start real RTMP/RTMPS streaming for every enabled, validated
    /// destination. The controller thread supervises FFmpeg; this call only
    /// validates and queues the command.
    pub fn start_broadcast_streaming(&mut self, now_ms: u64) -> Result<(), BroadcastError> {
        let settings = self.output_settings.clone();
        settings.validate()?;
        if self.broadcast.snapshot().streaming_active() {
            return Err(BroadcastError::InvalidState(
                "Streaming is already active.".into(),
            ));
        }
        let destinations: Vec<Destination> = self
            .outputs
            .destinations()
            .iter()
            .filter(|destination| destination.enabled)
            .cloned()
            .collect();
        if destinations.is_empty() {
            return Err(BroadcastError::InvalidState(
                "Enable at least one streaming destination first.".into(),
            ));
        }
        for destination in &destinations {
            destination.validate()?;
        }
        self.broadcast
            .start_streaming(destinations.clone(), settings, now_ms)
            .map_err(BroadcastError::InvalidState)?;
        let names = destinations
            .iter()
            .map(|destination| destination.name.clone())
            .collect::<Vec<_>>()
            .join(", ");
        self.log(
            DiagnosticSeverity::Info,
            "Broadcast",
            format!("Streaming requested for: {names}"),
            now_ms,
        );
        self.emit(CoreEvent::DestinationsChanged);
        self.emit(CoreEvent::DiagnosticsChanged);
        Ok(())
    }

    pub fn stop_broadcast_streaming(&mut self, now_ms: u64) -> Result<(), BroadcastError> {
        self.broadcast
            .stop_streaming(now_ms)
            .map_err(BroadcastError::InvalidState)?;
        self.log(
            DiagnosticSeverity::Info,
            "Broadcast",
            "Streaming stop requested",
            now_ms,
        );
        self.emit(CoreEvent::DestinationsChanged);
        self.emit(CoreEvent::DiagnosticsChanged);
        Ok(())
    }

    pub fn start_broadcast_recording(&mut self, now_ms: u64) -> Result<(), BroadcastError> {
        let settings = self.output_settings.clone();
        settings.validate()?;
        if self.broadcast.snapshot().recording_active() {
            return Err(BroadcastError::InvalidState(
                "A recording is already active.".into(),
            ));
        }
        let path = crate::output::OutputManager::planned_recording_path(&settings, now_ms)?;
        self.broadcast
            .start_recording(settings, path.clone(), now_ms)
            .map_err(BroadcastError::InvalidState)?;
        self.log(
            DiagnosticSeverity::Info,
            "Recording",
            format!("Recording requested: {path}"),
            now_ms,
        );
        self.emit(CoreEvent::DiagnosticsChanged);
        Ok(())
    }

    pub fn stop_broadcast_recording(&mut self, now_ms: u64) -> Result<(), BroadcastError> {
        self.broadcast
            .stop_recording(now_ms)
            .map_err(BroadcastError::InvalidState)?;
        self.log(
            DiagnosticSeverity::Info,
            "Recording",
            "Recording stop requested (finalizing container)",
            now_ms,
        );
        self.emit(CoreEvent::DiagnosticsChanged);
        Ok(())
    }

    // ----- Diagnostics ------------------------------------------------------

    // ----- Phase 5 network distribution ------------------------------------

    pub fn network_snapshot(&self) -> NetworkSnapshot {
        self.network.snapshot()
    }

    pub fn network_config(&self) -> NetworkConfig {
        self.network.config()
    }

    pub fn set_network_config(&mut self, config: NetworkConfig) -> Result<(), String> {
        self.network.set_config(config)
    }

    pub fn start_network_server(&mut self, now_ms: u64) -> Result<(), String> {
        let config = self.network.config();
        self.network.start(config)?;
        self.log(
            DiagnosticSeverity::Info,
            "Network",
            format!(
                "Network server listening on {}:{} ({} display clients supported)",
                self.network.config().bind_address,
                self.network.config().port,
                self.network.config().max_clients
            ),
            now_ms,
        );
        self.sync_network_state(now_ms);
        self.emit(CoreEvent::DiagnosticsChanged);
        Ok(())
    }

    pub fn stop_network_server(&mut self, now_ms: u64) {
        self.network.stop();
        self.log(
            DiagnosticSeverity::Info,
            "Network",
            "Network server stopped",
            now_ms,
        );
        self.emit(CoreEvent::DiagnosticsChanged);
    }

    pub fn network_links(&self) -> Option<NetworkLinks> {
        self.network.links()
    }

    pub fn generate_network_token(
        &mut self,
        role: ClientKind,
        label: &str,
        ttl_ms: u64,
        now_ms: u64,
    ) -> Result<String, String> {
        let token = self.network.generate_token(role, label, ttl_ms)?;
        self.log(
            DiagnosticSeverity::Info,
            "Network",
            format!("Generated {} credential", role.label()),
            now_ms,
        );
        self.emit(CoreEvent::DiagnosticsChanged);
        Ok(token)
    }

    /// Configure the owner-only persistent credential vault for the network
    /// server. The app points this at the local config directory.
    pub fn set_network_token_vault_path(
        &mut self,
        path: Option<std::path::PathBuf>,
    ) -> Result<(), String> {
        self.network.set_token_vault_path(path)
    }

    /// Rotate a role's credential: revoke all existing credentials for that
    /// role and issue a fresh one. Token values are returned only to the
    /// caller and never logged.
    pub fn rotate_network_token(
        &mut self,
        role: ClientKind,
        label: &str,
        ttl_ms: u64,
        now_ms: u64,
    ) -> Result<String, String> {
        let token = self.network.rotate_token(role, label, ttl_ms)?;
        self.log(
            DiagnosticSeverity::Info,
            "Network",
            format!("Rotated {} credential", role.label()),
            now_ms,
        );
        self.emit(CoreEvent::DiagnosticsChanged);
        Ok(token)
    }

    pub fn revoke_network_token(&mut self, id: u64, now_ms: u64) -> bool {
        let revoked = self.network.revoke_token(id);
        if revoked {
            self.log(
                DiagnosticSeverity::Info,
                "Network",
                "Revoked network credential",
                now_ms,
            );
            self.emit(CoreEvent::DiagnosticsChanged);
        }
        revoked
    }

    pub fn disconnect_network_client(&mut self, id: u64, now_ms: u64) -> bool {
        let disconnected = self.network.disconnect_client(id);
        if disconnected {
            self.log(
                DiagnosticSeverity::Info,
                "Network",
                format!("Disconnected network client {id}"),
                now_ms,
            );
        }
        disconnected
    }

    fn process_network_commands(&mut self, now_ms: u64) {
        let commands = self.network.poll_commands();
        for PendingCommand { command, reply } in commands {
            let result: Result<serde_json::Value, String> = match command {
                NetworkCommand::TakeLive => match self.take_preview_live(now_ms) {
                    Some(result) => Ok(serde_json::json!(result)),
                    None => Err("Preview already matches Programme.".into()),
                },
                NetworkCommand::SelectPreview(scene_id) => {
                    if self.select_preview_scene(&scene_id, now_ms) {
                        Ok(serde_json::json!({ "sceneId": scene_id }))
                    } else {
                        Err("That scene no longer exists.".into())
                    }
                }
                NetworkCommand::StartStreaming => self
                    .start_broadcast_streaming(now_ms)
                    .map(|()| serde_json::json!({ "started": true }))
                    .map_err(|error| error.to_string()),
                NetworkCommand::StopStreaming => self
                    .stop_broadcast_streaming(now_ms)
                    .map(|()| serde_json::json!({ "stopped": true }))
                    .map_err(|error| error.to_string()),
                NetworkCommand::StartRecording => self
                    .start_broadcast_recording(now_ms)
                    .map(|()| serde_json::json!({ "started": true }))
                    .map_err(|error| error.to_string()),
                NetworkCommand::StopRecording => self
                    .stop_broadcast_recording(now_ms)
                    .map(|()| serde_json::json!({ "stopped": true }))
                    .map_err(|error| error.to_string()),
                NetworkCommand::StageMessage { message, flash } => {
                    self.network_stage_message = message;
                    self.network_stage_message_flash = flash;
                    Ok(serde_json::json!({ "updated": true }))
                }
                NetworkCommand::SpeakerNotes(notes) => {
                    self.network_speaker_notes = notes.chars().take(4000).collect();
                    Ok(serde_json::json!({ "updated": true }))
                }
                NetworkCommand::Countdown {
                    remaining,
                    running,
                    target,
                    title,
                } => {
                    self.network_countdown_base = remaining.clamp(-86400, 86400 * 7);
                    self.network_countdown_running = running;
                    self.network_countdown_anchor_ms = running.then_some(now_ms);
                    self.network_countdown_target = match target.as_str() {
                        "audience" => "audience",
                        "stage" => "stage",
                        _ => "both",
                    }
                    .into();
                    self.network_countdown_title = title.chars().take(80).collect();
                    Ok(serde_json::json!({ "updated": true }))
                }
                NetworkCommand::RefreshDevices => {
                    self.refresh_media_devices(now_ms);
                    Ok(serde_json::json!({ "updated": true }))
                }
            };
            let _ = reply.send(result);
        }
    }

    fn sync_network_state(&mut self, now_ms: u64) {
        let catalog = self.media.catalog();
        self.network.set_ndi_summary(NdiSummary {
            runtime: catalog.ndi_runtime.clone(),
            error: catalog.ndi_error.clone(),
            sources: catalog.ndi_sources.clone(),
            config: self.ndi_config.clone(),
        });
        let scene_text = |scene: Option<&SceneDocument>| -> String {
            let Some(scene) = scene else {
                return String::new();
            };
            let mut lines = Vec::new();
            for element in &scene.elements {
                if let SceneElement::Text(text) = element {
                    if !text.content.trim().is_empty() {
                        lines.push(text.content.trim().to_string());
                    }
                }
            }
            if lines.is_empty() {
                scene.name.clone()
            } else {
                lines.join("\n")
            }
        };
        let active = self.library.active_scene().cloned();
        let preview = self.library.preview_scene().cloned();
        let active_text = scene_text(active.as_ref());
        let preview_text = scene_text(preview.as_ref());
        let mut current_id = active.as_ref().map(|s| s.id.clone()).unwrap_or_default();
        let mut current_name = active.as_ref().map(|s| s.name.clone()).unwrap_or_default();
        let mut current_text = active_text.clone();
        let mut next_id = preview.as_ref().map(|s| s.id.clone()).unwrap_or_default();
        let mut next_name = preview.as_ref().map(|s| s.name.clone()).unwrap_or_default();
        let mut next_text = preview_text.clone();
        let mut current_reference = current_name.clone();
        let mut current_subtitle = String::new();
        let mut current_translation = String::new();
        let mut current_section = String::from("Scene");
        let mut current_notes = String::new();
        let mut next_reference = next_name.clone();
        let mut next_subtitle = String::new();
        let mut next_translation = String::new();
        let mut next_section = String::from("Scene");
        let source_label = self.programme_source.label().to_string();
        if self.programme_source == ProgrammeSource::Studio {
            current_id = self
                .studio_state
                .programme
                .as_ref()
                .map(|surface| surface.slide_id.clone())
                .unwrap_or_default();
            next_id = self
                .studio_state
                .preview
                .as_ref()
                .map(|surface| surface.slide_id.clone())
                .unwrap_or_default();
            if let Some(surface) = &self.studio_state.programme {
                current_name = surface.presentation_title.clone();
                current_reference = surface.presentation_title.clone();
                current_subtitle = surface.slide_name.clone();
                current_translation = studio_surface_translation(surface);
                current_section = if current_translation.is_empty() {
                    "Slide".to_owned()
                } else {
                    "Scripture".to_owned()
                };
                current_notes = surface.slide.notes.clone();
                current_text = studio_surface_text(surface, false);
            }
            if let Some(surface) = &self.studio_state.preview {
                next_name = surface.presentation_title.clone();
                next_reference = surface.presentation_title.clone();
                next_subtitle = surface.slide_name.clone();
                next_translation = studio_surface_translation(surface);
                next_section = if next_translation.is_empty() {
                    "Slide".to_owned()
                } else {
                    "Scripture".to_owned()
                };
                next_text = studio_surface_text(surface, false);
            }
        }
        let remaining = if self.network_countdown_running {
            let elapsed = self
                .network_countdown_anchor_ms
                .map(|anchor| now_ms.saturating_sub(anchor) / 1000)
                .unwrap_or(0) as i64;
            self.network_countdown_base.saturating_sub(elapsed)
        } else {
            self.network_countdown_base
        };
        let broadcast = self.broadcast.snapshot();
        let recording_status = broadcast.recording.status.label().to_string();
        let recording_path = broadcast.recording.path.clone();
        let notes = if self.network_speaker_notes.trim().is_empty() {
            current_notes.clone()
        } else {
            self.network_speaker_notes.clone()
        };
        let stage = StageState {
            current_scene_id: current_id.clone(),
            current_scene_name: current_name.clone(),
            current_text: current_text.clone(),
            next_scene_id: next_id.clone(),
            next_scene_name: next_name.clone(),
            next_text: next_text.clone(),
            programme_source: source_label,
            current_reference,
            current_subtitle,
            current_translation,
            current_section,
            current_notes,
            next_reference,
            next_subtitle,
            next_translation,
            next_section,
            notes,
            stage_message: self.network_stage_message.clone(),
            stage_message_flash: self.network_stage_message_flash,
            countdown_remaining: remaining,
            countdown_running: self.network_countdown_running,
            countdown_target: self.network_countdown_target.clone(),
            countdown_title: self.network_countdown_title.clone(),
            broadcast_phase: broadcast.phase.label().to_string(),
            recording_status: recording_status.clone(),
        };
        let diagnostics_tail = self
            .diagnostics
            .recent(8)
            .into_iter()
            .map(|entry| format!("[{}] {}", entry.category, entry.message))
            .collect();
        let remote = RemoteState {
            protocol: PROTOCOL.into(),
            version: PROTOCOL_VERSION,
            updated_at_ms: now_ms,
            session_live: self.session.is_live(),
            programme_scene_id: current_id,
            programme_scene_name: current_name,
            programme_text: current_text,
            preview_scene_id: next_id,
            preview_scene_name: next_name,
            preview_text: next_text,
            broadcast_phase: broadcast.phase.label().to_string(),
            streaming_destinations: broadcast.stats.streaming_destinations,
            recording_status,
            recording_path,
            stage,
            diagnostics_tail,
        };
        self.network.update_remote_state(remote);
    }

    pub fn diagnostics_snapshot(&mut self, now_ms: u64) -> DiagnosticsSnapshot {
        let activation = self.activation_snapshot();
        let transport_name = self.transport.name().to_string();
        let transport_is_mock = self.transport.is_mock();
        let compositor_diagnostics = self.compositor.diagnostics();
        let backend_name = self.compositor.name().to_string();
        let backend_produces_pixels = self.compositor.produces_pixels();
        let programme_queue = self.programme_queue.stats();
        let preview_transition_active = self.preview_transition.is_some();
        DiagnosticsSnapshot {
            generated_at_ms: now_ms,
            session_phase: self.session.phase.label().to_string(),
            session_destination: self.session.destination_id.clone(),
            backend_name,
            backend_produces_pixels,
            compositor: compositor_diagnostics,
            programme_queue,
            preview_transition_active,
            transport_name,
            transport_is_mock,
            active_scene_id: self.library.active_scene_id.clone(),
            preview_scene_id: self.library.preview_scene_id.clone(),
            active_source_keys: activation.active_source_keys,
            active_scene_ids: activation.active_scene_ids,
            scene_count: self.library.scenes.len(),
            audio_input: self
                .encoder_audio_input()
                .map(|input| input.label().to_string())
                .or_else(|| Some("Silent / no track".into())),
            telemetry: self.telemetry.clone(),
            entries: self.diagnostics.recent(80),
            output_settings: self.output_settings.clone(),
            recording_status: self.outputs.recording().status.label().to_string(),
            adapters_note: MOCK_ADAPTERS_NOTE.to_string(),
            media: self.media.diagnostics(),
            broadcast: self.broadcast.snapshot(),
            network: self.network.snapshot(),
        }
    }

    /// Clear the diagnostics event ring, leaving a single audit entry.
    pub fn clear_diagnostics(&mut self, now_ms: u64) {
        self.diagnostics.clear();
        self.log(
            DiagnosticSeverity::Info,
            "Diagnostics",
            "Event log cleared",
            now_ms,
        );
        self.emit(CoreEvent::DiagnosticsChanged);
    }

    /// Snapshot helper returning the scene map for callers that need lookups
    /// without borrowing internals.
    pub fn scene_map(&self) -> HashMap<String, SceneDocument> {
        self.library.scene_map()
    }

    /// Normalize arbitrary stream settings through the shared validator. Used
    /// by the Outputs screen when applying a custom resolution.
    pub fn validate_stream_settings(
        resolution: &str,
        fps: u32,
        bitrate_kbps: u32,
    ) -> Result<ValidatedStreamSettings, ConfigError> {
        normalize_stream_settings(resolution, fps, bitrate_kbps)
    }
}


fn studio_surface_text(surface: &StudioSurface, _preview: bool) -> String {
    if surface.black {
        return "BLACK".to_owned();
    }
    if surface.cleared {
        return String::new();
    }
    let mut lines = Vec::new();
    for element in &surface.slide.elements {
        if !element.visible || element.name.eq_ignore_ascii_case("Translation") {
            continue;
        }
        if let content::ElementKind::Text(text) = &element.kind {
            let content = text.content.trim();
            if !content.is_empty() {
                lines.push(content.to_string());
            }
        }
    }
    if lines.is_empty() {
        surface.slide_name.clone()
    } else {
        lines.join("\n")
    }
}

fn studio_surface_translation(surface: &StudioSurface) -> String {
    surface
        .slide
        .elements
        .iter()
        .find_map(|element| {
            if !element.visible || !element.name.eq_ignore_ascii_case("Translation") {
                return None;
            }
            match &element.kind {
                content::ElementKind::Text(text) if !text.content.trim().is_empty() => {
                    Some(text.content.trim().to_string())
                }
                _ => None,
            }
        })
        .unwrap_or_default()
}
