# Phase 3 — Native Audio and Video Engine

This document describes the Phase 3 media architecture, the library/backend
evaluation and the platform strategy implemented inside `broadcast-native/`.
The Phase 2 scene engine, authoritative CPU compositor, Preview/Programme
routing and Programme frame-output contract are preserved without a competing
Programme compositor.

## Architecture

```
Scene library + activation graph + AudioMixer (broadcast-core)
        │  visible elements, nested scenes, audio channels, audio config
        ▼
BroadcastCore::build_media_requirements()  →  MediaRequirements
        │
        ▼
MediaEngine (background threads, GPUI-independent)
  ├── device catalogue / selection (ALSA PCM + V4L2 + local ffmpeg probe)
  ├── Video sessions  ── shared by logical source key ──▶ MediaFrameStore
  │     ├── Camera / VideoDevice ── V4L2 capture thread (mmap 4-buffer ring)
  │     └── MediaFile ── ffmpeg video + audio workers (play/pause/seek/loop)
  ├── Audio sessions
  │     ├── capture devices (ALSA blocking thread → CaptureConverter → PcmRing)
  │     ├── media audio decoders (ffmpeg PCM → PcmRing)
  │     ├── monitor output (mixer → monitor PcmRing → ALSA playback thread)
  │     └── Programme mixer thread (10 ms blocks, preallocated scratch,
  │          lock-free SPSC rings, gain/mute/modes/delay/soft limiter,
  │          atomic metering, no UI dependency)
  └── MediaClock (monotonic session timeline, offset, drift, discontinuities)
        │
        ├── MediaFrameStore latest frames shared with render worker mirror
        ▼
Phase 2 SoftwareBackend compositor (authoritative Programme video output)
  Camera / VideoDevice / Media layers draw live frames + status/placeholders
        │
        ▼
Existing bounded Programme OutputFrame queue → future Phase 4 encoder/transport
```

### Core integration and ownership

- **Scene engine** decides activation: `BroadcastCore::build_media_requirements`
  walks the visible **Programme**, **Preview**, transition-outgoing and editor
  roots up to depth 3 with cycle protection. Requirements are deduplicated by
  logical source key (`camera:<device>`, `video:<device>`,
  `media:<elementId>`), plus Programme audio channel strips.
- **Audio engine** owns capture devices, media audio rings, mixing, delay,
  monitoring and metering. Existing `AudioConfig` modes are authoritative:
  `Device` = microphone/line only, `Program` = scene/media audio only,
  `Mix` = microphone + scene/media, `Silent` = no capture/monitor streams and
  zero programme audio.
- **Video engine** owns capture/decode workers, format negotiation, source
  sessions, playback controls and the shared frame store. Preview, Programme and
  editor share one capture session for the same camera device/key; unrelated
  active sources are never restarted when a scene changes. Outgoing transition
  sources remain active until the transition completes.
- **Compositor** remains the single authoritative Programme video producer. The
  render worker mirror receives the shared `Arc<MediaFrameStore>` in its
  `RenderStateSnapshot`; its backend renders the current frame for Camera,
  VideoDevice and Media layers. No second Programme renderer exists.
- **Audio output** is exposed as a stable 48 kHz stereo Programme mix through
  `AudioMeterState`, the current `MixerPlan`, `MediaDiagnostics` and the mixer
  monitor ring. Phase 4 encoders can consume this without depending on source
  implementations.
- **Failure isolation:** one missing/corrupt camera frame, failed media decode or
  audio device loss does not crash the app or affect unrelated sources. Failed
  device sessions release their handle/thread, report an error and retry with the
  existing 500/1000/2000/5000 ms backoff. Stale audio streams are stopped when
  modes/scenes change.

## Library and backend evaluation

The environment builds offline from the existing Cargo registry cache and has
runtime `libasound.so.2`, V4L2 UAPI and system `ffmpeg`/`ffprobe`, but no ALSA
development headers/symlinks. New third-party crates (`cpal`, `symphonia`,
`rubato`, `ringbuf`, `nokhwa`, GStreamer bindings) could not be fetched or built
without introducing unavailable build dependencies, so the final stack uses
existing crates plus direct system interfaces rather than vendoring/forcing
unverified dependencies:

| Concern | Evaluated | Selected in Phase 3 | Why |
| --- | --- | --- | --- |
| Audio capture/playback | `cpal` (ALSA/Pulse/WASAPI/CoreAudio), raw ALSA | **Direct ALSA FFI loaded via `dlopen` from `libasound.so.2`** | Real Linux hardware with zero build-time headers/symlinks; explicit error if libasound absent; hardware I/O isolated in blocking threads. `cpal` remains a good cross-platform Phase 4 backend behind the same `MediaPlatform` trait. |
| Audio decoding | `symphonia`, custom WAV, ffmpeg | **ffmpeg/ffprobe PCM subprocess + bounded PCM rings** (local files), existing WAV/embedded image decoders untouched | Handles common video containers and extracted audio with one dependency already present on target; no network/streaming supervision.
| Resampling/format conversion | `rubato`, custom converter | **Custom allocation-free `CaptureConverter`** (linear interpolation, channel layout conversion, i16→f32, 44.1/48/etc.) | Small, deterministic, no extra crate; all device formats negotiated through ALSA and converted to the 48 kHz stereo engine rate. |
| Lock-free buffers | `ringbuf`, crossbeam | **Custom SPSC `PcmRing`** (atomic monotonic indexes, preallocated `Box<[f32]>`, overrun/underrun counters) | Bounded, allocation-free and lock-free in the per-block mix path; tests cover wrap/full/empty behavior. |
| Video camera capture | `nokhwa`, GStreamer, V4L2 | **Direct Linux V4L2 UAPI via libc ioctl/mmap** | Real enumeration of formats/resolutions/frame rates, 4-buffer mmap capture, YUYV/UYVY/RGB24/BGR24/MJPEG conversion, disconnect errors and retry; no extra native dependency. |
| Video decode | GStreamer/FFmpeg libraries, system ffmpeg | **System `ffmpeg`/`ffprobe` local-file workers** | Real local video/audio playback with PTS preserved and bounded rings; no RTMP/streaming supervision in Phase 3. |
| UI rendering | GPUI 0.3 (unchanged) | Existing render worker + UI; audio/video workers independent of GPUI | Mixer/capture/decode run on dedicated threads; UI only reads snapshots/meters/frames asynchronously. |

The `MediaPlatform` trait is the seam for future alternative backends
(`cpal`/`symphonia`/`nokhwa` or Windows/macOS implementations). Non-Linux
builds currently return explicit “not implemented on this OS” errors rather
than fake devices.

## Audio engine details

- Device enumeration uses `snd_device_name_hint` and exposes real PCM IDs/names
  for capture and playback. Selection uses `AudioConfig.device_id` (microphone)
  and `AudioMonitorSettings.device_id` (monitoring output).
- Capture threads open the selected ALSA PCM with `SND_PCM_FORMAT_S16_LE`,
  interleaved access, requested 48 kHz/stereo with fallback through supported
  rates/channels, then convert to engine format with `CaptureConverter`. The
  negotiated device format is recorded in diagnostics.
- The mixer thread runs 480-frame blocks (10 ms at 48 kHz). `ProgrammeAudioMixer`
  uses preallocated scratch buffers and no locks/allocations inside
  `process_block`; it drains unique source rings once, fans out to channel
  strips, applies channel/programme gain/mute and mode routing, applies the
  0–5000 ms delay line, soft-limits to ±1.0, writes monitoring output and
  publishes atomic peak/RMS/channel meters with 20%/block decay.
- Clipping prevention uses a soft-knee limiter above 0.95; unit and integration
  tests verify sums beyond unity stay bounded and report ≤0 dBFS.
- Monitoring is a one-way output ring to the selected playback device; it has no
  path back into capture or the Programme bus, preventing internal feedback.
- Disconnection/error detection stops the failed handle, records error/restart
  counters and retries with backoff. Mode changes stop unused streams:
  Silent stops capture+monitor, Program stops microphone capture, Device drops
  scene channels.

## Video and media-file details

- Camera enumeration uses `VIDIOC_QUERYCAP`, `ENUM_FMT`,
  `ENUM_FRAMESIZES`, `ENUM_FRAMEINTERVALS`; format negotiation scores exact
  resolution/aspect/fps and prefers uncompressed formats before MJPEG when
  otherwise equal. Capture uses `S_FMT`, `S_PARM/G_PARM`, `REQBUFS`,
  `QUERYBUF`, `mmap`, `QBUF`, `STREAMON`, polled `DQBUF`; disconnect/poll errors
  mark the source error for engine retry.
- `VideoFrame` carries RGBA8 pixels, monotonic session `timestamp_us`, preserved
  media PTS (`media_pts_us`) and per-source sequence. `MediaFrameStore` holds a
  latest-frame slot per key and tracks received/dropped/failed/processing ms/fps
  and queue pressure; a bounded drop-oldest `BoundedVideoQueue` is also tested.
- Media files are probed with `ffprobe`; video and audio workers decode local
  files with `-re` pacing into the frame store and bounded PCM ring. Playback
  supports play, pause, stop, seek, loop and position/duration/ended status;
  workers restart ffmpeg segments on seek/state changes and kill child processes
  on stop/release. Missing/remote/asset URLs fail explicitly.
- Camera/VideoDevice/Media elements carry optional requested width/height/fps
  (0 = auto) and get real controls in the scene editor; camera preview is the
  editor canvas itself.

## Synchronisation

`MediaClock` establishes a monotonic session timeline. Video frame timestamps
anchor to session time by source PTS; `map_video_timestamp` detects backwards
jumps/large gaps (seek, reconnect) and starts a recovered segment. Audio chunks
are mapped by sample count (`map_audio_chunk`), with a configurable offset
(existing A/V delay), smoothed audio-clock drift measurement against the session
clock, rate estimate, strict monotonic output, and gap/backwards-jump recovery.
The engine also measures live mixer sample-clock drift and A/V offset from the
shared monotonic timebase for diagnostics. Canonical media timestamps are never
replaced solely by packet-arrival wall-clock times.

## Hardware and automated validation

- **Automated deterministic tests** use `MockPlatform` (explicitly labelled
  test-only) with manual PCM/frame injection/failure/retry: audio enumeration,
  format negotiation, gain/mute/modes/clipping/delay/meters/monitoring/device
  failure, bounded buffers, video negotiation/frames/timestamps/queue,
  shared capture across Preview/Programme/editor/nested scenes, independent
  source activation, media playback controls/audio mixing, and A/V clock
  offset/drift/discontinuity recovery.
- **Native smoke test** enumerates real ALSA/V4L2 (no fake devices) and
  generates/plays a real local MP4 via ffmpeg, verifying video frame + audio
  mixer delivery. Tests skip only the generated-file portion if system ffmpeg is
  absent.
- **Manual hardware checks on the test Linux machine:** ALSA capture/monitor
  opened the real default PipeWire/ALSA device (non-zero input meter and active
  monitor status); V4L2 enumerated a USB Video (uvcvideo) capture device with
  MJPG/YUYV capabilities and delivered 1280×720 frames rendered in the editor
  canvas (one initial corrupt MJPEG frame was counted and recovered on the next
  frame without taking the source offline). No physical camera lens scene was
  available beyond the capture device's test-pattern output.
