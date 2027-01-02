//! Native audio/video media engine (Phase 3).
//!
//! The scene engine/activation graph decides which logical sources are needed;
//! this module owns real device discovery/capture, local media file decoding,
//! Programme audio mixing/monitoring, shared source sessions and a common
//! monotonic media clock. The Phase 2 compositor remains the authoritative
//! Programme video producer and consumes live frames from [`MediaFrameStore`].

pub mod clock;
pub mod engine;
pub mod mixer;
pub mod mock;
mod native;
pub mod video;

pub use clock::{
    AudioFormat, CaptureConverter, MappedAudioTimestamp, MediaClock, SyncSnapshot,
    negotiate_audio_format,
};
pub use engine::{
    AudioChannelRequirement, AudioChannelSource, AudioDiagnostics, AudioEngineSettings,
    AudioMonitorSettings, MediaDiagnostics, MediaEngine, MediaHandle, MediaPlatform,
    MediaPlaybackControl, MediaPlaybackSnapshot, MediaRequirements, MediaThreadStatus,
    MediaTimebase, PlaybackState, VideoDiagnostics, VideoSourceRequirement,
};
pub use mixer::{
    AudioChannelLevel, AudioMeterSnapshot, AudioMeterState, ENGINE_BLOCK_FRAMES, MixerBus,
    MixerChannel, MixerPlan, MixerSource, MixerSourceKind, PcmRing, ProgrammeAudioMixer,
};
pub use mock::MockPlatform;
pub use native::NativePlatform;
pub use video::{
    AudioDeviceInfo, BoundedVideoQueue, CameraDeviceInfo, MediaCapabilities, MediaDeviceCatalog,
    MediaFrameStore, MediaSourcePhase, NdiBandwidth, NdiColorFormat, NdiReceiveConfig,
    VideoDirection, VideoFormat, VideoFrame, VideoSourceDiagnostics, VideoSourceKind,
};
