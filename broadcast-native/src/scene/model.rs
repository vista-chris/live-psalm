//! Scene document model.
//!
//! This is a faithful Rust representation of the Live Psalm scene model in
//! `src/scene/types.ts` (scene format version 2). The same element types,
//! default factories, versioned normalisation, bindings, animations and canvas
//! coordinate space are preserved so existing persisted scene libraries can be
//! migrated without losing capabilities.
//!
//! Scene frames are expressed in canvas coordinates (1920x1080 by default) and
//! scaled at render time. All fields serialise with the same camelCase names
//! used by the Electron application.

use serde::{Deserialize, Serialize};

pub const SCENE_VERSION: u32 = 2;
pub const SCENE_WIDTH: f32 = 1920.0;
pub const SCENE_HEIGHT: f32 = 1080.0;
pub const DEFAULT_MEDIA_VOLUME: f32 = 1.0;

// ---------------------------------------------------------------------------
// Ids
// ---------------------------------------------------------------------------

/// Small deterministic-friendly id generator. Existing libraries keep their
/// ids; this is only used for newly created entities in the native app.
pub fn create_id(prefix: &str) -> String {
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::time::{SystemTime, UNIX_EPOCH};

    static COUNTER: AtomicU64 = AtomicU64::new(0);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos() as u64)
        .unwrap_or(0);
    let seq = COUNTER.fetch_add(1, Ordering::Relaxed);
    // Mix so ids created in the same nanosecond still differ.
    let mixed = nanos
        .wrapping_mul(6364136223846793005)
        .wrapping_add(seq.wrapping_mul(1442695040888963407));
    format!("{prefix}-{:08x}", (mixed >> 16) as u32)
}

// ---------------------------------------------------------------------------
// Geometry & visual primitives
// ---------------------------------------------------------------------------

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct SceneFrame {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
    pub rotation: Option<f32>,
    pub opacity: Option<f32>,
}

impl Default for SceneFrame {
    fn default() -> Self {
        Self {
            x: 0.0,
            y: 0.0,
            width: 400.0,
            height: 200.0,
            rotation: None,
            opacity: None,
        }
    }
}

impl SceneFrame {
    pub fn new(x: f32, y: f32, width: f32, height: f32) -> Self {
        Self {
            x,
            y,
            width,
            height,
            rotation: None,
            opacity: None,
        }
    }

    pub fn effective_opacity(&self) -> f32 {
        self.opacity.unwrap_or(1.0).clamp(0.0, 1.0)
    }
}

/// Fractions trimmed from each source edge (0 = untouched, 0.45 = trim 45%).
/// The Electron model stores percentages (0..45) inside `SceneCrop`; see
/// `SceneCrop::fractions` for the normalised form used by the compositor.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase", default)]
pub struct SceneCrop {
    pub left: f32,
    pub top: f32,
    pub right: f32,
    pub bottom: f32,
}

impl SceneCrop {
    pub fn clamped(&self) -> Self {
        let clamp = |v: f32| v.clamp(0.0, 0.45);
        Self {
            left: clamp(self.left),
            top: clamp(self.top),
            right: clamp(self.right),
            bottom: clamp(self.bottom),
        }
    }

    /// Crop values are already fractions of the source edge (0 = untouched,
    /// 0.45 = trim 45%), matching `SceneCrop` in `src/scene/types.ts`. This
    /// returns a clamped copy for renderers.
    pub fn fractions(&self) -> Self {
        self.clamped()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum Fit {
    Contain,
    #[default]
    Cover,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum BackgroundKind {
    #[default]
    Solid,
    Gradient,
    Image,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct SceneBackground {
    #[serde(rename = "type")]
    pub kind: BackgroundKind,
    pub color: Option<String>,
    pub from: Option<String>,
    pub to: Option<String>,
    pub angle: Option<f32>,
    pub src: Option<String>,
}

impl Default for SceneBackground {
    fn default() -> Self {
        Self {
            kind: BackgroundKind::Solid,
            color: Some("#0e0e10".into()),
            from: None,
            to: None,
            angle: None,
            src: None,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct SceneCanvas {
    pub width: f32,
    pub height: f32,
    pub background: SceneBackground,
}

impl Default for SceneCanvas {
    fn default() -> Self {
        Self {
            width: SCENE_WIDTH,
            height: SCENE_HEIGHT,
            background: SceneBackground::default(),
        }
    }
}

// ---------------------------------------------------------------------------
// Animation & groups
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "kebab-case")]
pub enum AnimationPreset {
    #[default]
    None,
    FadeIn,
    SlideInLeft,
    SlideInRight,
    SlideUp,
    SlideDown,
    ZoomIn,
    Pulse,
    Float,
    Spin,
    Shake,
}

impl AnimationPreset {
    pub fn label(self) -> &'static str {
        match self {
            Self::None => "None",
            Self::FadeIn => "Fade in",
            Self::SlideInLeft => "Slide in left",
            Self::SlideInRight => "Slide in right",
            Self::SlideUp => "Slide up",
            Self::SlideDown => "Slide down",
            Self::ZoomIn => "Zoom in",
            Self::Pulse => "Pulse",
            Self::Float => "Float",
            Self::Spin => "Spin",
            Self::Shake => "Shake",
        }
    }

    pub const ALL: [AnimationPreset; 11] = [
        Self::None,
        Self::FadeIn,
        Self::SlideInLeft,
        Self::SlideInRight,
        Self::SlideUp,
        Self::SlideDown,
        Self::ZoomIn,
        Self::Pulse,
        Self::Float,
        Self::Spin,
        Self::Shake,
    ];
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "kebab-case")]
pub enum Easing {
    Linear,
    #[default]
    EaseOut,
    EaseInOut,
}

impl Easing {
    pub fn label(self) -> &'static str {
        match self {
            Self::Linear => "Linear",
            Self::EaseOut => "Ease out",
            Self::EaseInOut => "Ease in-out",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct ElementAnimation {
    pub preset: AnimationPreset,
    pub duration_ms: u32,
    pub delay_ms: u32,
    #[serde(rename = "loop")]
    pub loop_: bool,
    pub easing: Option<Easing>,
}

impl Default for ElementAnimation {
    fn default() -> Self {
        Self {
            preset: AnimationPreset::None,
            duration_ms: 600,
            delay_ms: 0,
            loop_: false,
            easing: Some(Easing::EaseOut),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct SceneGroup {
    pub id: String,
    pub name: String,
    pub animation: Option<ElementAnimation>,
}

impl Default for SceneGroup {
    fn default() -> Self {
        Self {
            id: String::new(),
            name: "Group".into(),
            animation: None,
        }
    }
}

// ---------------------------------------------------------------------------
// Transitions
// ---------------------------------------------------------------------------

/// Transition types exposed by the operator interface. Scene documents use a
/// legacy subset (`cut`, `fade`, `crossfade`, `slide-left`, `zoom`) while the
/// app's transition engine also exposes `dissolve`, `wipe` and `slide`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "kebab-case")]
pub enum TransitionKind {
    Cut,
    #[default]
    Fade,
    Dissolve,
    Wipe,
    Slide,
    Zoom,
}

impl TransitionKind {
    pub const ALL: [TransitionKind; 6] = [
        Self::Cut,
        Self::Fade,
        Self::Dissolve,
        Self::Wipe,
        Self::Slide,
        Self::Zoom,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Cut => "Cut",
            Self::Fade => "Fade",
            Self::Dissolve => "Dissolve",
            Self::Wipe => "Wipe",
            Self::Slide => "Slide",
            Self::Zoom => "Zoom",
        }
    }

    /// Parse both current names and the legacy scene-document aliases.
    pub fn parse_legacy(value: &str) -> Self {
        match value {
            "cut" => Self::Cut,
            "fade" => Self::Fade,
            "dissolve" | "crossfade" | "Crossfade" => Self::Dissolve,
            "wipe" => Self::Wipe,
            "slide" | "slide-left" | "slideLeft" => Self::Slide,
            "zoom" => Self::Zoom,
            _ => Self::Fade,
        }
    }

    /// Serialise with the canonical operator-facing names.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Cut => "cut",
            Self::Fade => "fade",
            Self::Dissolve => "dissolve",
            Self::Wipe => "wipe",
            Self::Slide => "slide",
            Self::Zoom => "zoom",
        }
    }
}

pub const DEFAULT_TRANSITION_DURATION_MS: u32 = 400;
pub const MIN_TRANSITION_MS: u32 = 50;
pub const MAX_TRANSITION_MS: u32 = 5000;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct TransitionSettings {
    #[serde(rename = "type", deserialize_with = "deserialize_transition_kind")]
    pub kind: TransitionKind,
    pub duration_ms: u32,
}

impl Default for TransitionSettings {
    fn default() -> Self {
        Self {
            kind: TransitionKind::Fade,
            duration_ms: DEFAULT_TRANSITION_DURATION_MS,
        }
    }
}

impl TransitionSettings {
    pub fn new(kind: TransitionKind, duration_ms: u32) -> Self {
        Self {
            kind,
            duration_ms: duration_ms.clamp(MIN_TRANSITION_MS, MAX_TRANSITION_MS),
        }
    }

    pub fn normalized(&self) -> Self {
        Self {
            kind: self.kind,
            duration_ms: self.duration_ms.clamp(MIN_TRANSITION_MS, MAX_TRANSITION_MS),
        }
    }
}

fn deserialize_transition_kind<'de, D>(deserializer: D) -> Result<TransitionKind, D::Error>
where
    D: serde::Deserializer<'de>,
{
    let raw = String::deserialize(deserializer)?;
    Ok(TransitionKind::parse_legacy(&raw))
}

// ---------------------------------------------------------------------------
// Element models
// ---------------------------------------------------------------------------

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct BaseElement {
    pub id: String,
    pub name: String,
    pub frame: SceneFrame,
    pub visible: bool,
    pub locked: bool,
    pub z_index: i32,
    pub crop: Option<SceneCrop>,
    pub blur: Option<f32>,
    pub flip_vertical: Option<bool>,
    pub animation: Option<ElementAnimation>,
    pub group_id: Option<String>,
}

impl Default for BaseElement {
    fn default() -> Self {
        Self {
            id: String::new(),
            name: "Element".into(),
            frame: SceneFrame::default(),
            visible: true,
            locked: false,
            z_index: 0,
            crop: None,
            blur: None,
            flip_vertical: None,
            animation: None,
            group_id: None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum TextAlign {
    Left,
    #[default]
    Center,
    Right,
}

impl TextAlign {
    pub fn label(self) -> &'static str {
        match self {
            Self::Left => "Left",
            Self::Center => "Center",
            Self::Right => "Right",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum VerticalAlign {
    Top,
    #[default]
    Middle,
    Bottom,
}

impl VerticalAlign {
    pub fn label(self) -> &'static str {
        match self {
            Self::Top => "Top",
            Self::Middle => "Middle",
            Self::Bottom => "Bottom",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum TextBinding {
    #[serde(rename = "slide.title")]
    SlideTitle,
    #[serde(rename = "slide.content")]
    SlideContent,
    #[serde(rename = "slide.subtitle")]
    SlideSubtitle,
    #[serde(rename = "slide.reference")]
    SlideReference,
    #[serde(rename = "theme.name")]
    ThemeName,
    #[serde(rename = "countdown.text")]
    CountdownText,
}

impl TextBinding {
    pub const ALL: [TextBinding; 6] = [
        Self::SlideTitle,
        Self::SlideContent,
        Self::SlideSubtitle,
        Self::SlideReference,
        Self::ThemeName,
        Self::CountdownText,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            Self::SlideTitle => "slide.title",
            Self::SlideContent => "slide.content",
            Self::SlideSubtitle => "slide.subtitle",
            Self::SlideReference => "slide.reference",
            Self::ThemeName => "theme.name",
            Self::CountdownText => "countdown.text",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::SlideTitle => "Slide title",
            Self::SlideContent => "Slide content",
            Self::SlideSubtitle => "Slide subtitle",
            Self::SlideReference => "Slide reference",
            Self::ThemeName => "Theme name",
            Self::CountdownText => "Countdown text",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct TextElement {
    #[serde(flatten)]
    pub base: BaseElement,
    pub content: String,
    pub binding: Option<TextBinding>,
    pub font_family: String,
    pub font_size: f32,
    pub font_weight: String,
    pub italic: Option<bool>,
    pub color: String,
    pub align: TextAlign,
    pub vertical_align: Option<VerticalAlign>,
    pub line_height: f32,
    pub letter_spacing: f32,
    pub shadow: bool,
    pub background_color: Option<String>,
    pub background_opacity: Option<f32>,
    pub padding: f32,
    pub radius: f32,
    pub uppercase: Option<bool>,
}

impl Default for TextElement {
    fn default() -> Self {
        Self {
            base: BaseElement {
                name: "Text".into(),
                z_index: 1,
                ..Default::default()
            },
            content: "Text".into(),
            binding: None,
            font_family: "Inter".into(),
            font_size: 64.0,
            font_weight: "600".into(),
            italic: None,
            color: "#ffffff".into(),
            align: TextAlign::Center,
            vertical_align: None,
            line_height: 1.25,
            letter_spacing: 0.0,
            shadow: true,
            background_color: None,
            background_opacity: Some(0.0),
            padding: 24.0,
            radius: 0.0,
            uppercase: None,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct ImageElement {
    #[serde(flatten)]
    pub base: BaseElement,
    pub src: String,
    pub asset_id: Option<String>,
    pub fit: Fit,
    pub radius: f32,
}

impl Default for ImageElement {
    fn default() -> Self {
        Self {
            base: BaseElement {
                name: "Image".into(),
                z_index: 2,
                frame: SceneFrame::new(720.0, 300.0, 480.0, 480.0),
                ..Default::default()
            },
            src: String::new(),
            asset_id: None,
            fit: Fit::Contain,
            radius: 12.0,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum ShapeKind {
    #[default]
    Rect,
    Circle,
}

impl ShapeKind {
    pub fn label(self) -> &'static str {
        match self {
            Self::Rect => "Rectangle",
            Self::Circle => "Circle",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum FillType {
    #[default]
    Solid,
    Linear,
    Radial,
}

impl FillType {
    pub fn label(self) -> &'static str {
        match self {
            Self::Solid => "Solid",
            Self::Linear => "Linear",
            Self::Radial => "Radial",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct ShapeElement {
    #[serde(flatten)]
    pub base: BaseElement,
    pub kind: ShapeKind,
    pub fill: String,
    pub fill_type: Option<FillType>,
    pub gradient_from: Option<String>,
    pub gradient_to: Option<String>,
    pub gradient_angle: Option<f32>,
    pub fill_opacity: Option<f32>,
    pub radius: f32,
}

impl Default for ShapeElement {
    fn default() -> Self {
        Self {
            base: BaseElement {
                name: "Shape".into(),
                z_index: 0,
                frame: SceneFrame::new(0.0, 820.0, SCENE_WIDTH, 180.0),
                ..Default::default()
            },
            kind: ShapeKind::Rect,
            fill: "rgba(10, 10, 12, 0.72)".into(),
            fill_type: None,
            gradient_from: None,
            gradient_to: None,
            gradient_angle: None,
            fill_opacity: None,
            radius: 16.0,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct CameraElement {
    #[serde(flatten)]
    pub base: BaseElement,
    pub device_id: String,
    /// Requested capture width in pixels (0 = device default).
    pub width: u32,
    /// Requested capture height in pixels (0 = device default).
    pub height: u32,
    /// Requested capture frame rate (0 = device default).
    pub fps: u32,
    pub fit: Fit,
    pub radius: f32,
    pub mirror: bool,
}

impl Default for CameraElement {
    fn default() -> Self {
        Self {
            base: BaseElement {
                name: "Camera".into(),
                z_index: 2,
                frame: SceneFrame::new(1320.0, 660.0, 520.0, 293.0),
                ..Default::default()
            },
            device_id: String::new(),
            width: 0,
            height: 0,
            fps: 0,
            fit: Fit::Cover,
            radius: 16.0,
            mirror: true,
        }
    }
}

/// Shared payload for display and window capture elements.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct CaptureElement {
    #[serde(flatten)]
    pub base: BaseElement,
    pub source_id: String,
    pub source_name: Option<String>,
    pub fit: Fit,
    pub radius: f32,
}

impl Default for CaptureElement {
    fn default() -> Self {
        Self {
            base: BaseElement {
                name: "Display capture".into(),
                z_index: 1,
                frame: SceneFrame::new(0.0, 0.0, SCENE_WIDTH, SCENE_HEIGHT),
                ..Default::default()
            },
            source_id: String::new(),
            source_name: None,
            fit: Fit::Cover,
            radius: 0.0,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct VideoDeviceElement {
    #[serde(flatten)]
    pub base: BaseElement,
    pub device_id: String,
    /// Requested capture width in pixels (0 = device default).
    pub width: u32,
    /// Requested capture height in pixels (0 = device default).
    pub height: u32,
    /// Requested capture frame rate (0 = device default).
    pub fps: u32,
    pub fit: Fit,
    pub radius: f32,
    pub mirror: bool,
}

impl Default for VideoDeviceElement {
    fn default() -> Self {
        Self {
            base: BaseElement {
                name: "Video capture device".into(),
                z_index: 1,
                frame: SceneFrame::new(0.0, 0.0, SCENE_WIDTH, SCENE_HEIGHT),
                ..Default::default()
            },
            device_id: String::new(),
            width: 0,
            height: 0,
            fps: 0,
            fit: Fit::Contain,
            radius: 0.0,
            mirror: true,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct AudioInputElement {
    #[serde(flatten)]
    pub base: BaseElement,
    pub device_id: String,
    pub muted: bool,
}

impl Default for AudioInputElement {
    fn default() -> Self {
        Self {
            base: BaseElement {
                name: "Audio input".into(),
                z_index: 0,
                frame: SceneFrame::new(0.0, 0.0, 0.0, 0.0),
                visible: false,
                ..Default::default()
            },
            device_id: String::new(),
            muted: false,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct MediaElement {
    #[serde(flatten)]
    pub base: BaseElement,
    pub src: String,
    pub asset_id: Option<String>,
    #[serde(rename = "loop")]
    pub loop_playback: bool,
    /// Send this media element's audio to the broadcast mix (never to local speakers).
    pub audio_enabled: bool,
    /// Per-element linear gain, 0..1. Only used when `audio_enabled` is true.
    pub volume: f32,
    pub fit: Fit,
    pub radius: f32,
}

impl Default for MediaElement {
    fn default() -> Self {
        Self {
            base: BaseElement {
                name: "Media".into(),
                z_index: 2,
                frame: SceneFrame::new(660.0, 290.0, 600.0, 500.0),
                ..Default::default()
            },
            src: String::new(),
            asset_id: None,
            loop_playback: true,
            audio_enabled: false,
            volume: DEFAULT_MEDIA_VOLUME,
            fit: Fit::Contain,
            radius: 12.0,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct SceneSourceElement {
    #[serde(flatten)]
    pub base: BaseElement,
    /// The nested scene document drawn inside this frame.
    pub scene_id: String,
    pub fit: Fit,
    pub radius: f32,
}

impl Default for SceneSourceElement {
    fn default() -> Self {
        Self {
            base: BaseElement {
                name: "Scene".into(),
                z_index: 2,
                frame: SceneFrame::new(660.0, 290.0, 600.0, 500.0),
                ..Default::default()
            },
            scene_id: String::new(),
            fit: Fit::Contain,
            radius: 12.0,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct BrowserElement {
    #[serde(flatten)]
    pub base: BaseElement,
    pub url: String,
    pub radius: f32,
    /// Capture rate for the embedded page, in frames per second (1–60).
    pub frame_rate: Option<f32>,
    /// Mirror the page or NDI feed horizontally in place.
    pub mirror: Option<bool>,
}

impl Default for BrowserElement {
    fn default() -> Self {
        Self {
            base: BaseElement {
                name: "Browser".into(),
                z_index: 2,
                frame: SceneFrame::new(560.0, 240.0, 800.0, 600.0),
                ..Default::default()
            },
            url: "https://".into(),
            radius: 8.0,
            frame_rate: Some(30.0),
            mirror: None,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct PresentationElement {
    #[serde(flatten)]
    pub base: BaseElement,
    pub fit: Fit,
    pub radius: f32,
    pub show_background: bool,
}

impl Default for PresentationElement {
    fn default() -> Self {
        Self {
            base: BaseElement {
                name: "Live presentation".into(),
                z_index: 2,
                frame: SceneFrame::new(560.0, 260.0, 800.0, 560.0),
                ..Default::default()
            },
            fit: Fit::Contain,
            radius: 10.0,
            show_background: false,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum SceneElement {
    Text(TextElement),
    Image(ImageElement),
    Shape(ShapeElement),
    Camera(CameraElement),
    Display(CaptureElement),
    Window(CaptureElement),
    VideoDevice(VideoDeviceElement),
    AudioInput(AudioInputElement),
    Media(MediaElement),
    Scene(SceneSourceElement),
    Browser(BrowserElement),
    Presentation(PresentationElement),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ElementKind {
    Text,
    Image,
    Shape,
    Camera,
    Display,
    Window,
    VideoDevice,
    AudioInput,
    Media,
    Scene,
    Browser,
    Presentation,
}

impl ElementKind {
    pub fn label(self) -> &'static str {
        match self {
            Self::Text => "Text",
            Self::Image => "Image",
            Self::Shape => "Shape",
            Self::Camera => "Camera",
            Self::Display => "Display capture",
            Self::Window => "Window capture",
            Self::VideoDevice => "Video capture device",
            Self::AudioInput => "Audio input",
            Self::Media => "Media",
            Self::Scene => "Scene",
            Self::Browser => "Browser / NDI",
            Self::Presentation => "Presentation",
        }
    }
}

impl SceneElement {
    pub fn kind(&self) -> ElementKind {
        match self {
            Self::Text(_) => ElementKind::Text,
            Self::Image(_) => ElementKind::Image,
            Self::Shape(_) => ElementKind::Shape,
            Self::Camera(_) => ElementKind::Camera,
            Self::Display(_) => ElementKind::Display,
            Self::Window(_) => ElementKind::Window,
            Self::VideoDevice(_) => ElementKind::VideoDevice,
            Self::AudioInput(_) => ElementKind::AudioInput,
            Self::Media(_) => ElementKind::Media,
            Self::Scene(_) => ElementKind::Scene,
            Self::Browser(_) => ElementKind::Browser,
            Self::Presentation(_) => ElementKind::Presentation,
        }
    }

    pub fn type_name(&self) -> &'static str {
        match self {
            Self::Text(_) => "text",
            Self::Image(_) => "image",
            Self::Shape(_) => "shape",
            Self::Camera(_) => "camera",
            Self::Display(_) => "display",
            Self::Window(_) => "window",
            Self::VideoDevice(_) => "videoDevice",
            Self::AudioInput(_) => "audioInput",
            Self::Media(_) => "media",
            Self::Scene(_) => "scene",
            Self::Browser(_) => "browser",
            Self::Presentation(_) => "presentation",
        }
    }

    pub fn base(&self) -> &BaseElement {
        match self {
            Self::Text(e) => &e.base,
            Self::Image(e) => &e.base,
            Self::Shape(e) => &e.base,
            Self::Camera(e) => &e.base,
            Self::Display(e) | Self::Window(e) => &e.base,
            Self::VideoDevice(e) => &e.base,
            Self::AudioInput(e) => &e.base,
            Self::Media(e) => &e.base,
            Self::Scene(e) => &e.base,
            Self::Browser(e) => &e.base,
            Self::Presentation(e) => &e.base,
        }
    }

    pub fn base_mut(&mut self) -> &mut BaseElement {
        match self {
            Self::Text(e) => &mut e.base,
            Self::Image(e) => &mut e.base,
            Self::Shape(e) => &mut e.base,
            Self::Camera(e) => &mut e.base,
            Self::Display(e) | Self::Window(e) => &mut e.base,
            Self::VideoDevice(e) => &mut e.base,
            Self::AudioInput(e) => &mut e.base,
            Self::Media(e) => &mut e.base,
            Self::Scene(e) => &mut e.base,
            Self::Browser(e) => &mut e.base,
            Self::Presentation(e) => &mut e.base,
        }
    }

    pub fn id(&self) -> &str {
        &self.base().id
    }

    pub fn name(&self) -> &str {
        &self.base().name
    }

    pub fn frame(&self) -> &SceneFrame {
        &self.base().frame
    }

    pub fn frame_mut(&mut self) -> &mut SceneFrame {
        &mut self.base_mut().frame
    }

    pub fn visible(&self) -> bool {
        self.base().visible
    }

    pub fn locked(&self) -> bool {
        self.base().locked
    }

    pub fn z_index(&self) -> i32 {
        self.base().z_index
    }

    pub fn supports_crop(&self) -> bool {
        matches!(
            self,
            Self::Image(_)
                | Self::Media(_)
                | Self::Camera(_)
                | Self::Display(_)
                | Self::Window(_)
                | Self::VideoDevice(_)
                | Self::Browser(_)
        )
    }

    /// NDI feeds ride on the browser element as `ndi://<name>`, matching the
    /// Electron scene model.
    pub fn ndi_source(&self) -> Option<String> {
        match self {
            Self::Browser(e) if e.url.to_ascii_lowercase().starts_with("ndi://") => {
                Some(decode_uri_component(&e.url[6..]))
            }
            _ => None,
        }
    }

    /// Whether this element contributes to the programme audio mix when the
    /// scene is active.
    pub fn contributes_audio(&self) -> bool {
        match self {
            Self::AudioInput(e) => !e.muted,
            Self::Media(e) => e.audio_enabled,
            _ => self.ndi_source().is_some(),
        }
    }
}

// ---------------------------------------------------------------------------
// Scene document
// ---------------------------------------------------------------------------

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct SceneDocument {
    pub version: u32,
    pub id: String,
    pub name: String,
    pub description: Option<String>,
    pub canvas: SceneCanvas,
    pub elements: Vec<SceneElement>,
    pub groups: Vec<SceneGroup>,
    pub transition: TransitionSettings,
    pub created_at: u64,
    pub updated_at: u64,
}

impl Default for SceneDocument {
    fn default() -> Self {
        Self {
            version: SCENE_VERSION,
            id: String::new(),
            name: "Untitled scene".into(),
            description: None,
            canvas: SceneCanvas::default(),
            elements: Vec::new(),
            groups: Vec::new(),
            transition: TransitionSettings::default(),
            created_at: 0,
            updated_at: 0,
        }
    }
}

pub fn now_millis() -> u64 {
    use std::time::{SystemTime, UNIX_EPOCH};
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

pub fn create_scene(name: &str) -> SceneDocument {
    let now = now_millis();
    SceneDocument {
        version: SCENE_VERSION,
        id: create_id("scene"),
        name: name.to_string(),
        description: None,
        canvas: SceneCanvas {
            width: SCENE_WIDTH,
            height: SCENE_HEIGHT,
            background: SceneBackground {
                kind: BackgroundKind::Solid,
                color: Some("#0e0e10".into()),
                ..Default::default()
            },
        },
        elements: Vec::new(),
        groups: Vec::new(),
        transition: TransitionSettings::default(),
        created_at: now,
        updated_at: now,
    }
}

// --- Element factories mirroring src/scene/types.ts ------------------------

pub fn create_text_element(patch: impl FnOnce(&mut TextElement)) -> TextElement {
    let defaults = TextElement::default();
    let mut element = TextElement {
        base: BaseElement {
            id: create_id("el"),
            frame: SceneFrame::new(260.0, 420.0, 1400.0, 240.0),
            ..defaults.base.clone()
        },
        ..defaults
    };
    patch(&mut element);
    element
}

pub fn create_shape_element(patch: impl FnOnce(&mut ShapeElement)) -> ShapeElement {
    let mut element = ShapeElement {
        base: BaseElement {
            id: create_id("el"),
            ..ShapeElement::default().base
        },
        ..ShapeElement::default()
    };
    patch(&mut element);
    element
}

pub fn create_camera_element(patch: impl FnOnce(&mut CameraElement)) -> CameraElement {
    let mut element = CameraElement {
        base: BaseElement {
            id: create_id("el"),
            ..CameraElement::default().base
        },
        ..CameraElement::default()
    };
    patch(&mut element);
    element
}

pub fn create_image_element(patch: impl FnOnce(&mut ImageElement)) -> ImageElement {
    let mut element = ImageElement {
        base: BaseElement {
            id: create_id("el"),
            ..ImageElement::default().base
        },
        ..ImageElement::default()
    };
    patch(&mut element);
    element
}

pub fn create_capture_element(
    kind: ElementKind,
    patch: impl FnOnce(&mut CaptureElement),
) -> SceneElement {
    let mut element = CaptureElement {
        base: BaseElement {
            id: create_id("el"),
            name: if kind == ElementKind::Window {
                "Window capture".into()
            } else {
                "Display capture".into()
            },
            ..CaptureElement::default().base
        },
        ..CaptureElement::default()
    };
    patch(&mut element);
    match kind {
        ElementKind::Window => SceneElement::Window(element),
        _ => SceneElement::Display(element),
    }
}

pub fn create_video_device_element(
    patch: impl FnOnce(&mut VideoDeviceElement),
) -> VideoDeviceElement {
    let mut element = VideoDeviceElement {
        base: BaseElement {
            id: create_id("el"),
            ..VideoDeviceElement::default().base
        },
        ..VideoDeviceElement::default()
    };
    patch(&mut element);
    element
}

pub fn create_audio_input_element(patch: impl FnOnce(&mut AudioInputElement)) -> AudioInputElement {
    let mut element = AudioInputElement {
        base: BaseElement {
            id: create_id("el"),
            ..AudioInputElement::default().base
        },
        ..AudioInputElement::default()
    };
    patch(&mut element);
    element
}

pub fn create_media_element(patch: impl FnOnce(&mut MediaElement)) -> MediaElement {
    let mut element = MediaElement {
        base: BaseElement {
            id: create_id("el"),
            ..MediaElement::default().base
        },
        ..MediaElement::default()
    };
    patch(&mut element);
    element
}

pub fn create_scene_source_element(
    patch: impl FnOnce(&mut SceneSourceElement),
) -> SceneSourceElement {
    let mut element = SceneSourceElement {
        base: BaseElement {
            id: create_id("el"),
            ..SceneSourceElement::default().base
        },
        ..SceneSourceElement::default()
    };
    patch(&mut element);
    element
}

pub fn create_browser_element(patch: impl FnOnce(&mut BrowserElement)) -> BrowserElement {
    let mut element = BrowserElement {
        base: BaseElement {
            id: create_id("el"),
            ..BrowserElement::default().base
        },
        ..BrowserElement::default()
    };
    patch(&mut element);
    element
}

/// NDI is a video feed rather than a web page, so it rides on the browser
/// element via `ndi://<name>` and resolves through the native MJPEG bridge.
pub fn create_ndi_element(
    source_name: &str,
    patch: impl FnOnce(&mut BrowserElement),
) -> BrowserElement {
    let mut element = BrowserElement {
        base: BaseElement {
            id: create_id("el"),
            name: format!("NDI · {source_name}"),
            frame: SceneFrame::new(0.0, 0.0, SCENE_WIDTH, SCENE_HEIGHT),
            z_index: 1,
            ..BrowserElement::default().base
        },
        url: format!("ndi://{}", encode_uri_component(source_name)),
        radius: 0.0,
        ..BrowserElement::default()
    };
    patch(&mut element);
    element
}

pub fn create_presentation_element(
    patch: impl FnOnce(&mut PresentationElement),
) -> PresentationElement {
    let mut element = PresentationElement {
        base: BaseElement {
            id: create_id("el"),
            ..PresentationElement::default().base
        },
        ..PresentationElement::default()
    };
    patch(&mut element);
    element
}

/// Minimal percent-encoding for NDI source names (mirrors `encodeURIComponent`
/// for the characters that occur in source names).
pub fn encode_uri_component(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for byte in input.bytes() {
        let keep = byte.is_ascii_alphanumeric()
            || matches!(
                byte,
                b'-' | b'_' | b'.' | b'!' | b'~' | b'*' | b'\'' | b'(' | b')'
            );
        if keep {
            out.push(byte as char);
        } else {
            out.push_str(&format!("%{byte:02X}"));
        }
    }
    out
}

/// Inverse of [`encode_uri_component`]: decodes `%XX` sequences as UTF-8 and
/// leaves malformed escapes untouched. Mirrors `decodeURIComponent` for NDI
/// source names.
pub fn decode_uri_component(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out: Vec<u8> = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() + 0 + 1 && i + 2 <= bytes.len() - 1 {
            let hi = (bytes[i + 1] as char).to_digit(16);
            let lo = (bytes[i + 2] as char).to_digit(16);
            if let (Some(hi), Some(lo)) = (hi, lo) {
                out.push(((hi << 4) | lo) as u8);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Clamp a media volume value into the 0..1 range and repair non-finite input.
pub fn normalise_media_volume(value: f32) -> f32 {
    if value.is_finite() {
        value.clamp(0.0, 1.0)
    } else {
        DEFAULT_MEDIA_VOLUME
    }
}

/// Fills fields that an older or hand-edited document may be missing. The
/// semantics mirror `normaliseScene()` from `src/scene/types.ts`:
///  - default canvas and background,
///  - default transition,
///  - visible/locked defaults,
///  - media audioEnabled/volume clamping,
///  - scene v1 video-device `cover` → `contain` migration.
pub fn normalise_scene(input: SceneDocument) -> SceneDocument {
    let source_version = if input.version == 0 { 1 } else { input.version };
    let base = create_scene(if input.name.trim().is_empty() {
        "Untitled scene"
    } else {
        &input.name
    });
    let mut scene = input;
    scene.version = SCENE_VERSION;
    scene.canvas.width = if scene.canvas.width > 0.0 {
        scene.canvas.width
    } else {
        SCENE_WIDTH
    };
    scene.canvas.height = if scene.canvas.height > 0.0 {
        scene.canvas.height
    } else {
        SCENE_HEIGHT
    };
    scene.transition = scene.transition.normalized();
    if scene.id.trim().is_empty() {
        scene.id = base.id;
    }
    if scene.name.trim().is_empty() {
        scene.name = base.name;
    }
    for element in &mut scene.elements {
        if element.base().id.trim().is_empty() {
            element.base_mut().id = create_id("el");
        }
        if element.kind() == ElementKind::Media {
            if let SceneElement::Media(media) = element {
                media.volume = normalise_media_volume(media.volume);
            }
        }
        if source_version < 2 {
            if let SceneElement::VideoDevice(video) = element {
                if video.fit == Fit::Cover {
                    video.fit = Fit::Contain;
                }
            }
        }
    }
    scene
}

/// Apply a diffuse partial update to an element. Rust's typed model does not
/// have JS object spreads, so callers use this helper to patch the fields they
/// own while preserving everything else.
pub fn find_element<'a>(scene: &'a SceneDocument, element_id: &str) -> Option<&'a SceneElement> {
    scene
        .elements
        .iter()
        .find(|element| element.id() == element_id)
}

pub fn find_element_mut<'a>(
    scene: &'a mut SceneDocument,
    element_id: &str,
) -> Option<&'a mut SceneElement> {
    scene
        .elements
        .iter_mut()
        .find(|element| element.id() == element_id)
}

// ---------------------------------------------------------------------------
// Test helpers / sample documents
// ---------------------------------------------------------------------------

/// A concise JSON fixture matching the structure written by the Electron app
/// (used by tests to prove compatibility with existing persisted libraries).
pub fn legacy_scene_json() -> &'static str {
    r##"{
      "version": 1,
      "id": "scene-legacy",
      "name": "Legacy Sunday",
      "canvas": { "width": 1920, "height": 1080, "background": { "type": "gradient", "from": "#111827", "to": "#020617", "angle": 160 } },
      "elements": [
        {
          "id": "el-text",
          "type": "text",
          "name": "Verse",
          "frame": { "x": 200, "y": 300, "width": 1520, "height": 480 },
          "visible": true,
          "locked": false,
          "zIndex": 2,
          "content": "Slide text",
          "binding": "slide.content",
          "fontFamily": "Inter",
          "fontSize": 88,
          "fontWeight": "600",
          "color": "#ffffff",
          "align": "center",
          "lineHeight": 1.25,
          "letterSpacing": 0,
          "shadow": true,
          "backgroundOpacity": 0,
          "padding": 24,
          "radius": 0
        },
        {
          "id": "el-cam",
          "type": "camera",
          "name": "Camera",
          "frame": { "x": 0, "y": 0, "width": 1920, "height": 1080 },
          "visible": true,
          "locked": false,
          "zIndex": 1,
          "deviceId": "",
          "fit": "cover",
          "radius": 0,
          "mirror": true
        },
        {
          "id": "el-media",
          "type": "media",
          "name": "Loop",
          "frame": { "x": 0, "y": 0, "width": 1920, "height": 1080 },
          "visible": false,
          "locked": false,
          "zIndex": 3,
          "src": "media://loop.mp4",
          "loop": true,
          "audioEnabled": true,
          "volume": 1.8,
          "fit": "cover",
          "radius": 0
        },
        {
          "id": "el-video",
          "type": "videoDevice",
          "name": "Capture card",
          "frame": { "x": 100, "y": 100, "width": 800, "height": 450 },
          "visible": true,
          "locked": false,
          "zIndex": 4,
          "deviceId": "usb-capture",
          "fit": "cover",
          "radius": 0,
          "mirror": false
        }
      ],
      "transition": { "type": "crossfade", "durationMs": 500 },
      "createdAt": 1700000000000,
      "updatedAt": 1700000000001
    }"##
}
