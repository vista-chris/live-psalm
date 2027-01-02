# broadcast-native — Live Psalms native studio (GPUI + Rust)

> **Native migration status (2026-12-31): Phases 0–7 complete for the host-verified Linux/native scope.** Production readiness includes dependency/placeholder cleanup, offline-safe update checks, compositor soak gates, documentation and packaging updates; external hardware/platform/public-internet validation boundaries are listed in `docs/PHASE7_PRODUCTION_READINESS.md`.
> The workspace consolidates the GPUI broadcast/media foundation with the
> ported Phase 3.5 content/storage/config/domain crates. The default GPUI view is
> the restored five-region Live Psalms shell (header, six-tab library,
> Preview/Programme/Broadcast centre, Service panel, production bar) with live
> typed `app-core`/SQLite/TOML integration, dark/light themes and bundled Inter.
> Phase 3 adds native worship management and the original-style Bible tab:
> reference/keyword search, version picker with all 14 Electron manifest
> translations preinstalled offline (12 English + 2 Swahili, NKJV active by
> default) and licence-aware export status, import (JSON/XML),
> primary/parallel/whole-chapter flows,
> inline book/chapter/verse browser, Make presentation, songs/themes/ticker/
> services/Slide Settings/presentation transfer.
> Phase 4 completes the expanded presentation editor (shapes/effects/layouts/
> PNG/PDF/JSON export), the unified Studio/Scene Programme coordinator, native
> Audience/Stage/LED/Multiview output windows and the broadcast UI/settings
> parity correction: the Electron-style Outputs dropdown, Broadcast & Streaming
> Setup dialog, seven-section Settings dialog (including Input & Output audio/
> monitor/encoder settings), Scenes drawer, production footer confirmation and
> telemetry. See
> `docs/PHASE0_REPOSITORY_AUDIT.md`, `docs/PHASE0_FEATURE_PARITY_MATRIX.md`,
> `docs/PHASE1_GPUI_FOUNDATION.md`,
> `docs/PHASE2_PERSISTENCE_AND_LEGACY_IMPORT.md`,
> `docs/PHASE3_WORSHIP_MANAGEMENT.md` and
> `docs/PHASE4_EDITORS_AND_PROGRAMME.md` (broadcast parity evidence in
> `docs/phase4-broadcast-evidence/`).
> Phase 5 is complete for the documented Linux/native scope (network server,
> displays, remote operator API, discovery, capture sources and optional NDI
> receive). Phase 6 is complete for the host-verified scope: persistent network
> and NDI settings, owner-only credential vault with rotation and redacted
> audit, explicit external-media capability states, Studio/Scene Stage parity,
> and native output-window display selection/fullscreen/multiview metadata.
> See `docs/PHASE6_NETWORK_EXTERNAL_MEDIA.md` and
> `docs/PHASE7_PRODUCTION_READINESS.md`; Phase 7 implements production cleanup,
> the local update-manifest check, compositor soak/performance and dependency
> gates, and packaging updates. External deployment/hardware boundaries
> (WebRTC/TURN, in-app TLS, MFA/keyring, physical NDI/Windows/Wayland
> validation) remain documented and unclaimed.

A native Rust + GPUI migration of the Live Psalms application. The workspace
is fully self-contained inside `broadcast-native/`; the existing Electron,
React and C applications are untouched.

`broadcast-core` (no GPUI dependency) owns:

- the Phase 1/2 scene engine, library, activation graph, Preview/Programme
  routing, transitions, authoritative CPU software compositor and bounded
  Programme video frame output;
- the Phase 3 native media engine: ALSA audio capture/monitoring, real
  Programme audio mixing/metering, V4L2 camera capture, local ffmpeg media-file
  playback/audio extraction, shared source lifecycle, and a monotonic media
  clock;
- the Phase 4 native broadcast engine: supervised FFmpeg H.264/AAC encoding,
  shared-profile FLV fan-out with bounded per-consumer queues, independent
  RTMP/RTMPS muxers, retry/reconnect and auth-failure isolation, adaptive
  bitrate profile restarts, secret redaction, and verified local MP4/MKV/FLV
  recording;
- the Phase 5 network distribution and integration subsystem: authenticated
  audience/stage/LED displays (MJPEG/SSE), scoped expiring tokens, mDNS
  discovery, versioned remote operator protocol v5, real X11 display/window
  capture, real headless-Chrome Browser sources and optional NDI 6 video/audio
  reception. OBS integration is explicitly excluded.

The GPUI app in `app/` is a thin operator interface over that core plus a
background render worker that keeps compositor work off the UI thread. Capture,
decoding, mixing, encoding, muxing and monitoring all run on their own threads
or supervised processes, independent of GPUI.

See [`docs/PHASE5_NETWORK_NDI.md`](docs/PHASE5_NETWORK_NDI.md) for the Phase 5
network/display/NDI/capture architecture, security, remote protocol, deployment
and tests; [`docs/PHASE4_BROADCAST_ENGINE.md`](docs/PHASE4_BROADCAST_ENGINE.md)
for Phase 4; and [`docs/PHASE3_MEDIA_ENGINE.md`](docs/PHASE3_MEDIA_ENGINE.md)
for Phase 3. A sample TLS reverse-proxy config is in
`deploy/Caddyfile.example`.

## Quick start

Run from `broadcast-native/`:

```bash
# Build everything (core + GPUI app)
PATH="$HOME/.cargo/bin:$PATH" cargo build --offline -p broadcast-native

# Headless end-to-end core smoke sequence — no display, GPU or window needed
PATH="$HOME/.cargo/bin:$PATH" cargo run --offline -p broadcast-native -- --check

# Launch the operator window (Linux: display + software Vulkan/GL or GPU,
# libasound.so.2 for audio, /dev/video* for cameras, ffmpeg/ffprobe for media)
PATH="$HOME/.cargo/bin:$PATH" cargo run --offline -p broadcast-native

# Full workspace tests (broadcast core, ported crates, app commands,
# persistence/config/legacy import, worship/Bible workflows, app shell/render
# worker, network/capture/NDI integration and Phase 4/5/6 suites)
PATH="$HOME/.cargo/bin:$PATH" cargo test --offline --workspace

# Phase 5 integration tests
PATH="$HOME/.cargo/bin:$PATH" cargo test --offline -p broadcast-core --test phase5_tests
PATH="$HOME/.cargo/bin:$PATH" cargo test --offline -p broadcast-core --test phase5_capture_tests
PATH="$HOME/.cargo/bin:$PATH" cargo test --offline -p broadcast-core --test phase5_ndi_tests
```

### Installer packages (Linux x86_64)

Release packaging scripts live in `packaging/` and write artifacts to `dist/`:

```bash
# Build the optimized operator binary first
PATH="$HOME/.cargo/bin:$PATH" cargo build --offline --release -p broadcast-native

# Build the .deb, self-extracting .run installer and portable .tar.gz
./packaging/build_installers.sh

# Per-user test install (no root, installs under ~/.local)
./dist/broadcast-native-0.1.0-linux-x86_64-installer.run --prefix /tmp/bn-prefix --yes

# System install from the Debian package (requires dependencies; apt resolves them)
sudo apt install ./dist/broadcast-native_0.1.0_amd64.deb

# System install from the self-extracting installer
sudo ./dist/broadcast-native-0.1.0-linux-x86_64-installer.run --system --yes
```

The `.run` installer supports `--prefix DIR`, `--system`, `--uninstall` and
`--help`; it installs the binary, desktop entry, icon and docs. After a
per-user install launch with `~/.local/bin/broadcast-native` or the desktop
menu entry "Live Psalm Broadcast". The `.deb` installs `/usr/bin/broadcast-native`
with desktop metadata and documentation and declares runtime dependencies
(FFmpeg, ALSA, X11/xkbcommon, Fontconfig, GL/EGL/Vulkan).

### Toolchain and runtime notes

- **Rust 1.100.1** (edition 2024) is required; use `~/.cargo/bin/cargo`.
- `.cargo/config.toml` sets `RUST_FONTCONFIG_DLOPEN=1` for GPUI fontconfig
  loading. `libfontconfig.so.1` must exist at runtime.
- `app/build.rs` adds a link shim for versioned runtime libraries when `-dev`
  symlinks are absent.
- Linux uses `libasound.so.2` dynamically via `dlopen`, direct V4L2
  ioctls/mmap, and system `ffmpeg`/`ffprobe` subprocesses. If a
  library/tool/device/encoder is absent the UI/diagnostics reports an explicit
  error — no fake capture device or fake codec is inserted.
- Build/tested on **Linux x86_64** with FFmpeg 8.0.1 (`libx264`, native `aac`,
  RTMP/RTMPS). Non-Linux media/process code returns explicit “not implemented”
  errors where applicable.

## Workspace layout

```
broadcast-native/
├── Cargo.toml / Cargo.lock
├── docs/PHASE0_REPOSITORY_AUDIT.md   # migration audit + plan
├── docs/PHASE0_FEATURE_PARITY_MATRIX.md
├── docs/PHASE1_GPUI_FOUNDATION.md    # Phase 1 shell + verification
├── docs/PHASE2_PERSISTENCE_AND_LEGACY_IMPORT.md # schema v3/config v3/importer
├── docs/PHASE3_MEDIA_ENGINE.md
├── docs/PHASE4_BROADCAST_ENGINE.md   # preserved broadcast-engine architecture + validation
├── docs/PHASE4_EDITORS_AND_PROGRAMME.md # migration Phase 4 editor/programme/broadcast parity
├── docs/PHASE5_NETWORK_NDI.md        # Phase 5 architecture, security, tests
├── deploy/Caddyfile.example          # TLS reverse-proxy deployment example
├── crates/                           # ported Phase 3.5 domain/storage/config/commands/ui-models
│   ├── app-{commands,config,core,events,logging,state}/
│   ├── content/                      # presentations/songs/Bible/services/Slide Settings/projects
│   ├── legacy-import/                # read-only Electron data importer + LevelDB reader
│   ├── platform/                     # Linux/Windows directories/displays/lifecycle + link shim
│   ├── render/                       # native tiny-skia/ab_glyph renderer + bundled Inter
│   ├── storage/                      # SQLite schema v2 + migrations/backups/content docs
│   └── ui-models/                    # read-only event reducer
├── src/                              # broadcast-core (GPUI-independent)
│   ├── lib.rs
│   ├── scene/{model,animation,presets}.rs
│   ├── library.rs                    # scene library + Preview/Programme ids
│   ├── activation.rs                 # per-surface activation graph, nested traversal
│   ├── transition.rs                 # timed transition controller
│   ├── compositor.rs                 # backend trait, CompositionPlan, media store hook
│   ├── render/{mod,software,transition,color}.rs
│   │                                 # CPU software compositor + live media layer drawing
│   ├── frame_output.rs               # OutputFrame, frame pixels, bounded drop-oldest queue
│   ├── audio.rs                      # validated audio config/channel graph
│   ├── media/
│   │   ├── engine.rs / clock.rs / mixer.rs / video.rs / mock.rs
│   │   └── native/{mod,alsa,v4l2,ffmpeg}.rs
│   ├── broadcast_engine/             # Phase 4
│   │   ├── mod.rs                    # controller thread, lifecycle, retries, ABR, snapshots
│   │   ├── encoder.rs                # capability probes, FIFOs, FLV fanout, audio distributor
│   │   ├── supervisor.rs             # process-group supervision, muxer threads, redaction
│   │   ├── flv.rs                    # FLV header/tag parser
│   │   ├── hub.rs                    # Programme video hub + Programme audio sink
│   │   └── model.rs                  # profiles, metrics, snapshots, retry/ABR controller
│   ├── network/{mod,auth,server,discovery}.rs  # Phase 5 authenticated display/operator server
│   ├── config.rs / output.rs / transport.rs / mock.rs
│   ├── diagnostics.rs                # log + telemetry + DiagnosticsSnapshot
│   └── broadcast.rs                  # BroadcastCore orchestration + Phase 3/4 APIs
├── tests/
│   ├── core_tests.rs                 # 19 Phase 1 integration tests
│   ├── phase2_tests.rs               # 13 Phase 2 integration tests
│   ├── phase3_tests.rs               # 8 Phase 3 integration tests
│   ├── phase4_tests.rs               # 9 Phase 4 integration tests
│   ├── phase5_tests.rs               # 3 Phase 5 network/auth/display tests
│   ├── phase5_capture_tests.rs       # real X11 display/window + Chrome browser capture
│   └── phase5_ndi_tests.rs           # real NDI 6 video/audio reception (runtime optional)
└── app/                              # GPUI operator app (binary `broadcast-native`)
    ├── Cargo.toml / build.rs
    └── src/
        ├── main.rs                   # window launch, --check, --help
        ├── app.rs                    # state/actions, media/broadcast controls, editor, typed bridge
        ├── services.rs               # CoreHost/event/snapshot bridge to app-core + SQLite/TOML
        ├── render_worker.rs          # background render mirror + frame/live hand-off
        ├── headless.rs               # broadcast + typed-core persistence smoke sequence
        └── ui/{shell,broadcast,editor,diagnostics,outputs,network,forms,components,widgets,theme}.rs
```

## Phase 4 native broadcast engine

### Inputs and ownership

- The Phase 2 compositor stays the single authoritative Programme video
  producer. `BroadcastCore::publish_programme_frame` shares the composed RGBA
  pixel `Arc` with `ProgrammeInputHub` and the existing bounded Programme queue.
- The Phase 3 mixer stays the single authoritative Programme audio/mixer. Its
  post-limiter/post-delay 48 kHz stereo f32 output is written to a bounded
  `ProgrammeAudioSink` ring only while broadcast profiles are active; a
  background `AudioDistributor` fans it into per-profile rings.
- No second Programme compositor/mixer exists. Output settings are locked while
  streaming or recording is active.

### Encoding and muxing

- One supervised system-FFmpeg encoder process per distinct `EncoderProfile`
  (`width, height, fps, video/audio bitrate, audio sample rate/channels,
  keyframe interval, encoder, preset, adaptive bitrate`). Destinations with
  identical effective profiles share an encoder; per-destination overrides
  create a separate profile/encoder.
- Raw RGBA video and f32le Programme audio flow through supervised named FIFOs
  (0700 directory, 0600 FIFOs) into FFmpeg; it emits FLV tags, parsed in Rust
  and fanned out to bounded per-destination/recording queues.
- Video codec: H.264 (libx264 preferred/fallback; NVENC/QSV/VAAPI probes exist).
  Audio codec: AAC. Command parameters include `-tune zerolatency`, main profile
  yuv420p, exact GOP/keyframe interval, CBR target/maxrate/bufsize, configured
  AAC bitrate/rate/channels, `-flvflags no_duration_filesize`.
- Each destination and recording runs its own independent `ffmpeg -c copy`
  muxer consuming the FLV tag stream from stdin. A slow/failed consumer is
  isolated (bounded queue overflow drops only that consumer, emits a
  backpressure event, and healthy consumers continue). All children run in
  process groups with exit reaping and SIGTERM→SIGKILL bounds.

### Streaming, reconnection and adaptive bitrate

- RTMP and RTMPS are implemented and supervised per destination; RTMPS verifies
  TLS by default (`tls_verify=false` is labelled test-only for self-signed local
  endpoints). SRT is rejected with an explicit Phase 5 message.
- Destination statuses and real metrics come from FFmpeg progress output and
  bytes written: connecting/connected/streaming/reconnecting/failed, bitrate,
  throughput, fps, duration, packets/bytes, queue pressure/drops, reconnects,
  retry attempt/next retry, and redacted errors.
- Failed destinations retry with exponential backoff + deterministic jitter;
  auth failures (401/403/unauthorized/access denied/invalid key) are
  non-retryable. Retry attempts reset after sustained healthy streaming. A dead
  destination never stops a healthy one.
- Adaptive bitrate (`OutputSettings.adaptive_bitrate`, default on) uses a
  hysteresis controller triggered by destination queue pressure/drop (network
  congestion) or encoder feeder lag (local congestion), with 2.5 s down hold,
  10 s up hold, 0.8 down / 1.1 up ratios and a floor of 30%/400 kbps. A step
  actually restarts the streaming encoder at the new bitrate arguments and
  reconnects affected destinations; recording uses a separate continuous
  `adaptive_bitrate=false` profile. This is reconnect-based adaptation, not
  seamless mid-stream bitrate switching, and changes bitrate only.

### Recording

- Real supervised FFmpeg `-c copy` recording muxers for MP4 (`+faststart`), MKV
  and FLV. Default filename is `recording-<unix_seconds>.<ext>`, or a validated
  plain `recording_filename`. Folder creation/storage errors fail gracefully
  without affecting streaming.
- Recording is independent of streaming: stopping recording leaves streaming
  running; with a compatible profile recording shares the streaming encoder.
  Match-stream quality uses the stream profile; High quality doubles video
  bitrate and uses the medium preset.
- Stop closes stdin and waits for container finalization, then verifies with
  `ffprobe` that the file has H.264 + AAC and non-zero duration. Status, path,
  duration, size, throughput, progress frames, validity and redacted errors are
  exposed in snapshots/UI/diagnostics.

### Secret redaction and UI

- Stream keys are never shown unmasked or logged. UI uses `masked_key()`
  (`••••last4` or dots); errors pass through `Destination::redact` and
  `redact_secret`, removing the key, full endpoint and URL userinfo credentials.
  `BroadcastSnapshot` contains no stream key and no raw endpoint key.
- **Broadcast tab:** real Streaming/Recording session controls and status,
  encoder/profile metrics, destination statuses, recording file/duration/size/
  finalization, FFmpeg capabilities/encoder backend and errors. Transition,
  audio source/device, gain, delay, monitor volume and channel gain use form
  selects, switches and sliders instead of chips; scene actions live behind a
  compact per-row menu.
- **Outputs tab:** shadcn-style form controls (inline text inputs with cursor
  movement/selection/copy-cut-paste, selects, switches, sliders) for stream and
  recording settings including audio sample rate/channels, adaptive bitrate,
  recording filename, destination enabled flag, TLS verification,
  per-destination resolution/fps/bitrate/adaptive overrides and real destination
  status rows; settings are locked while broadcasting. Cards are borderless
  surfaces and repeated explanatory copy has been removed.
- **Scene editor:** toolbar scene picker/name input, inline dimension inputs,
  shadcn-style inputs/selects/switches/sliders in the inspector, and a compact
  Add layer select; stray implementation notes were removed from sections.
- **Diagnostics tab:** real “Encoding, streaming & recording” panel with
  capabilities/fallback, encoder bitrates/frames/fps/keyframes/latency/feeder
  lag/queue pressure/audio underruns/adaptive steps/reasons/restarts, destination
  status/metrics/queues/reconnects/errors, recording status/path/size/throughput/
  ffprobe validity, and sync offset/drift/discontinuities. Legacy mock
  session/transport/telemetry remains explicitly labelled mock.

## Phase 5 network distribution, NDI and capture sources

### Network server and display outputs

- Native Tokio TCP HTTP/1.1 server independent of GPUI; configurable bind
  address, port, LED dimensions, max clients, rate limit, discovery and
  optional public HTTPS base URL/TLS-proxy flag. Start/stop uses a dedicated
  runtime thread; address-in-use errors are synchronous and explicit.
- Display pages: `/display/audience` (full-screen Programme MJPEG),
  `/display/stage` (distinct dark stage confidence layout using SSE state:
  current/next text, notes, countdown, cue message and clock) and
  `/display/led` (Programme MJPEG letterboxed to configured dimensions).
  Display tokens travel in the URL **fragment** (`#token=...`) and are sent by
  page JavaScript only as `Authorization: Bearer`, never in request URLs;
  pages auto-reconnect with backoff and click-to-fullscreen.
- Programme distribution: `BroadcastCore::publish_programme_frame` publishes
  the authoritative Programme pixels to `NetworkServer`; persistent FFmpeg MJPEG
  encoder workers produce one shared audience JPEG and one LED scale/pad JPEG
  variant (no per-client encode), fed to all compatible clients. MJPEG consumers
  use latest-frame-wins with per-client metrics and
  skipped-frame accounting; stalled clients time out and are removed without
  blocking the compositor, encoder or healthy clients. SSE state uses a
  coalesced watch channel with keepalive and write timeout.
- Network metadata: server status/listening address/uptime/bytes/frames/drops/
  encoded count; clients with id, scoped type, remote address, transport,
  status, last activity, frames sent/dropped, bytes, delivery latency, smoothed
  fps and queue pressure; client list + Disconnect action in UI.

### Security, discovery and remote operator

- `network/auth.rs`: 256-bit OS-random bearer tokens, constant-time validation,
  expiry and individual revocation; scoped roles Audience/Stage/LED (read-only,
  own endpoints only) and Operator (status, remote commands, all displays).
  Token metadata is shown in the UI with generate/revoke and reveal/copy links;
  token values never enter diagnostics or logs. Per-IP rate limiting and client
  connection limits are enforced.
- `network/discovery.rs`: optional mDNS/DNS-SD advertisement of
  `_livepsalm._tcp.local` (TXT protocol/version only, no credentials) with
  bind/interface failure reporting; manual IP/port connection always works.
- Versioned remote protocol `livepsalm.network.v5` (`/api/v5/status`,
  `/api/v5/commands`) with operator-only JSON commands: `take_live`,
  `select_preview`, streaming/recording start/stop, `stage_message`,
  `speaker_notes`, `countdown`, `refresh_devices`; commands execute on the core
  thread respecting existing Preview/Programme and broadcast session behaviour.
- Internet delivery: server binds loopback/private interface behind a TLS
  reverse proxy (`deploy/Caddyfile.example` for Caddy) with public URL/TLS proxy
  configuration; NAT/relay/hosting is external deployment infrastructure and
  documented, not faked. WebRTC/TURN/relay remains future work. OBS integration
  is explicitly excluded.

### Browser source, display capture and window capture

- **Display capture:** Linux X11 display enumeration via `xwininfo` and real
  raw-RGBA capture through `ffmpeg x11grab` into the shared `MediaFrameStore`;
  compositor draws real frames in Capture layers and the editor has a display
  picker/status/refresh.
- **Window capture:** X11 window enumeration with title/geometry, `xwininfo`
  geometry lookup for the selected window and region x11grab capture; disconnect
  and source errors surface via the media engine retry/diagnostics path.
- **Browser source:** persistent headless Google Chrome/Chromium controlled via
  Chrome DevTools Protocol over a native RFC 6455 WebSocket client; navigates
  the URL at configured dimensions/frame rate, decodes JPEG screenshots to RGBA
  frames and publishes to the frame store. Uses installed Chrome/Chromium (or
  `LIVEPSALM_BROWSER_BIN`); missing browser produces an explicit error/placehold
  rather than fake capture. `ndi://` URLs route to NDI reception.
- The editor inspector exposes real source pickers/status for Display/Window,
  NDI source list in Network, URL/frame-rate/mirror/radius for Browser, and the
  compositor renders actual frames (placeholders only while waiting/error).

### NDI integration

- Optional dynamic NDI 6 runtime loading (`libndi.so.6`; env `NDI_RUNTIME_DIR`,
  common SDK paths, or Flatpak DistroAV runtime); no link-time SDK dependency.
  If absent, Network/Diagnostics explicitly label NDI unavailable.
- Real discovery (`NDIlib_find_*`), source selection via `ndi://<source name>`,
  receiver worker (`NDIlib_recv_capture_v3`) delivering video (RGBA/RGBX/BGRA/BGRX
  and UYVY conversion) to the shared frame store and audio (FLTP planar →
  48 kHz stereo f32, linear resample) to the existing Programme mixer via
  `AudioChannelSource::Ndi`. Connection errors retry through the media engine
  backoff and release the receiver on stop/release. Only receive is implemented.

### UI and diagnostics

- New **Network** tab: server settings/start/stop/status/errors/discovery,
  credential generation/revocation/reveal-copy links, connected clients and
  Disconnect, NDI runtime/sources and Add as layer.
- Diagnostics **Network distribution & NDI** panel with real server/client/
  stream/JPEG/NDI metrics and source status; legacy mock telemetry remains
  labelled. Phase 4/5 cards keep subtle hairline borders where needed (panel
  outlines/headers, inputs, secondary buttons, badges) while avoiding nested
  card borders; forms use shadcn-style inline inputs/selects/switches/sliders.

## Preserved Phase 2/3 capabilities

- **Scenes/compositor:** scene create/delete/rename/duplicate/reorder/load,
  isolated edits, canvas/backgrounds/visibility/lock/selection/order, geometry,
  transforms, opacity, crop, flip, blur, animations, typed elements; nested
  scene traversal depth 3 with cycle guards; independent Preview/Programme;
  Take transitions Cut/Fade/Dissolve/Wipe/Slide/Zoom 50–5000 ms; CPU software
  compositor with static plan/frame caches, shared pixel Arc on cache hits,
  LRU image/nested caches and nearest/linear blur; bounded drop-oldest
  Programme output queue consumed by Phase 4 hub; background render worker.
- **Audio:** real ALSA enumeration/selection, capture threads with format
  fallback and conversion to 48 kHz stereo f32, 10 ms mixer blocks with
  lock-free rings, per-channel gain/mute, modes (`Device`, `Program`, `Mix`,
  `Silent`), 0–5000 ms A/V delay, soft limiter, atomic meters, optional
  monitoring output with device retry, media-file audio extraction.
- **Video/media:** V4L2 camera enumerate/negotiate/capture (YUYV/YUYV/RGB24/
  BGR24/MJPEG), 4-buffer mmap, requested resolution/fps, live frames in
  Preview/Programme/editor, shared capture sessions per logical source key,
  disconnect/retry; local video/audio playback via ffmpeg with play/pause/stop/
  seek/loop/position/duration/ended, bounded frame store, audio extraction.
- **Timing:** `MediaClock` monotonic session timeline, audio offset, smoothed
  drift, strict monotonic audio mapping, discontinuity/recovery anchoring;
  Phase 4 sync diagnostics expose configured/measured offset, drift,
  discontinuities, last timestamps, overwritten hub frames and underruns.
- Detailed Phase 3 implementation/evaluation is in
  [`docs/PHASE3_MEDIA_ENGINE.md`](docs/PHASE3_MEDIA_ENGINE.md).

## Supported sources vs placeholders

**Fully implemented (real)**
- Scene engine/compositor, backgrounds/images/shapes/text/animations, six
  transitions, Preview/Programme and bounded Programme output
- ALSA microphone/line/system capture, Programme multi-source mixing, gain/mute/
  modes, A/V delay, soft limiter, real meters, confidence monitoring
- V4L2 cameras / video capture devices (enumerate/select/resolution/fps/capture)
- Local video/audio files via system ffmpeg (play/pause/stop/seek/loop, audio
  extraction to mixer)
- Native H.264/AAC encoding via supervised FFmpeg, shared-profile FLV fan-out,
  real local RTMP and RTMPS streaming, multi-destination profile/queue/process
  isolation, retry/reconnect, auth failure classification, adaptive bitrate
  profile restarts, MP4/MKV/FLV local recording with ffprobe validation, and
  stream-key redaction; real UI controls and diagnostics metrics
- X11 display capture and window capture via ffmpeg x11grab + xwininfo; native
  Browser source via persistent headless Chrome CDP; all integrated into media
  activation, shared frame store, compositor and editor UI
- Authenticated network server with audience/LED MJPEG, stage SSE layout,
  scoped expiring/revocable tokens, mDNS discovery, versioned operator API and
  client/diagnostic metrics
- Optional NDI 6 discovery + real video/audio reception when the runtime is
  installed, feeding the existing frame store/Programme mixer (validated on this
  host with NDI 6.4.0.2 and an in-process sender)

**Interface-only / partial / environment-dependent**
- NDI requires the optional external NDI 6 runtime (explicit unavailable state
  when absent); NDI send/output is not implemented. Real physical third-party
  NDI device validation is pending (in-process sender tested).
- Browser source requires installed Chrome/Chromium; capture is screenshot
  based CDP at configured fps with no browser audio; X11/Linux only (Wayland
  native capture not implemented).
- Stage output consumes scene text/operator notes/countdown/cue/caption state,
  not the full legacy slide/themes/bibleMeta/media workflow; rich presentation
  parity remains partial. Internet delivery requires external TLS reverse proxy/
  hosting/NAT/relay (documented Caddy example); WebRTC/TURN not implemented.
- Hardware encoders (NVENC/QSV/VAAPI) have real probes and command builders, but
  no matching hardware was present on this machine to validate real hardware
  encoding; unavailable probes fall back to libx264 with a diagnostic.
- Adaptive bitrate is reconnect-based bitrate-only profile restart, not seamless
  mid-stream adaptation or a resolution ladder.
- No real external YouTube/Facebook/Twitch credentials/network tests were
  available; local RTMP and local TLS RTMPS endpoints were validated instead.
- `--check` exercises the GPUI-independent core/legacy smoke sequence and does
  not open real audio/video hardware, start FFmpeg encoding or start the network
  server; Phase 4/5 real paths are covered by integration tests and GUI QA.

**Mock (explicitly labelled, not claimed as real)**
- Legacy session/transport state machine (`MockTransport`), simulated runtime
  telemetry, legacy `OutputManager` destination/recording state and
  `MockDeviceCatalog` placeholder categories remain for Phase 1 API/UI
  compatibility; UI/diagnostics label them legacy/mock/simulated and Phase 4/5
  controls/panels use real engine state.
- `MockPlatform` is deterministic test-only media hardware; `--check` uses it.
- OBS integration is explicitly excluded and not present in any form. SRT
  remains deferred and rejected at start.

## Backend choices and justification

- **Encoding/muxing/streaming/recording:** system FFmpeg 8.0.1 subprocesses
  (`libx264`, `aac`, RTMP/RTMPS). Verified installed offline; no missing native
  build headers; codec and network isolation; per-consumer `-c copy` muxers;
  FLV tags are parsed/fanned out in Rust with bounded queues. Alternatives
  (Rust codec bindings, GStreamer, in-process RTMP) would add unavailable build
  dependencies or weaken process isolation. Details/command lines are in
  [`docs/PHASE4_BROADCAST_ENGINE.md`](docs/PHASE4_BROADCAST_ENGINE.md).
- **Audio capture/playback:** direct `libasound.so.2` FFI via `dlopen` + custom
  lock-free `PcmRing`/converter + dedicated mixer thread.
- **Video capture:** direct Linux V4L2 UAPI (`ioctl`/`mmap`), no extra crate.
- **Media files:** system `ffprobe`/`ffmpeg` local workers, bounded streams.
- **Compositor:** Phase 2 CPU software renderer remains authoritative.

## Tests, validation and measured performance

`cargo test --offline --workspace` on Linux x86_64: **266 tests**, 0 failed
(38 result groups including ported crates, Phase 1 and Phase 2):
- **Phase 2:** SQLite schema v3 metadata/legacy-import journal, TOML config v3
  scene/broadcast/network/outputs preferences, read-only Electron importer
  (localStorage LevelDB/JSON, media/font vaults, `.worshipflow`, native project,
  redaction/unsupported/corrupt reporting, dry-run/resume/idempotency).
- **Ported Phase 3.5 crates:** content, storage, render, platform, config/commands/
  core/events/logging/state/ui-models suites pass (see Phase 1/2 reports).
- **Ported Phase 3.5 crates:** content 43 unit + 10 workflow integration tests,
  storage 12, render 10, platform 9, app-config 13, legacy-import 6, and
  app-commands/core/events/logging/state/ui-models suites pass.
- **Phase 1 GPUI shell verification:** restored five-region layout, dark/light
  theme persistence, typed content commands/events, SQLite persistence across
  restart, rendered song slides/Preview/Programme, graceful Ctrl+Q shutdown;
  details/screenshots evidence in `docs/PHASE1_GPUI_FOUNDATION.md`.
- **3 app tests:** render-worker hand-off, core bridge bootstrap/commands/theme
  persistence, and song Go-live -> service/Preview/Programme + restart test.
- **Existing native engine tests preserved (115 prior tests):**

- **60 core unit tests** — Phase 1/2/3 helpers, renderer/caches/source
  lifecycle, Phase 3 media clock/converter/mixer/rings/video/store/playback,
  **12 Phase 4 `broadcast_engine` unit tests**, plus Phase 5 network/auth/mDNS/
  server unit tests: FLV parser/progress/redaction,
  profile keys/override separation/hardware fallback, ABR hysteresis/down/local-
  vs-network/up/bounds, retry backoff bounds, fan-out slow-consumer isolation,
  real encoder-restart bitrate/argument verification, auth classifier and
  recording profile separation/High quality.
- **19 Phase 1 + 13 Phase 2 + 8 Phase 3 integration tests** — all preserved and
  passing unchanged.
- **9 Phase 4 integration tests** (`tests/phase4_tests.rs`):
  1. real MP4 recording finalized/validated H.264+AAC by ffprobe/ffmpeg decode
  2. real encoder capability detection (libx264 + aac)
  3. local RTMP streaming + independent shared-encoder recording; recording stop
     leaves stream alive; FLV/MP4 validated
  4. local RTMPS through self-signed TLS proxy (`tls_verify=false` test only)
  5. destination isolation + killed-listener automatic reconnect + duplicate
     start/repeated stop semantics
  6. unwritable recording path graceful failure + unavailable NVENC fallback
     diagnostic + duplicate recording rejection
  7. `BroadcastCore` Programme compositor + Phase 3 audio mixer feed real MP4
     recording through hub/sink; ffprobe validates
  8. distinct destination overrides create two separate encoders and both local
     RTMP outputs validate
  9. MKV and FLV recording containers finalize and validate H.264/AAC
- **5 Phase 5 integration tests across 3 test files**:
  - `phase5_tests.rs`: server lifecycle/port conflict/auth/revocation/operator
    command state update; audience+LED+stage outputs sharing Programme frames
    with slow-client isolation and cleanup; stalled client vs healthy display
    isolation.
  - `phase5_capture_tests.rs`: real Xvfb display and window capture (xwininfo/
    xmessage + x11grab) and real headless Chrome Browser source frames/pixels.
  - `phase5_ndi_tests.rs`: real NDI 6 discovery + video/audio reception from an
    in-process sender (skips cleanly only when runtime unavailable).
- **3 app tests** — render-worker hand-off plus Phase 1 typed-core/shell
  workflow persistence tests.
- `broadcast-native --check` passes headlessly (broadcast engine + typed core
  SQLite persistence smoke sequences); `--import-legacy` supports dry-run/report
  and real import; `--help` available.
- **Manual GUI QA under Xvfb:** started real recording from the operator window,
  observed live encoder/recording/diagnostic metrics, stopped recording, and
  verified the resulting 1920×1080 MP4 with ffprobe (H.264/AAC, 120.7 s,
  5.95 MB, full ffmpeg decode); no panic in the GUI log.
- **Hardware/endpoint validation:** real ALSA default capture/monitor and real
  USB V4L2 camera validated in Phase 3; Phase 4 local RTMP listener and local
  TLS RTMPS proxy both produced valid H.264/AAC FLV; NVENC/VAAPI/QSV absent on
  this VM (probes fail, libx264 fallback verified); no external provider
  credentials available.
- **Measured release performance (this Linux x86_64 VM, release core harness):**
  - 720p30 H.264/AAC + MP4 recording (target 3000+128 kbps): **29.71 fps**
    encoded over 8.0 s, 244 frames, measured 1022 kbps video + 134 kbps audio,
    average encoding latency **391 ms** (includes startup/FIFO latency), max
    915 ms; finalized 8.15 s / 1.19 MB valid MP4; whole test process 110% CPU,
    18.5 s wall including 8 s feed and startup/finalization.
  - 720p30 local RTMP streaming (target 3000+128 kbps): **29.51 fps**, 318
    frames in 8.0 s, measured 1003 kbps total, destination actual bitrate
    1039 kbps, 0 queue pressure/drops; received FLV 10.6 s / 1.02 Mbps,
    H.264/AAC; 116% CPU, 21.1 s wall.
  - Phase 3 release measurements remain: mixer 4 sources × 4 ch = ~51 µs/block
    (~196× real time); V4L2 720p MJPEG ~12.3 ms/frame (~30.5 fps); cached 1080p
    render ~0.004 ms; warm 1080p dissolve ~51 ms/frame; 1080p animated
    ~14 ms/frame. Software GUI rendering at default 1080p30 on this VM is
    CPU-contended (GUI QA observed ~17.7 fps encoder throughput / high latency),
    so use 720p or hardware acceleration for real-time 30 fps on this host.

- **Phase 5 validation (this Linux x86_64 host):**
  - Real local HTTP server tests: start/stop/restart, port conflict, 401/403/
    429-style role checks, token revoke/generate, remote `select_preview`
    command applied on `tick`, audience/LED JPEG decode dimensions, stage SSE
    notes/cue/countdown updates, client metrics and stalled-client cleanup.
  - Real Xvfb display/window capture: 640×480 display and 240×140 xmessage
    window frames captured through the native media engine (5 fps target).
  - Real headless Chrome 159 Browser source: 320×180 frames with expected data
    URL background RGB decoded from the shared frame store (~8 fps debug test).
  - Real NDI 6.4.0.2 runtime + in-process NDI sender: source discovered, 320×180
    video frames (~32 fps) and non-zero stereo Programme scene audio from FLTP
    NDI frames received and mixed.
  - Release network benchmark (1280×720 30 fps loopback, audience 720p + LED
    640×360 over 10.89 s): **30.30 audience fps**, 0.75 MB/s audience MJPEG,
    331 LED frames/0.27 MB/s, 334 encoded frames total, 148% CPU including
    software compositor and both FFmpeg MJPEG workers.
  - No public-internet/TLS-certificate host or external physical NDI device was
    available; TLS reverse-proxy deployment is documented (`deploy/Caddyfile.example`)
    and local HTTP paths were tested. MJPEG is bounded-latest-frame by design.

## Known limitations (Phase 4)

- External RTMP/RTMPS providers are not validated live (no credentials/network
  test); local RTMP and local RTMPS endpoints are validated. SRT is intentionally
  rejected/not implemented until Phase 5.
- NVENC/VAAPI/QSV probes/command builders exist but no matching hardware was
  available; libx264 software encoding is the verified path.
- Adaptive bitrate is reconnect-based profile restart (brief keyframe/bootstrap
  interruption), bitrate-only, with hysteresis; no seamless ABR, resolution
  ladder, or repeated-failure rollback. Recording never shares adaptive profiles.
- No destination failover/failback, cloud credential/keychain encryption, custom
  RTMPS CA/pinning UI, or content-aware bandwidth probing. Stream keys remain in
  memory/config as before but are masked/redacted from UI, errors and logs.
- Recording finalization verifies H.264/AAC/non-zero duration via ffprobe; no
  transcode, corrupt-container recovery, or storage-disconnect chunk recovery.
  MKV/FLV are copy-muxed from the same FLV encoder stream.
- Linux/Unix-only process-group/FIFO supervision; non-Unix returns explicit
  errors. Platform audio/video backends remain Linux-only as in Phase 3.
- One initial MJPEG camera frame can be corrupt/recovered as documented in
  Phase 3; audio engine internal format is 48 kHz stereo with linear conversion;
  media-file seeking restarts segments; browser/NDI/display/presentation remain
  placeholders; no GPU compositor.
- Debug builds are slower than release; GUI default 1080p30 software rendering
  can exceed real-time on low-CPU/software-GPU hosts (see performance note).
- Legacy mock transport/session/telemetry remains for Phase 1 compatibility and
  is explicitly labelled legacy/mock in UI/diagnostics.

## Phase 5 known limitations and Phase 6 deferrals

Phase 5 limitations:

- NDI requires the external optional NDI 6 runtime; validate physical NDI
  devices in deployment (in-process sender validated here). NDI send is not
  implemented. Browser source requires Chrome/Chromium and is screenshot/CDP
  based without browser audio; capture is X11/Linux only (XWayland works).
- Stage output preserves the distinct stage layout and current/next/notes/
  countdown/cue/clock data, but full legacy slide/themes/bibleMeta/media and
  countdown auto-action presentation parity is partial.
- Internet delivery works through a TLS-terminating reverse proxy/tunnel with
  bearer tokens; the server itself is HTTP and does not provide public NAT/TURN
  or WebRTC media. Public-internet deployment was not live-tested here.
- MJPEG has higher bandwidth than H.264; no WebRTC/WebSocket media path yet.
  Discovery is a minimal mDNS responder (no advanced conflict resolution);
  tokens live for process lifetime (rotate on restart).
- OBS integration is explicitly excluded and absent.

Deferred to Phase 6/future:

1. WebRTC/TURN/congestion-controlled media and optional in-app TLS; richer
   public deployment automation; multi-output native display windows.
2. Full stage/presentation workflow parity (rich slide metadata/themes/notes/
   media/countdown actions) and stage view modes.
3. NDI send/output, physical-device/hardware matrix validation, per-channel NDI
   audio routing UI; native Wayland/portal display capture and browser audio.
4. Persistent credential vault/rotation/MFA/audit, cross-platform media
   backends, GPU compositor/hardware decode, packaging/installers/CI hardware
   validation. OBS remains excluded by scope.

## Legacy reference

The Electron application's architecture, scene model, broadcast compositor,
streaming/session state and design system were used as the behavioural
reference (`docs/ARCHITECTURE.md`, `docs/scene-architecture.md`,
`docs/NATIVE_ENGINE.md`, `docs/design-system.md`, `src/scene/*`,
`src/services/audio*.ts`, `src/services/mediaClock.ts`,
`src/services/audioClockDrift.ts`, `src/services/broadcast*.ts`,
`electron/encoder-config.cjs`). Legacy files are unmodified; no legacy runtime
code is imported by `broadcast-native`.


## Phase 7 — production readiness

Phase 7 is complete for the host-verifiable scope; see
`docs/PHASE7_PRODUCTION_READINESS.md` for the parity sign-off, update mechanism,
soak/dependency gates and explicit external-runtime validation boundaries.
`--check-update [manifest]` performs the offline-safe update manifest check.
The Diagnostics screen now displays only native discovered devices/engines, and
the installer payload ships Phase 6/7 docs plus `update-manifest.example.json`.
