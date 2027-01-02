//! # broadcast-core
//!
//! GPUI-independent foundation for the native Live Psalm broadcast workspace.
//!
//! This crate owns the scene document model, scene library, activation graph,
//! transition state, compositor contracts and render-planning data flow,
//! audio configuration, broadcast session/output state, validated stream
//! configuration, diagnostics and clearly-labelled mock adapters.
//!
//! **It has no GPUI dependency.** The GPUI application lives in the `app/`
//! workspace member and consumes this crate's public API. Real media capture,
//! decoding, encoding and transport are Phase 2 work; the contracts in
//! [`compositor`], [`transport`] and [`mock`] define where they plug in.

pub mod activation;
pub mod audio;
pub mod broadcast;
pub mod broadcast_engine;
pub mod compositor;
pub mod config;
pub mod diagnostics;
pub mod frame_output;
pub mod library;
pub mod media;
pub mod mock;
pub mod network;
pub mod output;
pub mod render;
pub mod scene;
pub mod studio;
pub mod transition;
pub mod transport;

pub use activation::{ActivationSnapshot, ActivationSurface, SceneActivationGraph};
pub use audio::{AudioConfig, AudioMixer, AudioSourceSetting};
pub use broadcast::{BroadcastCore, BroadcastSettings, CoreEvent, RenderStateSnapshot, Surface};
pub use compositor::{
    ComposedFrame, CompositionOptions, CompositionPlan, CompositorBackend, FrameData, LayerContent,
    LayerPlan, PlanOnlyBackend, RenderRequest, SurfaceKind,
};
pub use config::{
    ConfigError, Destination, DestinationPlatform, EncoderKind, EncoderPreset, OutputSettings,
    RecordingFormat, RecordingQuality, StreamProtocol, ValidatedStreamSettings,
};
pub use diagnostics::{DiagnosticEntry, DiagnosticSeverity, Diagnostics, DiagnosticsSnapshot};
pub use frame_output::{
    BoundedFrameQueue, ColorPrimaries, ColorRange, ColorSpaceInfo, FrameMetadata, FramePixels,
    FramePushOutcome, FrameQueueStats, OutputFrame, PixelFormat, TransferFunction,
};
pub use library::SceneLibrary;
pub use media::{
    MediaCapabilities, MediaDeviceCatalog, MediaDiagnostics, MediaEngine, MediaFrameStore,
    MediaPlatform, MediaRequirements, MediaSourcePhase, NdiBandwidth, NdiColorFormat,
    NdiReceiveConfig,
};
pub use output::{DestinationOutputState, OutputManager, RecordingStatus};
pub use render::SoftwareBackend;
pub use scene::model::{
    AnimationPreset, BackgroundKind, ElementAnimation, SceneBackground, SceneCanvas, SceneCrop,
    SceneDocument, SceneElement, SceneFrame, SceneGroup, TransitionKind, TransitionSettings,
};
pub use studio::{ProgrammeSource, StudioOutputState, StudioSurface, StudioTransition};
pub use transition::{ActiveTransition, TransitionController};
