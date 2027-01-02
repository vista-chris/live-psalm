# Phase 4 — Native Encoding, Streaming and Recording

Phase 4 adds real H.264/AAC encoding, RTMP/RTMPS streaming, multi-destination
isolation, adaptive-bitrate profile restarts, reconnection and verified local
recording inside `broadcast-native/`. The Phase 2 Programme compositor and the
Phase 3 Programme audio/mixer remain authoritative; Phase 4 is a downstream
consumer and never renders a second Programme picture or mixes a second
Programme audio bus.

## Pipeline

```
Phase 2 Programme compositor ── ComposedFrame pixels (Arc<[u8]>) ──┐
                                                                   ▼
Phase 3 Programme mixer ── post-limiter/post-delay 48 kHz stereo f32 ProgrammeAudioSink
                                                                   │
                                              ProgrammeInputHub (latest video slot + bounded audio ring)
                                                                   │
              ┌────────────────────────────────────────────────────┴───────────────────────────┐
              │ ControllerState (background thread, lazy start)                                │
              │  · capability probe (FFmpeg + real libx264/nvenc/vaapi/qsv/aac probes)          │
              │  · profile sharing: one SharedEncoder per distinct EncoderProfile               │
              │  · AudioDistributor: Programme sink → per-profile PcmRing subscribers           │
              │  · destination/recording consumers, retry timers, adaptive-bitrate sampling     │
              └───────────────┬──────────────────────────────────────────────┬─────────────────┘
                              │                                              │
                 SharedEncoder(profile)                          MuxerHandle per consumer
                 FFmpeg encoder subprocess                       FFmpeg `-c copy` subprocess
                 raw RGBA FIFO + raw f32le FIFO                  FLV from stdin → output
                        │ stdout FLV tags                                ▲
                        ▼                                                │
                 FLV parser + EncoderFanout ── bounded sync_channel per destination/recording
                        │
                        ├── destination RTMP/RTMPS muxer (independent process/queue)
                        ├── destination RTMP/RTMPS muxer (independent process/queue)
                        └── local recording muxer MP4/MKV/FLV (independent process/queue)
```

### Source integration

- `BroadcastCore` owns one `ProgrammeInputHub`. Every authoritative Programme
  publication (`publish_programme_frame`) stores the shared RGBA pixels in the
  hub's single latest-frame slot; late consumers never accumulate unbounded
  frames and overwrites are counted.
- `MediaEngine` receives the hub's `ProgrammeAudioSink`. The Phase 3 mixer
  writes post-limiter/post-delay 48 kHz stereo f32 samples into its bounded
  3-second `PcmRing` only while a broadcast consumer is active. The configured
  A/V delay is synchronized into the hub and appears in Phase 4 sync diagnostics.
- Audio is fanned out by a background `AudioDistributor` into per-profile rings,
  so every distinct encoder profile receives the same Programme audio without
  blocking the mixer or hot-path UI thread.
- Output settings are locked by `BroadcastCore` while streaming or recording is
  active; duplicate starts are rejected and repeated stops are idempotent.

## Backend choice

The verified target stack is the installed **system FFmpeg 8.0.1** with
`libx264`, the native `aac` encoder and FFmpeg's RTMP/RTMPS protocol support.
The Phase 4 engine supervises FFmpeg as child processes rather than linking
codec/network libraries:

| Concern | Alternatives considered | Selected | Reason |
| --- | --- | --- | --- |
| H.264/AAC encode | Rust x264/openh264 bindings, GStreamer, libav* bindings | **Supervised `ffmpeg` encoder subprocess** | Available and verified offline; no missing `-dev` headers or vendored native build; codec/format quirks stay isolated; crash/stop supervision is explicit. |
| Muxing/streaming | Rust RTMP crates, in-process FLV muxer | **Independent `ffmpeg -c copy` muxer per destination/recording** | One encoded FLV tag stream can feed multiple consumers; RTMP/RTMPS/TLS behavior is delegated to FFmpeg; a failed destination process cannot affect another destination or the encoder. |
| Transport between Rust and FFmpeg | Pipes with framing, sockets, shared memory | **Named FIFOs (mode 0600) in a per-encoder directory (mode 0700) + stdin/stdout pipes** | Raw RGBA video and f32 audio are continuous unframed streams; FIFOs let FFmpeg read exactly as its raw demuxers expect while Rust writes non-blocking with bounded exit detection. |
| FLV fan-out | Re-encode per destination | **Rust FLV parser + per-consumer bounded queues** | Destinations sharing the same effective profile share one encoder; stream/recording muxers only copy tags. |
| Recording | Custom MP4/MKV/FLV writer | **Supervised `ffmpeg -c copy` muxer into MP4/MKV/FLV** | Real container finalization and moov/meta handling via FFmpeg; validated afterwards with `ffprobe`. |

If FFmpeg is absent or lacks a requested encoder the engine reports an explicit
error; when hardware encoding is requested but unavailable, it records a
diagnostic fallback note and uses available `libx264`. No fake codec is
substituted.

## Encoding profiles and FFmpeg commands

An `EncoderProfile` is the exact key used for sharing:
`(width, height, fps, video_bitrate_kbps, audio_bitrate_kbps, audio_sample_rate,
audio_channels, keyframe_interval_sec, encoder, preset, adaptive_bitrate)`.

- Destinations with identical effective profiles share one `SharedEncoder`.
  Per-destination overrides (resolution, fps, video/audio bitrate, adaptive
  override) produce distinct profiles/encoders when they differ.
- `RecordingQuality::MatchStream` uses the stream profile unless adaptive
  bitrate is enabled; `RecordingQuality::High` doubles the video bitrate (clamped
  to 400–80000 kbps) and uses the `High`/medium preset. Recording profiles always
  have `adaptive_bitrate=false` so a streaming ABR restart never interrupts the
  local file; when streaming has ABR enabled, recording gets a dedicated
  continuous encoder profile.

Encoder command shape (`build_encoder_command`):

- Raw inputs: `-f rawvideo -pix_fmt rgba -video_size WxH -framerate FPS` and
  `-f f32le -ar 48000 -ac 2`, each preceded by `-probesize 32 -analyzeduration 0`
  so FFmpeg starts immediately on raw FIFOs without probing delay.
- Video: `libx264` with preset mapping (`Low`→ultrafast, `Standard`→veryfast,
  `High`/`Custom`→medium), `-tune zerolatency -profile:v main -pix_fmt yuv420p`,
  GOP/keyframe interval `keyframe_interval_sec * fps` with
  `-keyint_min == -g -sc_threshold 0`, and constant bitrate controls
  `-b:v Nk -maxrate Nk -bufsize 2Nk`.
- Hardware paths: `h264_nvenc`, `h264_qsv`, `h264_vaapi` command builders exist
  and are capability-probed with real synthetic encodes; the test host has no
  matching hardware, so probes mark them unavailable and fallback to `libx264`
  is verified.
- Audio: native `aac` at the configured bitrate/sample rate/channels.
- Output: FLV to `pipe:1` with `-flvflags no_duration_filesize` for live tag
  streaming.

The video feeder paces to the profile fps from a monotonic session start,
duplicates the latest Programme frame when the source updates slower than the
encoder rate, reports source frame drops and feeder lag, and writes to the FIFO
with non-blocking exit/stop checks. The audio feeder writes exact 48 kHz stereo
sample blocks from its profile ring, padding silence and counting underruns
rather than stalling.

## FLV fan-out, queues and supervision

- The encoder stdout FLV stream is parsed by a real FLV header/tag parser
  (`flv.rs`) supporting big-endian 24-bit timestamps plus the extended byte,
  script/sequence-header classification and keyframe detection.
- The fan-out caches the FLV header, script metadata and audio/video sequence
  headers. A consumer registered mid-stream receives that bootstrap and starts
  on the next video keyframe, so late recording/streaming starts decode cleanly.
- Every destination and recording gets its own bounded `sync_channel` queue
  (`consumer_queue_tags`, default 64 tags) and its own writer/FFmpeg muxer.
  When a consumer's queue is full, **only that consumer** is marked stopped,
  removed from fan-out, its dropped-tag count is incremented and a backpressure
  event is sent to the controller; healthy consumers keep receiving tags.
  Backpressure is also one of the adaptive-bitrate triggers.
- All encoder and muxer processes are spawned in their own process group with
  Linux parent-death cleanup, reaped by dedicated waiter threads, with bounded
  stdout/stderr/progress readers, SIGTERM→timeout→SIGKILL termination, and
  atomic exit slots. Recording stop finalizes gracefully by closing stdin/EOF
  and waiting for FFmpeg to write the container trailer.

## Streaming, recovery and isolation

- Each enabled RTMP/RTMPS destination runs an independent FFmpeg muxer consuming
  FLV tags from stdin (`-f flv -i pipe:0 -map 0:v:0 -map 0:a:0? -c copy -f flv
  -progress pipe:1 -stats_period 0.25 -nostats`). RTMPS passes
  `-tls_verify 1|0`; verification defaults on. The UI labels disabling
  verification as “Allow self-signed (test only)” and it is used only for the
  local TLS test endpoint.
- Destination status flows `Connecting → Connected → Streaming`, with
  `Reconnecting`, `Stopping`, `Stopped`, `Failed`, `Disabled`. Progress/size/
  fps/bitrate are measured from FFmpeg progress output and bytes written.
- On unexpected muxer exit the destination is isolated and retried with the
  configured `RetryPolicy` (default max 8 attempts, base 1 s, factor 1.7,
  max 30 s, deterministic ±15% jitter, 250 ms floor). HTTP 401/403, unauthorized/
  authentication/access-denied/invalid-key/permission messages are classified as
  non-retryable authentication failures. Retry attempts reset after 5 s healthy
  streaming. Other destinations and recording are unaffected.
- A killed RTMP listener is automatically reconnected and continues streaming;
  a dead destination does not stop a healthy destination.
- On encoder exit, affected destinations are marked failed/reconnecting while
  recording is reported and isolated; encoder profiles are reference-counted
  by consumers and stopped when unused.

### Secret handling

Stream keys are never placed in logs, diagnostics, snapshots or unmasked UI:
- UI shows `Destination::masked_key()` (`••••last4` or all dots), not the key; the
  edit buffer opens empty and leaving it blank keeps the current key.
- All destination errors are passed through `Destination::redact`, which
  replaces the full key, full endpoint with key, and masks URL userinfo
  credentials; muxer/encoder stderr is passed through `redact_secret`.
- Diagnostics/status only contain destination name, platform/protocol, profile
  key and redacted error strings; stream keys are absent from `BroadcastSnapshot`.
- FIFO directories are 0700 and FIFOs 0600. Recording paths are validated as
  plain filenames when a fixed name is provided.

## Adaptive bitrate

`AdaptiveBitrateController` implements hysteresis with defaults: 2.5 s minimum
between down steps, 10 s stable window before up-probing, down ratio 0.8, up
ratio 1.1, queue-pressure threshold 0.55, feeder-lag threshold 250 ms, minimum
30% of initial bitrate / 400 kbps floor.

- Triggers: destination queue pressure/dropped tags (reported as **network
  congestion**) and encoder feeder lag (reported as **local encoder congestion**).
- On a decision, `restart_profile_for_bitrate` actually stops the old FFmpeg
  encoder, starts a new encoder with the new `-b:v/-maxrate/-bufsize` values,
  re-registers affected destination consumers from the new stream's bootstrap,
  updates metrics/reason/step counters, and increments restart counts.
- This is intentionally **reconnect-based** bitrate adaptation (a brief
  keyframe-bootstrap interruption), not seamless mid-stream bitrate switching.
  It changes bitrate only, not resolution/preset/encoder. Recording always uses a
  separate continuous `adaptive_bitrate=false` profile when streaming ABR is on.

## Recording

- Formats: MP4 (`-movflags +faststart`), MKV (`matroska`) and FLV. Default path
  is `<recording_dir>/recording-<timestamp>.<ext>`, or a validated optional
  plain `recording_filename`.
- Start creates the folder (expanding `~/`); folder creation/muxer spawn failures
  mark recording `Failed` with a redacted error and do not affect streaming.
- Stop unregisters the recording consumer, asks the muxer to finish gracefully
  (stdin EOF, bounded grace timeout), then verifies the finalized file with
  `ffprobe`: H.264 video stream, AAC audio stream and non-zero duration. Success
  sets `Finalized` + `finalized_valid=Some(true)` with final size/duration.
  A failed/invalid finalization reports `Failed` and exposes the error; the
  recording state is idempotent on repeated stop.
- Recording can start/stop independently while streaming, and stopping
  recording leaves streaming running. Starting recording while streaming with
  a compatible profile shares the existing encoder.

## Observability and UI

- `BroadcastSnapshot` is included in `BroadcastCore::diagnostics_snapshot()`
  and refreshed on controller revision changes; all data is measured from real
  FFmpeg processes/FLV parsing.
- Encoder metrics: requested/active encoder + fallback note, codecs,
  target/current/measured video/audio/total bitrate, encoded video/audio tags,
  keyframes, encoded fps, last/average/max encoding latency, feeder lag,
  duplicated/source-dropped frames, audio underruns, native errors, adaptive
  enabled/steps/last reason, restarts, consumers, active flag.
- Destination metrics: status, profile, current bitrate, actual bitrate,
  throughput, fps, duration, packets/bytes, reconnects/retry attempt/next retry,
  queue depth/capacity/pressure, dropped packets, error.
- Recording metrics: status, path, format/quality/profile, duration, size/bytes,
  write throughput, progress frames, ffprobe validity and error.
- Sync metrics: configured/measured A/V offset, drift, timestamp
  discontinuities, last video/audio timestamps, overwritten hub frames, audio
  underruns, max feeder lag, max encoding latency.
- Outputs screen exposes audio sample rate/channels, adaptive toggle, recording
  filename, destination enabled/TLS verification/overrides and shows real
  destination/recording runtime status in the Broadcast status column. Form
  controls are shadcn-inspired native GPUI primitives: inline inputs support
  left/right/Home/End, selection, copy/cut/paste and Enter/Escape commit/cancel;
  selects open inline option lists; switches toggle booleans; sliders support
  click-drag updates. Cards use borderless surface separation and repeated
  explanatory text is minimized across Broadcast, Outputs, Scene editor and
  Diagnostics.
- Diagnostics adds the “Encoding, streaming & recording” panel with the above
  real metrics and labels legacy mock session/transport telemetry explicitly.

## Tests and verification

All automated tests are in `broadcast-native` and run offline:

- **Phase 4 unit tests (12 core unit tests covering `broadcast_engine`):**
  FLV parser (including extended timestamp/truncated tail), progress parser,
  redaction, encoder profile keys/override separation/hardware fallback,
  ABR hysteresis/down/local-vs-network/up/bounds, retry backoff bounds,
  fan-out slow-consumer isolation (healthy consumer continues, backpressure
  event emitted), real encoder restart bitrate/argument verification, auth
  classifier, recording profile separation/High quality.
- **Phase 4 integration tests (`tests/phase4_tests.rs`, 9 tests):**
  1. real MP4 recording finalized and verified H.264/AAC by ffprobe/ffmpeg
  2. real encoder capability detection (libx264 + aac)
  3. local RTMP streaming + independent recording with shared encoder; stopping
     recording keeps streaming alive; FLV/MP4 validated
  4. local RTMPS through a self-signed TLS test proxy (`tls_verify=false` test
     only); FLV H.264/AAC validated
  5. destination isolation, killed-listener automatic reconnect, duplicate start
     rejection, repeated stop idempotence
  6. recording storage failure (unwritable path) graceful failure, unavailable
     NVENC fallback diagnostic to libx264, duplicate recording rejection
  7. `BroadcastCore` Programme compositor + Phase 3 audio mixer feed a real MP4
     recording through `ProgrammeInputHub`/audio sink and ffprobe validates it
  8. distinct per-destination profiles create two separate encoders and both
     local RTMP outputs validate
  9. MKV and FLV recording containers finalize and validate with H.264/AAC
- **Phase 1–3 preservation:** 55 core unit tests, 19 Phase 1 integration, 13
  Phase 2 integration and 8 Phase 3 integration tests all pass; 1 app render
  worker unit test passes (105 tests total at time of writing).
- `cargo build --offline -p broadcast-native`, `broadcast-native --check` and
  `broadcast-native --help` pass.
- **Manual GUI QA under Xvfb:** started real recording from the operator window,
  observed live encoder/recording metrics and diagnostics, stopped recording and
  verified the generated 1920×1080 MP4 with ffprobe (H.264/AAC, 120.7 s, 5.95 MB,
  full ffmpeg decode) and file finalization; no panic in the GUI log.

### Measured release performance (this Linux x86_64 VM, debug FFmpeg test harness)

Measured with the release core test harness feeding real Programme frames/audio
over the real FIFOs (single run; includes FFmpeg child CPU in `/usr/bin/time`):

- **720p30 H.264/AAC + MP4 recording**, target 3000 kbps video / 128 kbps audio,
  static gradient test frame: 244 frames in 8.0 s = **29.71 fps** encoded,
  measured 1022 kbps video + 134 kbps audio (content-dependent low bitrate),
  average encoding latency **391 ms** (includes startup FIFO/encoder latency),
  max 915 ms; recording finalization produced 8.15 s, 1.19 MB, valid H.264/AAC
  MP4; whole test process **110% CPU**, 18.5 s wall including 8 s feed and
  startup/finalization.
- **720p30 local RTMP streaming**, target 3000 kbps/128 kbps: 318 frames in
  8.0 s = **29.51 fps**, measured total **1003 kbps**, destination actual
  bitrate 1039 kbps, 312 progress frames, 0 queue pressure/drops; received FLV
  probed at 10.6 s, 1.02 Mbps, H.264/AAC; test process **116% CPU**, 21.1 s wall
  including startup/listener.
- **Hardware/endpoint validation:** local RTMP listener and local TLS RTMPS proxy
  both produced valid H.264/AAC FLV; libx264/AAC capabilities detected; NVENC/
  VAAPI/QSV probes fail on this GPU-less VM and fall back to libx264 with an
  explicit diagnostic. No real YouTube/Facebook/Twitch credentials or external
  network validation was available, so those endpoints are not claimed as tested.

## Known limitations and Phase 5 deferrals

- External RTMP/RTMPS providers (YouTube/Facebook/Twitch) are not tested against
  live credentials/network in this environment; local RTMP and RTMPS endpoints
  are validated. SRT is intentionally rejected/not implemented until Phase 5.
- NVENC/VAAPI/QSV have command builders and probes but no matching hardware was
  present to verify real hardware encoding; libx264 fallback is verified.
- Adaptive bitrate is reconnect-based encoder-profile restart (brief interruption)
  and only adjusts bitrate; no seamless mid-stream ABR, resolution ladder, or
  rollback on repeated failure beyond hysteresis.
- No automatic destination failover/failback, cloud credentials/keychain
  encryption, RTMPS custom CA/pinning UI, or bandwidth probing beyond queue/lag
  signals. Stream keys are held in memory/config as in prior phases and redacted
  from logs/diagnostics/UI output.
- Recording validation checks H.264/AAC/non-zero duration via ffprobe; it does
  not transcode, recover a corrupt container, or handle storage disconnect with
  chunked recovery. MKV/FLV are copy-muxed from the same FLV stream.
- Process-group/FIFO supervision targets Unix/Linux; non-Unix FIFOs return
  explicit errors. Legacy mock transport/session/telemetry remains for Phase 1
  compatibility and is labelled mock.
- Phase 5 deferrals: LAN/stage/LED network delivery, browser clients, OBS
  integration, NDI receive/audio, remote broadcast control, cross-platform
  media backends, GPU compositor/hardware decode, and packaging/installers.
