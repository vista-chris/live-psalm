//! Versioned application configuration.
//!
//! The configuration file is a small TOML document owned by the application.
//! Loading is deliberately careful:
//!
//! * an absent file yields defaults;
//! * an older file is migrated, backed up and atomically rewritten;
//! * an unreadable file is moved aside and defaults are returned with a warning;
//! * a file written by a newer build is never modified.
//!
//! The caller decides whether a recovered configuration is written back. The
//! application core does that during bootstrap so the next launch starts from
//! a valid, current-version file.

use std::fmt;
use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use chrono::Utc;
use serde::{Deserialize, Serialize};
use thiserror::Error;

/// Version written by this build and understood by the loader.
pub const CONFIG_VERSION: u32 = 3;

/// File name used below the platform configuration directory.
pub const CONFIG_FILE_NAME: &str = "config.toml";

/// Smallest supported outer window width in logical pixels.
pub const MIN_WINDOW_WIDTH: u16 = 1024;
/// Largest supported outer window width in logical pixels.
pub const MAX_WINDOW_WIDTH: u16 = 7680;
/// Smallest supported outer window height in logical pixels.
pub const MIN_WINDOW_HEIGHT: u16 = 700;
/// Largest supported outer window height in logical pixels.
pub const MAX_WINDOW_HEIGHT: u16 = 4320;
/// Default outer window width for a new configuration.
pub const DEFAULT_WINDOW_WIDTH: u16 = 1400;
/// Default outer window height for a new configuration.
pub const DEFAULT_WINDOW_HEIGHT: u16 = 900;

static TEMP_COUNTER: AtomicU64 = AtomicU64::new(0);

/// Colour theme selected by the operator.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ThemePreference {
    /// The default neutral graphite theme.
    Dark,
    /// A light variant of the same neutral interface.
    Light,
}

impl ThemePreference {
    /// Stable order used by settings surfaces and tests.
    pub const ALL: [Self; 2] = [Self::Dark, Self::Light];

    /// Operator-facing label.
    pub const fn label(self) -> &'static str {
        match self {
            Self::Dark => "Dark",
            Self::Light => "Light",
        }
    }

    /// Stable identifier used in configuration files and diagnostics.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Dark => "dark",
            Self::Light => "light",
        }
    }
}

impl fmt::Display for ThemePreference {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.as_str())
    }
}

/// Top-level module of the operator workspace.
///
/// Phase 1 used `overview`, `diagnostics` and `settings`. Configuration version
/// 2 migrates those values to `dashboard`, `activity` and `preferences`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NavigationSection {
    /// Application dashboard.
    Dashboard,
    /// Preview/program production workspace.
    LiveStudio,
    /// Presentation editor.
    Presentations,
    /// Native scene editor.
    SceneEditor,
    /// Media library.
    Media,
    /// Song library.
    Songs,
    /// Bible library.
    Bible,
    /// Service plan manager.
    Service,
    /// Display management.
    Displays,
    /// Streaming settings.
    Streaming,
    /// OBS integration settings.
    Obs,
    /// NDI integration settings.
    Ndi,
    /// Audio settings.
    Audio,
    /// Video settings.
    Video,
    /// Activity and diagnostics.
    Activity,
    /// Application preferences.
    Preferences,
}

/// Sidebar grouping for a navigation module.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum NavigationGroup {
    /// Overview at the top of the sidebar.
    Overview,
    /// Production modules.
    Production,
    /// Content libraries.
    Library,
    /// Output and integration settings.
    Connect,
    /// Application settings and diagnostics.
    System,
}

impl NavigationGroup {
    /// Operator-facing group label.
    pub const fn label(self) -> &'static str {
        match self {
            Self::Overview => "OVERVIEW",
            Self::Production => "PRODUCTION",
            Self::Library => "LIBRARY",
            Self::Connect => "CONNECT",
            Self::System => "SYSTEM",
        }
    }
}

impl NavigationSection {
    /// Stable order used by sidebar, keyboard shortcuts and tests.
    pub const ALL: [Self; 16] = [
        Self::Dashboard,
        Self::LiveStudio,
        Self::Presentations,
        Self::SceneEditor,
        Self::Service,
        Self::Media,
        Self::Songs,
        Self::Bible,
        Self::Displays,
        Self::Streaming,
        Self::Obs,
        Self::Ndi,
        Self::Audio,
        Self::Video,
        Self::Activity,
        Self::Preferences,
    ];

    /// Operator-facing label.
    pub const fn label(self) -> &'static str {
        match self {
            Self::Dashboard => "Dashboard",
            Self::LiveStudio => "Live Studio",
            Self::Presentations => "Presentations",
            Self::SceneEditor => "Scene Editor",
            Self::Media => "Media",
            Self::Songs => "Songs",
            Self::Bible => "Bible",
            Self::Service => "Service",
            Self::Displays => "Displays",
            Self::Streaming => "Streaming",
            Self::Obs => "OBS",
            Self::Ndi => "NDI",
            Self::Audio => "Audio",
            Self::Video => "Video",
            Self::Activity => "Activity",
            Self::Preferences => "Preferences",
        }
    }

    /// Short description shown below the module title.
    pub const fn description(self) -> &'static str {
        match self {
            Self::Dashboard => "Recent work, quick actions and application status",
            Self::LiveStudio => "Preview, scenes, audio and output control",
            Self::Presentations => "Slides, formatting, background and slide properties",
            Self::SceneEditor => "Layers, transform, crop, snapping and alignment",
            Self::Media => "Browse, search and preview the media library",
            Self::Songs => "Song library and lyric sections",
            Self::Bible => "Scripture reading and translation preview",
            Self::Service => "Order of service and run sheet",
            Self::Displays => "Outputs, screens and display mapping",
            Self::Streaming => "Stream destination and encoder settings",
            Self::Obs => "OBS Studio connection and scene items",
            Self::Ndi => "NDI discovery and source settings",
            Self::Audio => "Inputs, outputs, levels and monitoring",
            Self::Video => "Capture devices, formats and color",
            Self::Activity => "Core events, diagnostics and local paths",
            Self::Preferences => "Appearance, defaults and application information",
        }
    }

    /// Stable identifier used in configuration files and diagnostics.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Dashboard => "dashboard",
            Self::LiveStudio => "live_studio",
            Self::Presentations => "presentations",
            Self::SceneEditor => "scene_editor",
            Self::Media => "media",
            Self::Songs => "songs",
            Self::Bible => "bible",
            Self::Service => "service",
            Self::Displays => "displays",
            Self::Streaming => "streaming",
            Self::Obs => "obs",
            Self::Ndi => "ndi",
            Self::Audio => "audio",
            Self::Video => "video",
            Self::Activity => "activity",
            Self::Preferences => "preferences",
        }
    }

    /// Sidebar group for this module.
    pub const fn group(self) -> NavigationGroup {
        match self {
            Self::Dashboard => NavigationGroup::Overview,
            Self::LiveStudio | Self::Presentations | Self::SceneEditor | Self::Service => {
                NavigationGroup::Production
            }
            Self::Media | Self::Songs | Self::Bible => NavigationGroup::Library,
            Self::Displays | Self::Streaming | Self::Obs | Self::Ndi => NavigationGroup::Connect,
            Self::Audio | Self::Video | Self::Activity | Self::Preferences => {
                NavigationGroup::System
            }
        }
    }

    /// Keyboard shortcut label shown in menus and tooltips, if one is assigned.
    pub const fn shortcut(self) -> Option<&'static str> {
        match self {
            Self::Dashboard => Some("Ctrl+1"),
            Self::LiveStudio => Some("Ctrl+2"),
            Self::Presentations => Some("Ctrl+3"),
            Self::SceneEditor => Some("Ctrl+4"),
            Self::Media => Some("Ctrl+5"),
            Self::Songs => Some("Ctrl+6"),
            Self::Bible => Some("Ctrl+7"),
            Self::Service => Some("Ctrl+8"),
            Self::Displays => Some("Ctrl+9"),
            Self::Activity => Some("Ctrl+Shift+A"),
            Self::Preferences => Some("Ctrl+,"),
            _ => None,
        }
    }
}

impl fmt::Display for NavigationSection {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.as_str())
    }
}

/// Appearance preferences.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AppearanceConfig {
    /// Active theme.
    pub theme: ThemePreference,
}

impl Default for AppearanceConfig {
    fn default() -> Self {
        Self {
            theme: ThemePreference::Dark,
        }
    }
}

/// Navigation preferences. The active section is restored on the next launch.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NavigationConfig {
    /// Section that was open when the configuration was last saved.
    pub active_section: NavigationSection,
}

impl Default for NavigationConfig {
    fn default() -> Self {
        Self {
            active_section: NavigationSection::Dashboard,
        }
    }
}

/// Initial window geometry. Changes are persisted when the application closes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WindowConfig {
    /// Outer window width in logical pixels.
    pub width: u16,
    /// Outer window height in logical pixels.
    pub height: u16,
}

impl Default for WindowConfig {
    fn default() -> Self {
        Self {
            width: DEFAULT_WINDOW_WIDTH,
            height: DEFAULT_WINDOW_HEIGHT,
        }
    }
}

/// Scene editor and transition preferences.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SceneConfig {
    /// Snap layer moves to the grid.
    pub snap_enabled: bool,
    /// Snap grid spacing in logical scene pixels.
    pub snap_pixels: u32,
    /// Default scene transition kind.
    pub default_transition: String,
    /// Default scene transition duration in milliseconds.
    pub default_transition_ms: u16,
}

impl Default for SceneConfig {
    fn default() -> Self {
        Self {
            snap_enabled: true,
            snap_pixels: 10,
            default_transition: "fade".to_owned(),
            default_transition_ms: 400,
        }
    }
}

/// Non-secret streaming destination preferences. Stream keys are never written
/// to `config.toml`; the native credential store/entry owns them separately.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BroadcastDestinationConfig {
    /// Stable destination identifier from the native engine (when known).
    #[serde(default)]
    pub id: String,
    /// Display name.
    pub name: String,
    /// Platform preset identifier.
    pub platform: String,
    /// Transport protocol (`rtmp` or `rtmps`).
    pub protocol: String,
    /// Server URL without credentials.
    pub server_url: String,
    /// Whether the destination participates in streaming.
    pub enabled: bool,
    /// Verify TLS certificates for RTMPS.
    pub tls_verify: bool,
    /// Optional resolution override (`WxH`).
    #[serde(default)]
    pub resolution_override: Option<String>,
    /// Optional frame-rate override.
    #[serde(default)]
    pub fps_override: Option<u32>,
    /// Optional video bitrate override in kbps.
    #[serde(default)]
    pub video_bitrate_override_kbps: Option<u32>,
    /// Optional audio bitrate override in kbps.
    #[serde(default)]
    pub audio_bitrate_override_kbps: Option<u32>,
    /// Optional adaptive-bitrate override.
    #[serde(default)]
    pub adaptive_override: Option<bool>,
    /// Whether a secret credential is configured in secure storage. The secret
    /// value itself is never serialized into TOML.
    #[serde(default)]
    pub credential_configured: bool,
}

impl Default for BroadcastDestinationConfig {
    fn default() -> Self {
        Self {
            id: String::new(),
            name: String::new(),
            platform: "custom".to_owned(),
            protocol: "rtmp".to_owned(),
            server_url: String::new(),
            enabled: false,
            tls_verify: true,
            resolution_override: None,
            fps_override: None,
            video_bitrate_override_kbps: None,
            audio_bitrate_override_kbps: None,
            adaptive_override: None,
            credential_configured: false,
        }
    }
}

/// Broadcast encoder/recording/destination preferences. Secrets are excluded.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BroadcastConfig {
    /// Target video resolution (`WxH`).
    pub resolution: String,
    /// Target frame rate.
    pub fps: u32,
    /// Video bitrate in kbps.
    pub video_bitrate_kbps: u32,
    /// Audio bitrate in kbps.
    pub audio_bitrate_kbps: u32,
    /// Audio sample rate in Hz.
    pub audio_sample_rate: u32,
    /// Requested encoder identifier.
    pub encoder: String,
    /// Encoder speed preset.
    pub preset: String,
    /// Keyframe interval in seconds.
    pub keyframe_interval_sec: u32,
    /// Transport protocol.
    pub protocol: String,
    /// Recording container format.
    pub recording_format: String,
    /// Recording quality preset.
    pub recording_quality: String,
    /// Recording output directory.
    pub recording_dir: String,
    /// Enable adaptive bitrate profile switching.
    pub adaptive_bitrate: bool,
    /// Non-secret streaming destinations.
    #[serde(default)]
    pub destinations: Vec<BroadcastDestinationConfig>,
}

impl Default for BroadcastConfig {
    fn default() -> Self {
        Self {
            resolution: "1920x1080".to_owned(),
            fps: 30,
            video_bitrate_kbps: 6000,
            audio_bitrate_kbps: 160,
            audio_sample_rate: 48_000,
            encoder: "libx264".to_owned(),
            preset: "standard".to_owned(),
            keyframe_interval_sec: 2,
            protocol: "rtmps".to_owned(),
            recording_format: "mp4".to_owned(),
            recording_quality: "stream".to_owned(),
            recording_dir: "~/Videos/Live Psalm".to_owned(),
            adaptive_bitrate: true,
            destinations: Vec::new(),
        }
    }
}

/// Network display/remote server preferences. Runtime bearer tokens remain
/// ephemeral/generated and are never persisted in TOML.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NetworkConfig {
    /// Bind interface (`0.0.0.0` for LAN, `127.0.0.1` behind a TLS proxy).
    pub bind_address: String,
    /// Listen port.
    pub port: u16,
    /// Advertise via mDNS/discovery.
    pub discovery_enabled: bool,
    /// LED output width.
    pub led_width: u32,
    /// LED output height.
    pub led_height: u32,
    /// Maximum simultaneous display/operator clients.
    pub max_clients: usize,
    /// Per-client request rate limit per minute.
    pub rate_limit_per_min: u32,
    /// Optional public HTTPS base URL for links behind a TLS proxy.
    #[serde(default)]
    pub public_url: Option<String>,
    /// Informational flag: TLS is terminated by an external reverse proxy.
    #[serde(default)]
    pub tls_terminated: bool,
}

impl Default for NetworkConfig {
    fn default() -> Self {
        Self {
            bind_address: "0.0.0.0".to_owned(),
            port: 8080,
            discovery_enabled: true,
            led_width: 1920,
            led_height: 1080,
            max_clients: 64,
            rate_limit_per_min: 240,
            public_url: None,
            tls_terminated: false,
        }
    }
}

/// Native output-window preferences.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OutputsConfig {
    /// Default Audience resolution (`WxH` or `native`).
    pub audience_resolution: String,
    /// Default Stage resolution (`WxH` or `native`).
    pub stage_resolution: String,
    /// LED wall width.
    pub led_width: u32,
    /// LED wall height.
    pub led_height: u32,
    /// Multiview layout columns.
    pub multiview_columns: u32,
    /// Prefer a shared raw Programme feed for local output windows.
    pub shared_programme_feed: bool,
}

impl Default for OutputsConfig {
    fn default() -> Self {
        Self {
            audience_resolution: "native".to_owned(),
            stage_resolution: "native".to_owned(),
            led_width: 1920,
            led_height: 1080,
            multiview_columns: 3,
            shared_programme_feed: true,
        }
    }
}

/// Complete persistent configuration document.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AppConfig {
    /// Schema version of this document.
    pub config_version: u32,
    /// Appearance preferences.
    pub appearance: AppearanceConfig,
    /// Navigation preferences.
    pub navigation: NavigationConfig,
    /// Initial window geometry.
    pub window: WindowConfig,
    /// Scene editor/transition preferences.
    pub scene: SceneConfig,
    /// Broadcast encoder/recording/destination preferences (non-secret).
    pub broadcast: BroadcastConfig,
    /// Network distribution server preferences (non-secret).
    pub network: NetworkConfig,
    /// Output window preferences.
    pub outputs: OutputsConfig,
}

impl Default for AppConfig {
    fn default() -> Self {
        Self {
            config_version: CONFIG_VERSION,
            appearance: AppearanceConfig::default(),
            navigation: NavigationConfig::default(),
            window: WindowConfig::default(),
            scene: SceneConfig::default(),
            broadcast: BroadcastConfig::default(),
            network: NetworkConfig::default(),
            outputs: OutputsConfig::default(),
        }
    }
}

impl AppConfig {
    /// Validate invariants that cannot be expressed by the enum and integer types.
    ///
    /// # Errors
    ///
    /// Returns [`ConfigError::Validation`] when the document version is not the
    /// version produced by this build or the window geometry is outside the
    /// supported range.
    pub fn validate(&self) -> Result<(), ConfigError> {
        if self.config_version != CONFIG_VERSION {
            return Err(ConfigError::Validation(format!(
                "config_version must be {CONFIG_VERSION}, found {}",
                self.config_version
            )));
        }
        if !(MIN_WINDOW_WIDTH..=MAX_WINDOW_WIDTH).contains(&self.window.width) {
            return Err(ConfigError::Validation(format!(
                "window.width must be between {MIN_WINDOW_WIDTH} and {MAX_WINDOW_WIDTH}, found {}",
                self.window.width
            )));
        }
        if !(MIN_WINDOW_HEIGHT..=MAX_WINDOW_HEIGHT).contains(&self.window.height) {
            return Err(ConfigError::Validation(format!(
                "window.height must be between {MIN_WINDOW_HEIGHT} and {MAX_WINDOW_HEIGHT}, found {}",
                self.window.height
            )));
        }
        if !(1..=200).contains(&self.scene.snap_pixels) {
            return Err(ConfigError::Validation(format!(
                "scene.snap_pixels must be between 1 and 200, found {}",
                self.scene.snap_pixels
            )));
        }
        if !matches!(
            self.scene.default_transition.as_str(),
            "cut" | "fade" | "dissolve" | "slide" | "slide_left" | "slide_right" | "slide_up" | "slide_down" | "zoom"
        ) {
            return Err(ConfigError::Validation(format!(
                "scene.default_transition {:?} is not a supported transition",
                self.scene.default_transition
            )));
        }
        if self.scene.default_transition_ms > 10_000 {
            return Err(ConfigError::Validation(
                "scene.default_transition_ms must not exceed 10000".to_owned(),
            ));
        }
        validate_resolution(&self.broadcast.resolution, "broadcast.resolution")?;
        if !(1..=120).contains(&self.broadcast.fps) {
            return Err(ConfigError::Validation(format!(
                "broadcast.fps must be between 1 and 120, found {}",
                self.broadcast.fps
            )));
        }
        if !(100..=50_000).contains(&self.broadcast.video_bitrate_kbps) {
            return Err(ConfigError::Validation(format!(
                "broadcast.video_bitrate_kbps must be between 100 and 50000, found {}",
                self.broadcast.video_bitrate_kbps
            )));
        }
        if !(32..=512).contains(&self.broadcast.audio_bitrate_kbps) {
            return Err(ConfigError::Validation(format!(
                "broadcast.audio_bitrate_kbps must be between 32 and 512, found {}",
                self.broadcast.audio_bitrate_kbps
            )));
        }
        if !(8_000..=96_000).contains(&self.broadcast.audio_sample_rate) {
            return Err(ConfigError::Validation(format!(
                "broadcast.audio_sample_rate must be between 8000 and 96000, found {}",
                self.broadcast.audio_sample_rate
            )));
        }
        if !(1..=10).contains(&self.broadcast.keyframe_interval_sec) {
            return Err(ConfigError::Validation(format!(
                "broadcast.keyframe_interval_sec must be between 1 and 10, found {}",
                self.broadcast.keyframe_interval_sec
            )));
        }
        for (label, value) in [
            ("broadcast.encoder", &self.broadcast.encoder),
            ("broadcast.preset", &self.broadcast.preset),
            ("broadcast.protocol", &self.broadcast.protocol),
            ("broadcast.recording_format", &self.broadcast.recording_format),
            ("broadcast.recording_quality", &self.broadcast.recording_quality),
        ] {
            if value.trim().is_empty() {
                return Err(ConfigError::Validation(format!("{label} must not be empty")));
            }
        }
        for (index, destination) in self.broadcast.destinations.iter().enumerate() {
            if destination.name.trim().is_empty() {
                return Err(ConfigError::Validation(format!(
                    "broadcast.destinations[{index}].name must not be empty"
                )));
            }
            if destination.enabled && destination.server_url.trim().is_empty() {
                return Err(ConfigError::Validation(format!(
                    "broadcast.destinations[{index}].server_url is required when enabled"
                )));
            }
            if let Some(resolution) = &destination.resolution_override {
                validate_resolution(resolution, "broadcast destination resolution")?;
            }
        }
        if self.network.bind_address.parse::<std::net::IpAddr>().is_err() {
            return Err(ConfigError::Validation(format!(
                "network.bind_address {:?} must be an IP address",
                self.network.bind_address
            )));
        }
        if self.network.port == 0 {
            return Err(ConfigError::Validation(
                "network.port must be between 1 and 65535".to_owned(),
            ));
        }
        if !(1..=1024).contains(&self.network.max_clients) {
            return Err(ConfigError::Validation(format!(
                "network.max_clients must be between 1 and 1024, found {}",
                self.network.max_clients
            )));
        }
        if !(1..=100_000).contains(&self.network.rate_limit_per_min) {
            return Err(ConfigError::Validation(format!(
                "network.rate_limit_per_min must be between 1 and 100000, found {}",
                self.network.rate_limit_per_min
            )));
        }
        validate_resolution_or_native(&self.outputs.audience_resolution, "outputs.audience_resolution")?;
        validate_resolution_or_native(&self.outputs.stage_resolution, "outputs.stage_resolution")?;
        if !(16..=8192).contains(&self.outputs.led_width)
            || !(16..=8192).contains(&self.outputs.led_height)
        {
            return Err(ConfigError::Validation(format!(
                "outputs LED dimensions {}x{} are outside 16..=8192",
                self.outputs.led_width, self.outputs.led_height
            )));
        }
        if !(1..=8).contains(&self.outputs.multiview_columns) {
            return Err(ConfigError::Validation(format!(
                "outputs.multiview_columns must be between 1 and 8, found {}",
                self.outputs.multiview_columns
            )));
        }
        Ok(())
    }

    /// Clamp and replace the window geometry, returning a validated copy.
    #[must_use]
    pub fn with_window_size(mut self, width: u16, height: u16) -> Self {
        self.window.width = width.clamp(MIN_WINDOW_WIDTH, MAX_WINDOW_WIDTH);
        self.window.height = height.clamp(MIN_WINDOW_HEIGHT, MAX_WINDOW_HEIGHT);
        self
    }
}

/// Where a loaded configuration came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ConfigSource {
    /// No file existed; defaults are in memory only until the caller saves them.
    Defaults,
    /// A current-version file was read without modification.
    File,
    /// An older file was migrated, backed up and rewritten.
    Migrated,
    /// An unreadable file was moved aside and defaults were loaded.
    Recovered,
}

impl ConfigSource {
    /// Operator-facing label.
    pub const fn label(self) -> &'static str {
        match self {
            Self::Defaults => "Created from defaults",
            Self::File => "Loaded from disk",
            Self::Migrated => "Migrated and saved",
            Self::Recovered => "Recovered from an unreadable file",
        }
    }
}

/// Successful result of loading the configuration.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConfigLoad {
    /// Parsed and validated configuration.
    pub config: AppConfig,
    /// How the configuration was obtained.
    pub source: ConfigSource,
    /// Human-readable information that should be logged and shown to the operator.
    pub warning: Option<String>,
    /// Backup created while migrating or recovering, if any.
    pub backup_path: Option<PathBuf>,
}

/// Configuration failures. A future-version file is a hard error: this build
/// must not overwrite it or silently discard its contents.
#[derive(Debug, Error)]
pub enum ConfigError {
    /// The file exists but could not be read.
    #[error("could not read configuration {path}: {source}")]
    Read {
        /// File that failed to load.
        path: PathBuf,
        /// Underlying I/O error.
        #[source]
        source: io::Error,
    },
    /// The file was written by a newer version of Live Psalm.
    #[error(
        "configuration {path} uses version {found}, but this build supports version {supported}; refusing to modify it"
    )]
    UnsupportedVersion {
        /// File that was inspected.
        path: PathBuf,
        /// Version found in the file.
        found: u32,
        /// Version understood by this build.
        supported: u32,
    },
    /// An unreadable file could not be moved aside, so it was not overwritten.
    #[error(
        "configuration {path} is unreadable ({reason}) and could not be moved to {backup_path}: {source}"
    )]
    Recovery {
        /// Unreadable file.
        path: PathBuf,
        /// Destination that was attempted.
        backup_path: PathBuf,
        /// Description of why the file was considered unreadable.
        reason: String,
        /// Underlying I/O error.
        #[source]
        source: io::Error,
    },
    /// A value failed validation.
    #[error("configuration validation failed: {0}")]
    Validation(String),
    /// The document could not be serialized.
    #[error("could not serialize configuration: {0}")]
    Serialize(String),
    /// The file could not be replaced atomically.
    #[error("could not write configuration {path}: {source}")]
    Write {
        /// Destination that was attempted.
        path: PathBuf,
        /// Underlying I/O error.
        #[source]
        source: io::Error,
    },
}

/// A versioned configuration file at a fixed path.
#[derive(Debug, Clone)]
pub struct ConfigStore {
    path: PathBuf,
}

impl ConfigStore {
    /// Create a store pointing at `path`. Directories are created on save.
    pub fn new(path: impl Into<PathBuf>) -> Self {
        Self { path: path.into() }
    }

    /// Location of the configuration file.
    #[must_use]
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Load the configuration, applying migrations and recovery rules.
    ///
    /// # Errors
    ///
    /// Returns [`ConfigError::UnsupportedVersion`] for a newer document, and
    /// returns I/O or validation errors when recovery or migration cannot be
    /// completed safely. A corrupt file is never silently discarded.
    pub fn load(&self) -> Result<ConfigLoad, ConfigError> {
        let text = match fs::read_to_string(&self.path) {
            Ok(text) => text,
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                return Ok(ConfigLoad {
                    config: AppConfig::default(),
                    source: ConfigSource::Defaults,
                    warning: None,
                    backup_path: None,
                });
            }
            Err(source) => {
                return Err(ConfigError::Read {
                    path: self.path.clone(),
                    source,
                });
            }
        };

        let raw: toml::Value = match toml::from_str(&text) {
            Ok(value) => value,
            Err(error) => return self.recover(&format!("invalid TOML: {error}")),
        };

        let version = match version_of(&raw) {
            Ok(version) => version,
            Err(reason) => return self.recover(&reason),
        };

        if version > CONFIG_VERSION {
            return Err(ConfigError::UnsupportedVersion {
                path: self.path.clone(),
                found: version,
                supported: CONFIG_VERSION,
            });
        }

        let mut migrated = raw;
        let migrated_from = if version < CONFIG_VERSION {
            Some(
                migrate(&mut migrated, version, CONFIG_VERSION).map_err(|reason| {
                    ConfigError::Validation(format!("configuration migration failed: {reason}"))
                })?,
            )
        } else {
            None
        };

        let config = match migrated.try_into::<AppConfig>() {
            Ok(config) => config,
            Err(error) => return self.recover(&format!("invalid configuration: {error}")),
        };
        if let Err(error) = config.validate() {
            return self.recover(&error.to_string());
        }

        if let Some(previous_version) = migrated_from {
            let backup_path = self.backup_path(previous_version);
            fs::copy(&self.path, &backup_path).map_err(|source| ConfigError::Write {
                path: backup_path.clone(),
                source,
            })?;
            self.write_atomic(&config)?;
            let warning = format!(
                "Configuration migrated from version {previous_version} to {CONFIG_VERSION}. The previous file was saved as {}.",
                backup_path.display()
            );
            Ok(ConfigLoad {
                config,
                source: ConfigSource::Migrated,
                warning: Some(warning),
                backup_path: Some(backup_path),
            })
        } else {
            Ok(ConfigLoad {
                config,
                source: ConfigSource::File,
                warning: None,
                backup_path: None,
            })
        }
    }

    /// Serialize and atomically replace the configuration file.
    ///
    /// The temporary file is created in the same directory, flushed, and
    /// renamed over the destination. On failure the old file is left intact.
    ///
    /// # Errors
    ///
    /// Returns a validation, serialization or write error. Temporary files are
    /// removed when a write fails.
    pub fn save(&self, config: &AppConfig) -> Result<(), ConfigError> {
        config.validate()?;
        self.write_atomic(config)
    }

    fn write_atomic(&self, config: &AppConfig) -> Result<(), ConfigError> {
        let body = toml::to_string_pretty(config)
            .map_err(|error| ConfigError::Serialize(error.to_string()))?;
        let parent = self.path.parent().unwrap_or_else(|| Path::new("."));
        fs::create_dir_all(parent).map_err(|source| ConfigError::Write {
            path: self.path.clone(),
            source,
        })?;

        let temp_path = unique_temp_path(&self.path);
        let write_result = (|| -> io::Result<()> {
            let mut file = fs::OpenOptions::new()
                .create_new(true)
                .write(true)
                .open(&temp_path)?;
            file.write_all(body.as_bytes())?;
            file.sync_all()?;
            drop(file);
            fs::rename(&temp_path, &self.path)?;
            sync_directory(parent)?;
            Ok(())
        })();

        if let Err(source) = write_result {
            let _ = fs::remove_file(&temp_path);
            return Err(ConfigError::Write {
                path: self.path.clone(),
                source,
            });
        }
        Ok(())
    }

    fn recover(&self, reason: &str) -> Result<ConfigLoad, ConfigError> {
        let backup_path = self.backup_path_text("recovered");
        if let Err(source) = fs::rename(&self.path, &backup_path) {
            return Err(ConfigError::Recovery {
                path: self.path.clone(),
                backup_path,
                reason: reason.to_owned(),
                source,
            });
        }
        let warning = format!(
            "{reason}. The unreadable configuration was preserved as {} and defaults were loaded.",
            backup_path.display()
        );
        Ok(ConfigLoad {
            config: AppConfig::default(),
            source: ConfigSource::Recovered,
            warning: Some(warning),
            backup_path: Some(backup_path),
        })
    }

    fn backup_path(&self, previous_version: u32) -> PathBuf {
        self.backup_path_text(&format!("v{previous_version}"))
    }

    fn backup_path_text(&self, tag: &str) -> PathBuf {
        let parent = self.path.parent().unwrap_or_else(|| Path::new("."));
        let file_name = self
            .path
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or(CONFIG_FILE_NAME);
        let stamp = Utc::now().format("%Y%m%dT%H%M%SZ");
        let mut attempt = 0_u32;
        loop {
            let suffix = if attempt == 0 {
                String::new()
            } else {
                format!("-{attempt}")
            };
            let candidate = parent.join(format!("{file_name}.{tag}.{stamp}{suffix}.bak"));
            if !candidate.exists() {
                return candidate;
            }
            attempt = attempt.saturating_add(1);
        }
    }
}

fn version_of(raw: &toml::Value) -> Result<u32, String> {
    let table = raw
        .as_table()
        .ok_or_else(|| "the configuration root must be a table".to_owned())?;
    match table.get("config_version") {
        None => Ok(0),
        Some(toml::Value::Integer(version)) => u32::try_from(*version)
            .map_err(|_| format!("config_version {version} is outside the supported range")),
        Some(other) => Err(format!(
            "config_version must be an integer, found {}",
            other.type_str()
        )),
    }
}

/// Apply every migration step from `from` to `to`.
///
/// Versions below 1 are unversioned documents: their shape already matches
/// version 1, so the migration stamps the version without touching values.
fn migrate(raw: &mut toml::Value, from: u32, to: u32) -> Result<u32, String> {
    let mut current = from;
    while current < to {
        match current {
            0 => {
                let table = raw
                    .as_table_mut()
                    .ok_or_else(|| "the configuration root must be a table".to_owned())?;
                table.insert("config_version".to_owned(), toml::Value::Integer(1));
                current = 1;
            }
            1 => {
                let table = raw
                    .as_table_mut()
                    .ok_or_else(|| "the configuration root must be a table".to_owned())?;
                if let Some(navigation) = table
                    .get_mut("navigation")
                    .and_then(toml::Value::as_table_mut)
                    && let Some(section) = navigation.get_mut("active_section")
                    && let Some(value) = section.as_str()
                {
                    let migrated = match value {
                        "overview" => "dashboard",
                        "diagnostics" => "activity",
                        "settings" => "preferences",
                        other => other,
                    };
                    *section = toml::Value::String(migrated.to_owned());
                }
                table.insert("config_version".to_owned(), toml::Value::Integer(2));
                current = 2;
            }
            2 => {
                let table = raw
                    .as_table_mut()
                    .ok_or_else(|| "the configuration root must be a table".to_owned())?;
                let defaults = toml::Value::try_from(AppConfig::default())
                    .map_err(|error| format!("could not build configuration defaults: {error}"))?;
                let defaults = defaults
                    .as_table()
                    .ok_or_else(|| "configuration defaults must be a table".to_owned())?;
                for section in ["scene", "broadcast", "network", "outputs"] {
                    if !table.contains_key(section) {
                        let value = defaults
                            .get(section)
                            .cloned()
                            .ok_or_else(|| format!("missing default configuration section {section}"))?;
                        table.insert(section.to_owned(), value);
                    }
                }
                table.insert("config_version".to_owned(), toml::Value::Integer(3));
                current = 3;
            }
            _ => {
                return Err(format!(
                    "no migration is registered from configuration version {current}"
                ));
            }
        }
    }
    Ok(current)
}

fn validate_resolution(value: &str, label: &str) -> Result<(), ConfigError> {
    let (width, height) = value.split_once('x').ok_or_else(|| {
        ConfigError::Validation(format!("{label} must use WxH format, found {value:?}"))
    })?;
    let width: u32 = width.parse().map_err(|_| {
        ConfigError::Validation(format!("{label} width is not a number in {value:?}"))
    })?;
    let height: u32 = height.parse().map_err(|_| {
        ConfigError::Validation(format!("{label} height is not a number in {value:?}"))
    })?;
    if !(16..=7680).contains(&width) || !(16..=4320).contains(&height) {
        return Err(ConfigError::Validation(format!(
            "{label} {value:?} is outside 16..=7680 by 16..=4320"
        )));
    }
    Ok(())
}

fn validate_resolution_or_native(value: &str, label: &str) -> Result<(), ConfigError> {
    if value == "native" {
        Ok(())
    } else {
        validate_resolution(value, label)
    }
}

fn unique_temp_path(path: &Path) -> PathBuf {
    let parent = path.parent().unwrap_or_else(|| Path::new("."));
    let file_name = path
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or(CONFIG_FILE_NAME);
    loop {
        let counter = TEMP_COUNTER.fetch_add(1, Ordering::Relaxed);
        let candidate = parent.join(format!(".{file_name}.tmp-{}-{counter}", std::process::id()));
        if !candidate.exists() {
            return candidate;
        }
    }
}

#[cfg(unix)]
fn sync_directory(path: &Path) -> io::Result<()> {
    fs::File::open(path)?.sync_all()
}

#[cfg(not(unix))]
fn sync_directory(_path: &Path) -> io::Result<()> {
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn store(directory: &tempfile::TempDir) -> ConfigStore {
        ConfigStore::new(directory.path().join(CONFIG_FILE_NAME))
    }

    #[test]
    fn missing_file_loads_defaults_without_writing() {
        let directory = tempfile::tempdir().expect("temp directory");
        let store = store(&directory);
        let loaded = store.load().expect("defaults load");

        assert_eq!(loaded.config, AppConfig::default());
        assert_eq!(loaded.source, ConfigSource::Defaults);
        assert!(loaded.warning.is_none());
        assert!(!store.path().exists());
    }

    #[test]
    fn saved_configuration_round_trips() {
        let directory = tempfile::tempdir().expect("temp directory");
        let store = store(&directory);
        let mut config = AppConfig::default();
        config.appearance.theme = ThemePreference::Light;
        config.navigation.active_section = NavigationSection::Activity;
        config = config.with_window_size(1500, 950);

        store.save(&config).expect("save");
        let loaded = store.load().expect("load");

        assert_eq!(loaded.config, config);
        assert_eq!(loaded.source, ConfigSource::File);
        assert!(loaded.warning.is_none());
        let text = fs::read_to_string(store.path()).expect("saved text");
        assert!(text.contains("config_version = 3"));
        assert!(text.contains("theme = \"light\""));
        assert!(text.contains("active_section = \"activity\""));
    }

    #[test]
    fn invalid_toml_is_quarantined_and_defaults_are_returned() {
        let directory = tempfile::tempdir().expect("temp directory");
        let store = store(&directory);
        fs::write(store.path(), "this is not = [toml").expect("corrupt file");

        let loaded = store.load().expect("recovered load");

        assert_eq!(loaded.config, AppConfig::default());
        assert_eq!(loaded.source, ConfigSource::Recovered);
        assert!(loaded.warning.is_some());
        let backup = loaded.backup_path.expect("backup path");
        assert!(backup.exists());
        assert_eq!(
            fs::read_to_string(backup).expect("backup"),
            "this is not = [toml"
        );
        assert!(!store.path().exists());
    }

    #[test]
    fn unknown_field_is_quarantined_instead_of_silently_dropped() {
        let directory = tempfile::tempdir().expect("temp directory");
        let store = store(&directory);
        let original = r#"
config_version = 1
unexpected = true

[appearance]
theme = "dark"

[navigation]
active_section = "overview"

[window]
width = 1280
height = 800
"#;
        fs::write(store.path(), original).expect("config file");

        let loaded = store.load().expect("recovered load");

        assert_eq!(loaded.source, ConfigSource::Recovered);
        assert_eq!(loaded.config, AppConfig::default());
        let backup = loaded.backup_path.expect("backup path");
        assert_eq!(fs::read_to_string(backup).expect("backup"), original);
    }

    #[test]
    fn future_version_is_refused_without_modification() {
        let directory = tempfile::tempdir().expect("temp directory");
        let store = store(&directory);
        let original = "config_version = 99\n\n[appearance]\ntheme = \"dark\"\n";
        fs::write(store.path(), original).expect("config file");

        let error = store.load().expect_err("future version must fail");

        assert!(matches!(
            error,
            ConfigError::UnsupportedVersion {
                found: 99,
                supported: CONFIG_VERSION,
                ..
            }
        ));
        assert_eq!(fs::read_to_string(store.path()).expect("file"), original);
    }

    #[test]
    fn unversioned_document_is_migrated_backed_up_and_rewritten() {
        let directory = tempfile::tempdir().expect("temp directory");
        let store = store(&directory);
        let original = r#"
[appearance]
theme = "light"

[navigation]
active_section = "settings"

[window]
width = 1400
height = 900
"#;
        fs::write(store.path(), original).expect("legacy config");

        let loaded = store.load().expect("migrated load");

        assert_eq!(loaded.source, ConfigSource::Migrated);
        assert_eq!(loaded.config.config_version, CONFIG_VERSION);
        assert_eq!(loaded.config.appearance.theme, ThemePreference::Light);
        assert_eq!(
            loaded.config.navigation.active_section,
            NavigationSection::Preferences
        );
        let backup = loaded.backup_path.expect("backup path");
        assert_eq!(fs::read_to_string(&backup).expect("backup"), original);
        assert!(loaded.warning.is_some());
        let rewritten = fs::read_to_string(store.path()).expect("rewritten config");
        assert!(rewritten.contains("config_version = 3"));
        assert!(rewritten.contains("theme = \"light\""));
        assert!(rewritten.contains("active_section = \"preferences\""));

        let second = store.load().expect("second load");
        assert_eq!(second.source, ConfigSource::File);
        assert_eq!(second.config, loaded.config);
    }

    #[test]
    fn version_one_navigation_values_migrate_to_phase_two_modules() {
        for (old, expected) in [
            ("overview", NavigationSection::Dashboard),
            ("diagnostics", NavigationSection::Activity),
            ("settings", NavigationSection::Preferences),
        ] {
            let directory = tempfile::tempdir().expect("temp directory");
            let store = store(&directory);
            let original = format!(
                "config_version = 1\n\n[appearance]\ntheme = \"dark\"\n\n[navigation]\nactive_section = \"{old}\"\n\n[window]\nwidth = 1280\nheight = 800\n"
            );
            fs::write(store.path(), &original).expect("v1 config");

            let loaded = store.load().expect("migrated v1 config");

            assert_eq!(loaded.source, ConfigSource::Migrated);
            assert_eq!(loaded.config.config_version, CONFIG_VERSION);
            assert_eq!(loaded.config.navigation.active_section, expected);
            let backup = loaded.backup_path.expect("backup");
            assert_eq!(fs::read_to_string(backup).expect("backup text"), original);
            let rewritten = fs::read_to_string(store.path()).expect("rewritten");
            assert!(rewritten.contains("config_version = 3"));
            assert!(rewritten.contains(&format!("active_section = \"{expected}\"")[..]));
            let second = store.load().expect("second load");
            assert_eq!(second.source, ConfigSource::File);
        }
    }

    #[test]
    fn validation_rejects_out_of_range_window() {
        let directory = tempfile::tempdir().expect("temp directory");
        let store = store(&directory);
        fs::write(
            store.path(),
            "config_version = 1\n\n[appearance]\ntheme = \"dark\"\n\n[navigation]\nactive_section = \"overview\"\n\n[window]\nwidth = 100\nheight = 800\n",
        )
        .expect("config file");

        let loaded = store.load().expect("recovered load");

        assert_eq!(loaded.source, ConfigSource::Recovered);
        assert_eq!(loaded.config, AppConfig::default());
    }

    #[test]
    fn save_keeps_existing_file_when_destination_cannot_be_replaced() {
        let directory = tempfile::tempdir().expect("temp directory");
        let path = directory.path().join(CONFIG_FILE_NAME);
        fs::create_dir(&path).expect("directory at config path");
        fs::write(path.join("keep"), "content").expect("marker");
        let store = ConfigStore::new(&path);

        let error = store
            .save(&AppConfig::default())
            .expect_err("save must fail");

        assert!(matches!(error, ConfigError::Write { .. }));
        assert!(path.is_dir());
        assert!(path.join("keep").exists());
        let leftovers: Vec<_> = fs::read_dir(directory.path())
            .expect("directory listing")
            .filter_map(Result::ok)
            .filter(|entry| entry.file_name().to_string_lossy().contains(".tmp-"))
            .collect();
        assert!(leftovers.is_empty(), "temporary files must be cleaned up");
    }

    #[test]
    fn window_size_is_clamped() {
        let config = AppConfig::default().with_window_size(10, 20_000);
        assert_eq!(config.window.width, MIN_WINDOW_WIDTH);
        assert_eq!(config.window.height, MAX_WINDOW_HEIGHT);
        config.validate().expect("clamped geometry is valid");
    }
    #[test]
    fn version_two_config_migrates_to_phase_two_sections_with_backup() {
        let directory = tempfile::tempdir().expect("temp directory");
        let store = store(&directory);
        let original = r#"
config_version = 2

[appearance]
theme = "light"

[navigation]
active_section = "songs"

[window]
width = 1500
height = 950
"#;
        fs::write(store.path(), original).expect("v2 config");
        let loaded = store.load().expect("migrated v2 config");
        assert_eq!(loaded.source, ConfigSource::Migrated);
        assert_eq!(loaded.config.config_version, 3);
        assert_eq!(loaded.config.appearance.theme, ThemePreference::Light);
        assert_eq!(loaded.config.scene, SceneConfig::default());
        assert_eq!(loaded.config.broadcast, BroadcastConfig::default());
        assert_eq!(loaded.config.network, NetworkConfig::default());
        assert_eq!(loaded.config.outputs, OutputsConfig::default());
        let backup = loaded.backup_path.expect("backup");
        assert_eq!(fs::read_to_string(&backup).expect("backup text"), original);
        let rewritten = fs::read_to_string(store.path()).expect("rewritten");
        assert!(rewritten.contains("config_version = 3"));
        assert!(rewritten.contains("[broadcast]"));
        assert!(rewritten.contains("[network]"));
        assert!(rewritten.contains("[outputs]"));
        assert!(rewritten.contains("[scene]"));
        assert!(!rewritten.contains("stream_key ="));
    }

    #[test]
    fn phase_two_config_sections_round_trip_without_credentials() {
        let directory = tempfile::tempdir().expect("temp directory");
        let store = store(&directory);
        let mut config = AppConfig::default();
        config.scene.default_transition = "dissolve".to_owned();
        config.broadcast.resolution = "1280x720".to_owned();
        config.broadcast.fps = 60;
        config.broadcast.destinations.push(BroadcastDestinationConfig {
            id: "dest-1".to_owned(),
            name: "Primary".to_owned(),
            platform: "custom".to_owned(),
            protocol: "rtmps".to_owned(),
            server_url: "rtmps://example.invalid/live".to_owned(),
            enabled: true,
            tls_verify: true,
            resolution_override: Some("1280x720".to_owned()),
            fps_override: Some(30),
            video_bitrate_override_kbps: Some(3500),
            audio_bitrate_override_kbps: Some(128),
            adaptive_override: Some(true),
            credential_configured: true,
        });
        config.network.bind_address = "127.0.0.1".to_owned();
        config.network.port = 8099;
        config.outputs.led_width = 1280;
        config.outputs.led_height = 360;
        store.save(&config).expect("save");
        let loaded = store.load().expect("load");
        assert_eq!(loaded.config, config);
        let text = fs::read_to_string(store.path()).expect("text");
        assert!(text.contains("credential_configured = true"));
        assert!(!text.contains("stream_key"));
    }

    #[test]
    fn phase_two_validation_rejects_invalid_network_broadcast_and_scene_values() {
        let mut config = AppConfig::default();
        config.network.bind_address = "not-an-ip".to_owned();
        assert!(config.validate().is_err());
        config = AppConfig::default();
        config.network.port = 0;
        assert!(config.validate().is_err());
        config = AppConfig::default();
        config.broadcast.resolution = "0x0".to_owned();
        assert!(config.validate().is_err());
        config = AppConfig::default();
        config.scene.default_transition = "bogus".to_owned();
        assert!(config.validate().is_err());
        config = AppConfig::default();
        config.outputs.multiview_columns = 99;
        assert!(config.validate().is_err());
    }

}
