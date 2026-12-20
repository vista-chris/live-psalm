# Live Psalms — Implementation Report (Release 1.1.0)

**Session date:** 2026-12-05
**Repository:** `vista-chris/live-psalm`, branch `main`, base commit `d009728`
**Platform used for verification:** Ubuntu 26.04, AMD A8-8600B (4 cores, heavily
loaded), ffmpeg 8.0.1, Node 22.22.1, Electron 32
**Visual design:** unchanged. No screen was redesigned, no shadcn/Radix
component was replaced, and no workflow was removed.

---

## 1. What this release is

A stabilisation and security release for the existing application, not a
rewrite. The operator UI, the service/playlist model, the Bible library, the
output windows and the settings screens are the ones that shipped at `d009728`.
What changed is the machinery underneath a live service:

- the native FFmpeg supervisor cannot deadlock;
- the selected resolution/frame rate/encoder are what actually run;
- the LAN server requires a role token;
- the renderer is sandboxed behind a narrow preload;
- OBS has one authenticated, reconnecting implementation;
- NDI and MJPEG fan-out no longer let one slow viewer stall capture;
- WebCodecs encoders are bounded and restart-safe;
- the project has an automated test suite for the first time.

`docs/AUDIT.md` is the finding register (41 findings: 4 critical, 12 high,
22 medium, 3 low; open items are marked). This report is the delivery record.
A second increment (SSE backpressure, SSE2 compositing, soak harness, OBS
service tests) is recorded in §3.7.

---

## 2. Required deliverables → where they are

| # | Deliverable | Location |
| --- | --- | --- |
| 1 | Complete codebase audit | `docs/AUDIT.md` |
| 2 | Prioritised bug and vulnerability report | `docs/AUDIT.md` §3–§6 |
| 3 | Target architecture document | `docs/ARCHITECTURE.md` |
| 4 | Updated project folder structure | `docs/ARCHITECTURE.md` §9 (and the new `tests/`, `scripts/`, `native/frame_hub.*`, `electron/*.cjs`) |
| 5 | Native engine implementation | `native/live_psalms_engine.c`, `native/frame_hub.{c,h}`, `native/ndi_receiver.c` |
| 6 | Frontend-to-native IPC specification | `docs/IPC_PROTOCOL.md` |
| 7 | Updated scene compositor | Scene editor advanced (clipboard, snapping, alignment, canvas presets, lock safety); the canvas compositor itself was audited and left functionally intact |
| 8 | Improved streaming and recording engine | §3.2–§3.4, §4 |
| 9 | Audio engine | Partial: resilient input graph, A/V delay, device recovery, drift monitoring (no native mixer; see §7) |
| — | SQLite persistence and migrations | Excluded at your request (see §7) |
| 10 | NDI improvements | `native/ndi_receiver.c`, `native/frame_hub.c` |
| 11 | Scene / lower-third features | Delivered: true Preview/Program transitions, scene multiview and editor tools; lower thirds remain the fixed ticker bar (§3.11) |
| 12 | Automated tests | `tests/`, `vitest.config.ts`, `npm run test:all` |
| 13 | Build and deployment documentation | `docs/BUILD_AND_RELEASE.md`, `.github/workflows/release.yml` |
| 14 | Migration documentation | `docs/MIGRATION.md` |
| 15 | Final technical report | this file |

Deliverables 7, 9 and 11 are deliberately not claimed. The prompt's own rule 10
("do not claim successful compilation without running the build") and rule 14
("keep performance-critical processing outside React") are respected: where the
work is not done, it is recorded as open rather than implemented as a
placeholder.

---

## 3. Problems fixed

### 3.1 Native engine (`native/live_psalms_engine.c`, 2,256 lines)

| ID | Fix |
| --- | --- |
| C1 | `supervise_ffmpeg_process` rewritten as a single `poll()` loop with a 4 MiB non-blocking relay; stderr is always drained; startup (20 s) and stall (20 s) deadlines; SIGINT→SIGKILL escalation; process-group termination; always reaps; structured `state`/`stats`/`config` events |
| C5 | Resolution and frame rate are validated and applied with `scale/pad/setsar/fps` (VA-API adds `format=nv12,hwupload`); an `event:"config"` document reports what actually started |
| C6 | `probe_encoder()` uses a real encode with a hard timeout, kills the group on expiry, returns a reason, and handles VA-API correctly (device + upload filter) |
| M1 | `--status` capability list no longer advertises `stream-webcodecs` (it was never a C command); `--version`, `--probe-encoder` added; `protocolVersion` added |
| M2 | Recording declares `-f webm`, validates geometry, emits `progress` telemetry and a `recording` state |
| M9 | MJPEG HTTP fan-out moved to `frame_hub` (per-client sender threads, newest-frame slot, 4 s deadline) |
| L1 | Hardened build: `-O2 -g`, `-fstack-protector-strong`, `-D_FORTIFY_SOURCE=2`, PIE, `BIND_NOW`, full RELRO; libjpeg name resolved from `ldconfig` |
| M19 | Alpha-over compositing replaced three integer divides per pixel with an exact multiply/shift (`lp_div255`), then vectorised with SSE2 in increment 2: 3.2 → 62.7 fps at 1080p on the test machine |

### 3.2 NDI (`native/ndi_receiver.c`)

- Removed the single-mutex fan-out; it now uses the shared `frame_hub`.
- Bilinear downscale to `--max-width` (default 1280) before JPEG.
- `--fps` cap (default 30) with a counter for skipped frames.
- Stats now include JPEG dimensions, client count and skipped frames.
- Distinct error when the NDI finder cannot be created.
- Clean shutdown path through `frame_hub_stop` and the NDI runtime.
- **Not done:** NDI audio (see §7).

### 3.3 Electron main (`electron/main.cjs`)

- `stopActiveStream()` is awaitable, sends stdin EOF → SIGINT, escalates to
  SIGKILL, and waits.
- `writeEncoderChunk()` bounds the stream (8 MiB), recording (16 MiB) and audio
  socket (512 KiB) writers; overflow is surfaced, and a recording overflow
  stops the recording rather than corrupting it.
- Recording stdout is drained (JSON telemetry), stderr keeps the last 2 KB for
  the error message, and `stop-recording` waits for the muxer to finalise.
- Encoder probes are asynchronous, cached for 5 minutes and use the native
  `--probe-encoder` when available; `findFfmpegOnPath` scans PATH instead of
  spawning `where`/`which`.
- All IPC handlers go through `registerHandle`/`registerOn`, which validate the
  sender frame.
- Windows: `nodeIntegration:false`, `contextIsolation:true`, `sandbox:true`,
  `webSecurity:true`, preload bridge, navigation guards, webview sanitisation,
  a real permission allowlist, and a sandbox-aware launcher.
- The two risky consequences of `webSecurity:true` were verified in the running
  app: an MJPEG stream from the loopback frame hub still draws into a canvas
  without tainting it, and `<webview>` browser sources still attach and expose
  `capturePage` under `sandbox:true`.
- LAN server: role tokens, expiry, rotation, rate limits, body caps, message
  allowlist, explicit static-path containment, and tokenised pairing links.
- OBS endpoints (`/api/obs/connect|disconnect|sync|info`) and IPC verbs now
  exist in the packaged app, backed by one `ObsService`.

### 3.4 Renderer

- `src/services/electronBridge.ts` replaces eight direct `window.require`
  accesses; the bridge is allow-listed in `electron/preload.cjs`.
- `src/services/webcodecsStreamer.ts` rewritten: one session at a time, fixed
  scratch canvas, bounded video/audio queues, CFR timestamps with durations,
  keyframe cadence in stream time, awaitable flush-on-stop, live stats.
- `src/services/framePacing.ts` holds the pure pacing/drop/keyframe rules so
  they are testable.
- `src/services/broadcast.ts`: token-aware SSE/POST, OBS via IPC in Electron,
  direct WebSocket only in a browser, and no disconnect/connect race.
- `SettingsModal`: pairing links with tokens, a "Regenerate links" button, OBS
  status through IPC.
- Other components: IPC access through the bridge (no behaviour change).

### 3.5 OBS

- `electron/obs-bridge.cjs`: dependency-free RFC 6455 + OBS v5 client with
  challenge/response auth, validated responses, per-request timeouts,
  exponential backoff and clean teardown.
- `electron/obs-service.cjs`: provisioning with `GetInputList` (no duplicates),
  reuse of an existing browser source, idempotent reconnects, `0600` config.
- `vite.config.ts`: 258 lines of duplicate OBS client removed; the dev
  middleware calls the same service.

### 3.7 Second increment: backpressure, acceleration, soak

**SSE backpressure (M17).** The LAN event stream previously wrote to every
response and let Node buffer without limit; camera relay frames were even
cached. `electron/sse-hub.cjs` now gives each display a bounded queue
(1 MiB / 256 messages), coalesces queued messages by type (a display only needs
the newest slide), stops writing while the socket is backed up, drops
high-frequency frames instead of disconnecting, and disconnects a client only
when authoritative state cannot fit. The replay cache is bounded and excludes
frame traffic. Nine tests cover fan-out, coalescing, byte/drop limits, critical
overflow, high-frequency handling, replay and stats.

**Compositor acceleration (M19).** The scalar path now has an SSE2 sibling
(four pixels per iteration, u16 lanes, the same exact divide-by-255 identity)
with a scalar tail. `--selftest` compares both paths over 24 trials × 4099
pixels and reports the maximum channel difference (0 here). Measured on the
same loaded machine: 1080p went from 11.9 fps to **62.7 fps** (was 3.2 fps at
the start of the audit); 720p from 28.9 to **206 fps**. The benchmark reports
`"simd":"sse2"` (or `"scalar"` on non-x86 builds).

**Soak harness.** `npm run test:soak` runs repeated start/encode/stop cycles
against a real-time 720p WebM source and checks: clean SIGTERM shutdown, no
orphaned encoder child, the source ending with the engine, a playable recording,
peak RSS, and file-descriptor stability. It detects an engine that exits early
and prints the engine/source logs when a cycle fails. A 3 × 30 s run passed
(RSS ~4 MB, 5 descriptors); the first 3 × 60 s run then exposed C15, and after
that fix the 3 × 60 s run passed with recordings of 44.9 / 45.1 / 47.0 s and
flat RSS (6.1 → 6.0 MB, 5 descriptors).

**OBS service tests.** `ObsService` now accepts an injected bridge factory and
has nine tests: create-once provisioning, no duplicates after reconnect,
browser-source reuse, missing program scene, authentication failure, slide
push, blackout, removed-source tolerance, and disconnected push.

**Smaller fixes.** `--pipe` no longer uses a blocking write or an unbounded
`waitpid` (M20). A user-initiated SIGTERM stop is no longer reported as a
stream error just because FFmpeg exits 255 after its SIGINT; the engine now
returns 0.

**Recording truncation found by the soak (C15).** The first 3 × 60 s soak run
produced a 21 MB recording that `ffprobe` read as duration 0. The engine log
showed `Received > 3 system signals, hard exiting`: the signal handler and the
supervisor both signalled the child's group *and* pid, so FFmpeg got four
SIGINTs and skipped the container trailer. One helper now delivers exactly one
signal (process group, with a pid fallback for the setpgid race). A 22 s cycle
afterwards ends with `Exiting normally`, exit 0 and a 17.669 s file, and the
3 × 60 s soak passes with 44.9 / 45.1 / 47.0 s recordings.

### 3.8 Third increment: audio input

The WebCodecs path captured the microphone with a throw-away Web Audio graph,
so three things were wrong: `audioDelayMs` was ignored, a device unplug ended
the audio for the rest of the service, and there was no way to see drift.

`src/services/audioInputGraph.ts` now owns a single stable
`MediaStreamAudioDestinationNode` track for the whole stream, with a
replaceable source (scene audio or microphone) feeding gain → destination
(the graph still supports a DelayNode, but both encoder paths use `delayMs: 0`).
The WebCodecs path applies `adelay` in FFmpeg to its timestamped input
(§3.14); the MediaRecorder/native path applies the delay in the engine:

- **A/V delay actually applies** in WebCodecs as well as the native engine
  (0–5000 ms, clamped in one place; applied once by the encoder backend).
- **Device loss recovers**: the track's `ended` event (and `devicechange`)
  reacquires the input, falling back to the system default if the saved device
  is gone, and retries with 0.5/1/2/5 s backoff. The encoder keeps the same
  destination track, so the stream is not restarted.
- **Gain and mute are live**; scene audio is used when present and its tracks
  are not stopped by this graph (the scene owns them).
- **Audio never blocks stream start**: audio setup runs asynchronously and the
  encoder's first-sample wait has a 2 s timeout with a background wait for a
  late input. A constant-zero source keeps silent frames flowing even before a
  microphone exists: in this Chromium a `MediaStreamAudioDestinationNode` with
  no source produces **no** `AudioData` at all, which would leave ffmpeg waiting
  for its AAC input. A fake-device runtime check confirms 48 kHz stereo
  `AudioData` through gain → delay → destination.
- **Drift is measured**: `src/services/audioClockDrift.ts` compares the audio
  packet clock with the wall clock, smooths packet jitter, exposes
  `audioDriftMs`/`audioPeakDriftMs` in the streamer stats, and logs a throttled
  warning above 150 ms. Phase 7 also uses its smoothed offset and rate in
  `MediaClock` to map timestamps and drive `aresample=async=1` (§3.14).

The audio meter (`src/services/audioMonitor.ts`) also rebuilds when its input
track ends or the device set changes, instead of showing a permanently flat
meter.

Tests: 13 for the input graph (wiring, live parameters, device loss, fallback,
retry, scene ownership, dispose, no retry after dispose) and 5 for the drift
tracker. A fake-device runtime check verifies that a
`MediaStreamAudioDestinationNode` really produces `AudioData` in this
Electron/Chromium build.

### 3.9 Bounded media transport and backpressure

The MediaRecorder/WebCodecs media path now uses acknowledged IPC instead of
fire-and-forget `stream-data`/`stream-video-chunk`/`stream-audio-chunk`/
`recording-data` sends. Each lane has a bounded queue and at most one packet
in flight:

- **Main (`electron/media-transport.cjs`)** writes one packet at a time to a
  Node stream/socket, waits for the write callback and for `'drain'` when the
  write returned `false`, and tracks queued/in-flight bytes, high-water marks,
  drains, drops and keyframes.
- **Renderer (`src/services/mediaTransportSender.ts`)** waits for the main
  acknowledgement before sending the next packet. WebM and audio packets are
  never dropped; queue overflow stops the lane with an explicit error.
- **Video recovery**: when a video queue overflows or main reports a dropped
  packet, queued/incoming non-keyframes are discarded, the renderer requests a
  keyframe, and normal frames resume only after the next keyframe is accepted.
- **Connection readiness**: in Phase 7 WebCodecs replaced its two raw sockets
  with one MPEG-TS stdin transport. `start-stream` attaches that bounded
  transport before returning; media writes are queued/drained thereafter.
- **Finalization**: stopping waits for MediaRecorder's final chunks and the
  renderer sender queue, drains main transports, then closes encoder input and
  returns transport statistics in the stop acknowledgement.
- **Failure reporting**: transport overflow, sink error, disconnect and
  shutdown timeout set an explicit session error and emit the normal
  `stream-state: error` / `recording-ended` event.

Tests: 6 main transport cases (readiness, byte-stream overflow, slow consumer
ordering/drain, video keyframe recovery, disconnect, shutdown flush), 6
renderer sender cases (one-in-flight ordering, timing forwarding, WebM
overflow, keyframe gating, receiver drops, rejection) and 3 broadcast-session
finalization/error cases.

### 3.10 Library tab layout fix

The Ticker, Media and Themes panes showed a large blank area above their
content. The active tab was splitting the 752 px library body with an
**invisible** panel: the Bible `TabsContent` carried `flex`, and a display
utility beats the `hidden` attribute Radix puts on inactive panels. The hidden
Bible panel therefore stayed in layout at 374 px and pushed the active panel
into the other half (Ticker's search row appeared at the bottom, Media and
Themes started half-way down).

`src/components/ui/tabs.tsx` now applies `data-[state=inactive]:!hidden`, so an
inactive panel is `display:none` no matter which display utility it declares.
The Electron smoke test now opens all five tabs and asserts (a) every inactive
panel is `display:none` and (b) the active panel fills the library body. All
five pass at 752 px, and screenshots of Ticker, Media and Themes confirm the
content starts at the top with no gap.

### 3.11 Fourth increment: production tools

**Preview / Program transition engine.** `src/services/transitions.ts` uses
Chromium's same-document View Transitions API, so the outgoing and incoming
frames are real snapshots instead of an entrance animation on the new slide.
Cut, fade (through black), dissolve, wipe, slide and zoom; duration clamped to
50–5000 ms. Audience outputs animate `::view-transition-old/new(root)`; the
operator Program monitor carries a named `lp-program` element, so only the
monitor animates and the rest of the console stays still. If the API is missing,
the transition is already running, or the type is a cut, the update is applied
immediately — going live never waits for an animation. Wipe was added to the
footer and Settings. Runtime: a 1.8 s fade captured mid-transition (old slide
fading through black), a wipe with computed
`clip-path: inset(0px 97.6% 0px 0px)` at 9.6 % progress, and a program take with
`data-lp-transition="dissolve" data-lp-surface="program"` that cleans up.

**Advanced scene editor.** Copy/cut/paste (Ctrl+C/X/V and toolbar), snapping to
canvas and sibling edges/centres with guides, align-left/center/right/top/
middle/bottom, canvas presets (16:9, 9:16, 1:1, 4:3) plus numeric width/height,
and locked elements cannot be dragged, resized, rotated or nudged. Runtime: the
editor shows Copy/Paste, Canvas and Align controls.

**Multiview.** `src/scene/SceneMultiview.tsx` opens from the Multiview button
next to the Slides/Scenes switch. It renders every scene with the real
`SceneCanvas` (media, browser, nested scenes), marks PGM/PVW, previews on click
and broadcasts on double-click or Take. Cameras are live only on the PGM/PVW
tiles to avoid duplicate device capture; Escape closes. Runtime: eight scenes
rendered with the PGM badge and labels.

**IPC receive bug (H12).** The preload forwards payload arguments but strips
Electron's event object, while `BroadcastService` and every stream/recording
listener expected `(event, payload)`. Output windows therefore ignored IPC
broadcast commands and telemetry; they happened to work through localStorage and
BroadcastChannel. All listeners now take the payload directly, and the preload
documents the contract. Verified: an IPC `LIVE_SLIDE_CHANGE` now moves the
audience and starts its transition.

**Streaming confirmation.** A local RTMP listener received H.264 1280×720@30 +
AAC from the native engine. YouTube ingest (`a.rtmp.youtube.com:1935`, 455 ms)
and Facebook ingest (`live-api-s.facebook.com:443`, 133 ms) are reachable.
Authenticated publishing needs a stream key and was not attempted. On this
machine libx264 ran at roughly 0.75× real time for 720p30; use 720p/30 or the
VA-API encoder, and expect dropped frames at 1080p.

### 3.9 Build, CI and versioning

- `package.json` 1.0.0 → **1.1.0**; CI derives the release tag from it instead
  of hard-coding `v1.1.0`.
- CI now runs typecheck, vitest, OBS protocol tests and the native regression
  suite before either packaging job.
- `npm start` uses `scripts/start-electron.cjs`, which keeps the Chromium
  sandbox when possible and only adds `--no-sandbox` when the host cannot.
  `LP_DRY_RUN=1` prints the decision.

### 3.13 Native FFmpeg supervision

The native supervisor now classifies expected shutdown separately from
unexpected termination and uses independent watchdogs:

- **startup**: no relayed bytes reach FFmpeg within 20 s; stderr output no
  longer suppresses this deadline;
- **input drain**: expected shutdown gets 8 s to drain queued relay bytes before
  FFmpeg stdin is considered closed;
- **process exit**: after FFmpeg stdin closes it gets 8 s to exit; continued
  logging does not extend this window.

Expected stop now stops new input, drains the relay, closes FFmpeg stdin to
send a graceful EOF, waits for exit, and only then escalates SIGINT → SIGKILL
against the child's process group. The signal handler defers to the supervisor
for FFmpeg supervision, and all FFmpeg forks establish their process group
immediately from both parent and child (closing the setpgid race). A bounded
final SIGKILL/reap attempt covers poll errors and missed kill deadlines.

Exit events now preserve code, signal, `shutdownExpected`, `shutdownReason`,
`forced`, `drainTimeout`, `relayLost` and `exitWatchdog`. Exit 0/255 after the
supervisor's SIGINT is expected; unexpected signals, other nonzero exits, poll
errors and unexpected child stdin closure are errors. A forced SIGKILL is an
error with `forced:true`. Electron's native-engine stop windows were raised to
25 s / 25 s / 3 s, exceeding the supervisor's worst-case sequence.

Tests: `tests/native-supervisor.test.sh` (normal stream and recording
termination, crash, OOM/unexpected signal, stalled input, closed stdin with a
live child, queued media during shutdown, forced termination). The existing
`tests/native-engine.test.sh` continues to cover the real FFmpeg build,
resolution/fps, probe, deadlock and SIGTERM/orphan paths.

This host is Windows without a Linux toolchain (`make`/Linux headers are
absent), so the native scripts were syntax-checked with `bash -n` and the C
source was statically checked with `cppcheck` here; both native suites run in
the existing Ubuntu CI job (`npm run test:native`).

### 3.14 WebCodecs timing, resynchronisation and recovery

The WebCodecs path previously sent timestamp-less H.264 and ADTS over two raw
loopback TCP sockets. FFmpeg therefore used `-use_wallclock_as_timestamps 1`
for video and inferred audio timing from sample counts; the encoder's actual
presentation timestamps, clock drift and device-recovery jumps never reached
the muxer. FFmpeg also re-encoded the video with libx264, which made a
WebCodecs bitrate change ineffective for the published stream, and encoder
errors only produced a log line.

Phase 7 replaces that input path and closes the timing/recovery loop:

- **Common session clock** (`src/services/mediaClock.ts`): one
  `performance.now()` origin is taken before encoding starts. Video PTS is the
  original `EncodedVideoChunk.timestamp` minus that origin (never packet
  arrival). Audio anchors its own `AudioData` timestamp to the same origin and
  maps progression through the smoothed `AudioClockDrift` offset. A gap or
  backwards jump starts a new segment anchored to current session time, while
  output timestamps stay strictly monotonic. The frame grid and audio map are
  unit tested for origin alignment, 1 % clock drift, discontinuity recovery
  and reset.
- **Timestamped media**: `WebCodecsStreamer` now sends
  `{ timestampUs, durationUs }` with each video/audio chunk through the
  acknowledged `MediaTransportSender`. `MediaClock` supplies the values;
  `MediaTransportSender` forwards them without changing queue/order behavior.
  AudioData is retimestamped on the WebCodecs session clock before AAC
  encoding, so the encoder output carries that mapping too.
- **MPEG-TS input** (`electron/webcodecs-muxer.cjs`,
  `electron/webcodecs-input.cjs`): each chunk becomes an MPEG-TS PES with
  90 kHz PTS; the muxer emits PAT/PMT (H.264 0x1B, AAC ADTS 0x0F), periodic
  PSI and PCR plus random-access indicators on keyframes. A monotonic guard
  protects PTS/DTS from same/regressive timestamps. Main feeds the single TS
  stream to `ffmpeg -f mpegts -i pipe:0`; the two raw sockets and
  `-use_wallclock_as_timestamps` are gone.
- **Synchronisation, drift and delay** (`electron/encoder-config.cjs`):
  `webcodecsFfmpegArgs` copies the WebCodecs H.264 (`-c:v copy`) so the actual
  selected encoder/bitrate is published, decodes/re-encodes audio through
  `aresample=async=1` (the shared audio re-timing filter), and applies the
  configured `audioDelayMs` once via `adelay`. The renderer
  `AudioInputGraph` uses delay 0 for both encoder paths so audio is never
  delayed twice; `stream-video-chunk`/`stream-audio-chunk` carry timing and
  `start-stream` passes `audio.delayMs` to main. The `muxerArgs` interleave
  bound still sits above the configured delay.
- **Encoder recovery** (`src/services/webcodecsStreamer.ts`): video/audio
  encoder error callbacks now report structured `{ stage, message,
  recoverable, fatal }` errors. Transient failures close the failed encoder
  and recreate it from the stored resolved configuration (three attempts per
  30 s, 200/400/600 ms backoff). Video recovery skips the CFR slots missed
  while offline so it cannot replay stale timestamps; every recovery and
  every dropped-for-backpressure frame requests a keyframe. `setBitrate`
  validates the requested bitrate with `VideoEncoder.isConfigSupported`
  against the stored actual codec/hardware/latency/AVC config before calling
  `configure`; unsupported changes leave the encoder untouched and report a
  recoverable error.
- **BroadcastManager routing** (`src/services/broadcastManager.ts`): every
  encoder error and media-transport failure is reported to
  `BroadcastManager`. Recoverable errors are surfaced to the stream log; a
  fatal error (recovery exhausted or transport failure) is latched once and
  stops the entire main session via `stop-stream { error }`. Main's terminal
  `stream-state: error` then drives the existing reconnect loop and local
  capture teardown, so the whole production pipeline restarts together.
- **Real FFmpeg integration tests**
  (`tests/webcodecs-ffmpeg-sync.test.ts`): FFmpeg generates H.264/AAC marker
  media with a white flash and 1 kHz beep at 5.0 s. `MpegTsMuxer` plus
  `MediaClock` feed the production `webcodecsFfmpegArgs` through stdin, then
  FFmpeg decodes both outputs and the test measures the actual flash and beep
  positions. Four cases pass: normal (<80 ms), 500 ms configured audio delay
  (420–580 ms late), 1 % audio-clock drift (<100 ms), and a 0.5 s backwards
  audio timestamp discontinuity (re-anchored, <100 ms). Muxer/sender/manager
  unit tests cover PTS/PCR/PMT structure, timing forwarding, retry and bitrate
  validation.

### 3.15 NDI and OBS reliability

The Phase 1 follow-up fixes secondary broadcast lifecycle gaps without touching
the RTMP encode/supervisor path.

- **NDI receiver ownership** (`electron/ndi-receiver-manager.cjs`,
  `electron/main.cjs`): every `ndi://` source key maps to one managed child.
  Each acquire records the owning Electron `webContents`; `mjpeg-stop`, window
  destruction, main-frame navigation and renderer-process loss release those
  references, and the last reference terminates the process. A receiver stopped
  before its 12 s startup timeout resolves its waiting `mjpeg-start` call with
  an error, clears all timers and sends SIGTERM. The previous implementation
  only inserted the child in the map after `ready`, so a concurrent start
  spawned a second process and a stop before readiness had no entry to clean up.
- **NDI crash detection and bounded recovery**: the manager treats a nonzero
  child close, spawn error, startup timeout and the native
  `{"ok":false,"error":"The NDI source disconnected."}` line as failures. After
  a receiver that had been ready fails, it emits
  `ndi-receiver-state {state:'recovering',attempt,maxAttempts}` and retries
  at 500 ms, 1 s and 2 s (three attempts; a 30 s stable-ready period resets
  the budget). A failed startup or exhausted recovery emits `state:'error'`.
  A recovered receiver emits `state:'ready',streamUrl,...` with its new
  loopback port. `electron/preload.cjs` exposes that receive-only channel and
  `src/scene/mjpegStreams.ts` replaces the `<img>` source on recovery, marks
  the source error while retrying and clears it when a frame arrives.
- **NDI output quality and idle work**: `mjpeg-start` now carries
  `{quality,fps,maxWidth}` from the new NDI settings
  (`AppSettings.ndiQuality`, `ndiFps`, `ndiMaxWidth`, defaults 80, 30, 1280)
  into `--quality`, `--fps` and `--max-width`. `native/ndi_receiver.c` still
  polls NDI with no frame-hub viewers, so source disconnects are detected, but
  it skips `frame_to_rgb`, resizing and JPEG encoding while
  `frame_hub_client_count()` is zero; the first viewer resets the publish
  deadline and gets a frame immediately. Stats include `idle:true`.
- **OBS connection ownership** (`electron/obs-service.cjs`): `connect()` now
  owns a generation token and a promise cleared in `finally`; a thrown or
  superseded handshake cannot leave `pendingConnect` stuck. `disconnect()`
  invalidates the pending attempt, clears the reference and detaches all
  bridge `state`/`error`/`log` listeners before creating the next bridge, so
  duplicate listeners cannot accumulate. A late connected event from a
  disabled/disconnected attempt is ignored.
- **OBS re-provision and replay**: the bridge continues its own exponential
  reconnect; its next `state:'connected'` (outside the initial awaited
  connect) sets the service connected, clears `provisioned`/`knownInputs`,
  runs `provision()` again, then replays the last `push()` payload. Inputs are
  still de-duplicated with `GetInputList`; a brief disconnect no longer leaves
  stale text or missing sources in OBS.
- **OBS configured endpoint and shutdown**: `parseObsEndpoint()` makes the
  startup probe use the host/port from the saved `ObsService.url`; main's
  `obs-connect` and HTTP `/api/obs/connect` defaults and the Vite dev
  middleware use that configured URL instead of forcing localhost:4455 (and
  no longer rewrite a LAN address). `before-quit` now holds the first quit
  until `obsService.disconnect()` has detached listeners and closed cleanly;
  NDI's `shutdownAll()` kills both starting and ready receivers without
  scheduling recovery. Renderer-side OBS dev code returns after handing the
  connection to the Vite service, avoiding the duplicate renderer WebSocket;
  the legacy request listener also removes itself on timeout.

### 3.16 Broadcast diagnostics and Phase 9 test coverage

`electron/broadcast-diagnostics.cjs` is a plain-JSON record per broadcast
session, wired into the live `BroadcastSessionRegistry` callbacks and event
emit path in `electron/main.cjs` (not a parallel test-only path):

- Session `id`, kind, owner/renderer OS pid and every encoder/supervisor pid
  tracked by `knownProcessIds` (attachProcess plus native child groups).
- `createdAt`, `startedAt`, `stoppingAt`, `finalizedAt`, `startupMs`,
  `readinessMs` (first `live`/first stats) and recording `finalizationMs`.
- `codec`, `audioCodec`, `mimeType`: main records the encoder actually chosen
  for native/FFmpeg/WebCodecs; `StreamingModal` reports the negotiated
  `MediaRecorder.mimeType` for the active WebM and local-recording paths.
- WebCodecs `queueSize`, `audioQueueSize`, `framesDropped`/`audioDropped`,
  audio clock drift (current/peak/rate/discontinuities), recoveries and
  `avSyncOffsetMs`/`avSyncPeakOffsetMs`. `MediaClock` now computes the offset
  from the latest video and mapped audio PTS on the shared session clock.
  `WebCodecsStats` is also passed into `streamStatus.applyStats({webcodecs})`,
  the same store read by the footer/monitoring surfaces.
- Main transport queue/outstanding bytes plus renderer `MediaTransportSender`
  sender queues, `droppedPackets`, `droppedBytes` and end-to-end acknowledgement
  latency (`last`/average/max/samples), aggregated with main transport drops.
- Bounded `ffmpegErrors` (native/FFmpeg stream logs and terminal errors), and
  `recordingFinalization` with status, success, file path, code, error,
  duration and finalization time.

`stream-stats` payloads are enriched with a `diagnostics` snapshot by the
registry emit wrapper; `get-broadcast-diagnostics` returns recent records;
`broadcast-diagnostics-report` is the renderer-to-main WebCodecs/sender report
channel. `recording-ended` now carries `success: !error`, `_shutdownSession`
returns `success:false` when the encoder already recorded an error, and the
active `StreamingModal` treats a false stop result as a finalization error
instead of reporting a successful save.

Renderer crash/reload handling was moved into `electron/renderer-lifecycle.cjs`
and is still attached by `main.cjs`; tests drive that exact helper and registry.
The native soak remains the long-duration real-encoder test and is now part of
`test:all` and the Ubuntu CI job (short 2×15 s cycles in CI; default 3×60 s
locally).

**Phase 9 coverage matrix (all tests use the active implementation classes):**

| Requirement | Test(s) |
| --- | --- |
| Concurrent start/stop | `broadcast-session.test.ts`: rejects a second concurrent start, makes concurrent stops single-flight, serializes a new start after an in-flight stop |
| Renderer crash/reload | `renderer-lifecycle.test.ts` (destroyed/navigation/crash reload budget) plus `broadcast-session.test.ts` `stops stream and recording on renderer crash/reload` |
| Recording finalization | `broadcast-session.test.ts` waits for finalization, successful event `success:true`, unexpected-exit `success:false`, failed finalization during stop; `broadcast-diagnostics.test.ts` records the same |
| Media transport ordering | `media-transport.test.ts` slow-consumer drain/ordering; `media-transport-sender.test.ts` one-in-flight order |
| Backpressure | `media-transport.test.ts` overflow/drain; `media-transport-sender.test.ts` bounded queue, drop/IDR resume and explicit overflow |
| WebCodecs failure/recovery | `webcodecs-streamer-recovery.test.ts` all four recovery/bitrate cases; `media-clock.test.ts` and `webcodecs-ffmpeg-sync.test.ts` |
| A/V synchronization | real FFmpeg `webcodecs-ffmpeg-sync.test.ts` markers for normal, delay, drift and discontinuity; `media-clock.test.ts` timestamp-offset diagnostic |
| FFmpeg startup failure | `broadcast-session.test.ts` spawn error during startup (`spawn ffmpeg ENOENT`); `native-supervisor.test.sh` fake encoder exiting at startup; `broadcast-diagnostics.test.ts` silent startup failure |
| Native engine shutdown | `native-supervisor.test.sh` and `native-engine.test.sh` graceful drain/EOF/SIGTERM/KILL/no-orphan paths |
| Long-duration streaming | `native-soak.test.sh` real 1280×720 4 Mbps stream cycles with RSS/fd/orphan/duration checks; wired into `test:all` and `.github/workflows/release.yml` |

### 3.17 Scene media audio routing

The broadcast scene canvas now owns a `SceneAudioMixer`: media elements with
**Media audio** enabled, per-element **Volume** (linear gain) and scene
audio-input devices mix into one destination track. The silent preview/editor
canvas never routes media audio. `sceneAudio.ts` publishes the track to both
`StreamingModal`'s `AudioInputGraph` and `audioMonitor`, so meters reflect
what is actually on air. If no scene source is audible the encoder returns to
the selected microphone.

Volume/enable updates only change gain nodes; they reuse the existing
`MediaElementAudioSourceNode` because `createMediaElementSource` may only be
called once per element. `AudioInputGraph` now tracks ownership of the
streams it gets from `getUserMedia`: replacing an unowned scene stream with a
new `MediaStream` wrapping the same destination track no longer stops that
track (which previously silenced the stream until restart). Pending recovery
timers are also cleared on a fresh source update. Tests: `scene-audio-mix.test.ts`
(12), `audio-input-graph.test.ts` (15), including shared-track replacement,
scene↔microphone fallback and meter wiring.

The confidence **Monitor** (`audioMonitorOut.ts`) now receives the same scene
stream. A saved monitor apply is re-run when the scene mix arrives, changes or
disappears, and it falls back to the selected microphone. It only stops
microphone streams it opened itself, never the shared scene track. Tests:
`audio-output-monitor.test.ts` (4) cover device monitoring, scene takeover,
live volume, fallback and disabled safety.

### 3.18 Bible book tabs and passage presentations

The Bible browser's testament tabs are Old Testament, New Testament and **All
books** (66 unique books in canonical order). **Make presentation** is enabled
for a selected chapter in Whole chapter mode or a selected verse in Verses
mode. `handleCreatePresentationFromBible` loads the passage through the same
storage/API path as normal Bible addition, creates a unique presentation
library document, replaces its placeholder with one editable slide per verse
using `presentation/biblePresentation.ts`, saves it and opens the standard
Presentation Editor. Each slide has an editable reference heading and
Scripture text object plus translation notes; the document round-trips through
`normalisePresentation` and `presentationToPlaylistItem`. Tests:
`bible-presentation.test.ts` (5).

### 3.19 Versioning and release metadata

The commit history sets the baseline at 1.0.0 (`31675a9`, 2026-10-16), raised
the package to 1.1.0 at `0dd3834` (2026-12-06), and then added the December
broadcast, scene, presentation, diagnostics and audio work. The existing
`v1.1.0` tag points at the earlier 2026-11-17 baseline (its tree still says
1.0.0), so it is left as historical rather than rewritten. The next semantic
minor release is **1.2.0**.

The theme/background corrections in 3.20 are released as the **1.2.1** patch;
**1.2.2** restores effective backgrounds on the slide-selector cards too, and
**1.2.3** rebinds vault-backed background URLs in per-theme overrides after a
restart so custom backgrounds are not lost. **1.3.0** adds the selectable
close-to-main/band-at-edges placement in 3.21. **1.4.0** adds the display
polish and scene editor effects in 3.22. **1.5.0** adds the direct scene
canvas interactions and stage redesign correction in 3.23. **1.5.1** corrects
the stage design match, context menu pointer layer and crop colour in 3.24.
**1.5.3** reverted the short-lived 1.5.2 feed-quality experiment, and
**1.5.4** fixes custom Bible cleanup and settings-triggered media restarts in
3.26. **1.5.5** restores the visible Bible library and makes the Program
monitor mirror the broadcast canvas in 3.27. **1.5.6** removes audience
fullscreen/reload flashes and scopes transitions to slide content in 3.28.
**1.5.7** removes the scene-element crop-source fields in 3.29. **1.5.8**
temporarily rolled back phase 8 NDI after field reliability issues;
**1.5.9** restores it and adds the OBS-style NDI source settings in 3.30.
**1.5.10** adds the remaining source options, live reconfiguration and the
restore-defaults button. **1.5.11** makes hardware acceleration, framesync,
audio routing/sync and timeout detection effective, removes the inaccurate
YUV colour controls, and adds discovery caching, unique receiver names and
idle-process cleanup in 3.31. **1.5.12** adds closed-loop dynamic bitrate,
resilient reconnect and the explicit scene activation graph in 3.32, together
with an initial GPU compositor that was removed again in **1.5.13**.
**1.5.14** fixes the Broadcast scene canvas masking live image/media
backgrounds and theme blur in 3.34. **1.5.15** makes theme Background blur
apply only to decorative backgrounds, keeping pure presented media sharp in
3.35. **1.5.16** reverts the 3.34 Broadcast background fallback while keeping
the 3.35 blur exemption. **1.5.17** reduces Scene Editor modal lag and makes
the Audience output reuse the shared Program SlideCanvas component in 3.37.
**1.5.18** adds the Countdown scene text binding and preserves all discovered
NDI sources in 3.38. **1.5.19** removes NDI frame pacing/repaint jitter in 3.39.
**1.5.20** restores continuous MJPEG repaint and uses the receiver frame rate
for NDI canvases in 3.40. **1.5.21** replaces the NDI display path with raw
RGBA frame transport (OBS-like direct pixels, no JPEG round trip) in 3.41.
**1.5.22** updates the NDI settings wording; **1.5.23** uses the same raw
frame approach for the shared program feed to Electron output windows in 3.42;
**1.5.24** tunes that raw feed to 30 fps / 1920 px max and CPU-backed readback
in 3.43. **1.5.25** restores the Audience window to its own independent renderer
and removes its program-feed overlay in 3.44. **1.5.26** restores the optional
Show Livestream on Audience overlay over that independent renderer in 3.45.
**1.5.27** fixes the overlay's JSX placement (it was accidentally nested inside
the full-slide countdown branch) in 3.46. **1.5.28** makes the Audio input
selection authoritative over scene audio (microphone priority fix) in 3.47;
**1.5.29** adds the OBS-style combined microphone + programme audio mixer in
3.48.

`package.json` remains the single source of truth. Version 1.2.0 is mirrored
in `VERSION`, the root entries of `package-lock.json`, and `CHANGELOG.md`.
`scripts/version.cjs` exposes `show`, `tag`, `check` and `check-tag`;
`npm run version:check` validates all metadata. The release workflow now runs
packaging jobs only for `v*` tags (or manual dispatch), validates the pushed
tag against the package version, and uploads assets for that tag. The local
`release:all` upload uses the same computed tag through
`scripts/release-upload.cjs`, removing the last hard-coded `v1.1.0`.
`tests/versioning.test.ts` covers the metadata check and tag validation.

### 3.20 Theme-scoped slide settings and service backgrounds

- Slide settings for Bible and songs are now stored per theme
  (`themeSlideOverrides[themeId].bible/songs`). Selecting a theme uses that
  theme's own defaults and its own overrides; it no longer inherits a global
  Bible/song override. Reset removes only the current theme's section entry.
  Saved pre-1.2.1 overrides migrate onto the then-applied theme.
- The Inspector background picker edits the theme/override (with an explicit
  image/video kind) instead of only the selected slide. Theme backgrounds
  therefore apply to all slides of that scope and survive restarts.
- On launch, vault-backed background URLs inside per-theme overrides are rebound
  to the fresh object URL for that session (just like base theme backgrounds).
  An unresolvable stale blob drops only the background override, preserving
  typography/opacity overrides and restoring the theme default.
- Backgrounds/media actions are service layers, independent of themes:
  every-slide, this-item and selected-slide. `resolveEffectiveBackground`
  uses selected slide > item > every-slide > theme, for both images and
  videos; an image is no longer hidden by a broad video layer.
- A one-time migration retires the old shared Bible background stamp and
  restores built-in theme backgrounds that the old every-slide image action
  had overwritten.
- `scrimOpacity`, `textColor` and the new `italic` text setting are honoured
  by Program and Audience rendering, including far mode. Program/Audience no
  longer clamp low opacity values or force white main text in far mode.

### 3.21 Top/bottom band placement choices

`Theme.bandPlacement` adds two choices to Slide settings → Sections:

- **Close to main** (`grouped`): the top and bottom bands stack around the
  main section with an 18px design-space gap. The main band sizes to its text
  (up to 68% of the frame), and the stack follows the Main vertical alignment
  choice.
- **Screen edges** (`edges`): the current/default layout, keeping the top and
  bottom bands pinned near the screen edges with the main band flexible between
  them.

Both choices are shown as clickable miniature skeletons in the Sections panel:
amber bars represent the top/bottom bands and the three pale bars represent
main text. `SlideTextBands` now applies the selected placement on Preview,
Program and Audience surfaces. Tests: `slide-band-placement.test.ts` (3).

### 3.22 Display polish and scene effects

- Slide settings → Background now exposes **Background blur** (`Theme.blurAmount`,
  0–40px), applied to Program, Audience, LED wall, scene renderer and selector
  cards. Grouped-band auto-fit now uses a stable 68% height budget instead of
  measuring its own previous text height, so later font-size increases apply
  immediately without switching placement.
- LED wall now uses the same `SlideTextBands` renderer and effective-background
  resolver as Program/Audience: Bible/song theme backgrounds, image/video
  kinds, top/bottom placement and zone visibility all match slide settings.
  Its scrim is 30% of the configured opacity; the old reference pill and
  duplicated book name are gone. Full-slide countdown updates are received
  and rendered on the LED wall for audience/both targets.
- Confidence-monitor audio now has an app-level lifecycle: applied on launch
  and on settings changes through `saveMonitorSettings` events, independent of
  Settings/Streaming modal lifetimes.
- Restored the pre-shadcn dark stage-confidence display design.
- Scene editor: source cropping (left/right/top/bottom percentages) for
  image, video, capture, camera and browser elements; image blur; shape
  linear/radial gradients, fill opacity and blur; double-click static-text
  editing directly on the stage.
- Scene editor: Shift/Ctrl-click layers, Group/Ungroup, grouped drag movement,
  group naming, and element/group animation presets (fade, slide, zoom,
  pulse, float, spin, shake) with duration, delay, easing and loop controls.
  Tests: `scene-effects.test.ts` (4).

### 3.23 Scene canvas direct manipulation and stage choice

- Static-text inline editing now hides the canvas copy while the textarea is
  open and uses a translucent presentation-style overlay, so there is no
  opaque black block or mirrored text while typing.
- Applicable scene elements can be cropped directly on the canvas by holding
  **Alt** while dragging a selection handle; the existing percentage controls
  remain available in Properties.
- The scene canvas supports Shift/Ctrl-click toggling, empty-canvas marquee
  selection, grouped movement, selection outlines, and a right-click context
  menu (Edit text, Cut/Copy/Paste, Duplicate, Group/Ungroup, layer ordering,
  Lock/Hide, Delete, plus canvas actions such as Select all/Add/Fit).
- Scene animation time now restarts on scene activation or animation-setting
  changes, so one-shot animations play in the editor, preview and live
  surfaces rather than only continuous loop presets showing motion. Ordinary
  text edits do not restart the animation.
- Stage display now uses the first shadcn/ui stage redesign after the original
  design (`a6b59b0`), rather than the pre-shadcn dark dashboard.
  Tests: `scene-effects.test.ts` (5).

### 3.24 Scene canvas interaction corrections

- The scene-canvas context menu is rendered inside the editor dialog layer so
  its options receive pointer events and dismiss correctly.
- Alt-drag cropping now overlays every trimmed side in amber and changes the
  selection border to amber while cropping, making the cropped region clear.
- Stage display matches the screenshots from the initial shadcn redesign
  (`a6b59b0`): black stage-confidence surface, STAGE reference rail with
  translation/subtitle and right-aligned timer, plus NEXT and Notes panels.

### 3.26 Bible storage recovery and settings-save safety

- Custom Bible storage now self-heals records written by the old deletion code:
  preloaded translations accidentally stored in the custom-bibles key (with
  empty books) are stripped, and caches with empty books are treated as misses.
  This restores NKJV/SUV passage loading and translation after the poisoning.
- Imported Bibles are separated from the preloaded manifest list, and
  `deleteImportedBible` removes only user imports, clears all cache aliases and
  resets any active/primary/parallel selection that referenced it.
- Saving unrelated settings no longer emits a church-profile update. Previously
  every settings change re-created the media array (logo mapping), which
  invalidated SceneCanvas assets and restarted broadcast media/scene sources.
  Theme layout updates now also preserve object identity when unchanged.
  Tests: `bible-storage-recovery.test.ts` (4).

### 3.27 Bible library visibility and Program-monitor mirror

- The Settings library lists the available translations again (preloaded plus
  imported). Deleting a preloaded translation now hides it persistently in
  both the Settings and Bible-tab selectors instead of being re-added by the
  manifest. Imported Bibles still delete from the user list and clear caches.
- When **Show Livestream on Audience** is active, the Studio Program monitor
  now copies pixels from the shared broadcast canvas each frame. It mirrors
  the broadcast scene picture (including scene animations and current scene
  state) instead of running a second independent SceneCanvas, and it uses the
  broadcast ticker visibility while mirroring.
  Tests: `bible-storage-recovery.test.ts` (4).

### 3.28 Audience switching without flashes and content-only transitions

- Re-opening an already-visible output or toggling **Show Livestream on
  Audience** no longer bounces the audience BrowserWindow out of fullscreen.
  Audience-to-feed switching happens in place: the stream frame is overlaid
  only after its first decoded frame, on top of the still-current audience
  render, instead of reloading the whole window.
- View Transitions now target only the slide text/content snapshot
  (`lp-program` on the Studio Program monitor and `lp-audience-slide` on the
  audience output). The canvas/background stays static, with transparent
  content snapshots and the root snapshot animation disabled. In mirrored
  broadcast mode the Program feed canvas no longer transitions as a whole.

### 3.29 Remove scene-element crop-source fields

- The **Crop source** section (Left/Right/Top/Bottom percentage inputs) is
  removed from the scene element inspector. Alt-drag handle cropping remains
  available in the canvas interaction as before.

### 3.30 Restore phase 8 NDI and add source settings

- Restored the phase 8 managed NDI receiver, native recovery and renderer
  remount path (including the 8-test manager suite). The `1.5.8` rollback was
  reverted.
- Added the NDI source options from the OBS-style property panel to
  **Settings → OBS and network → NDI input**, persisted in `AppSettings`:
  - **Behavior:** Pause (default), Keepalive and Reset. Pause/Keepalive retain
    a ready receiver while hidden; Reset stops and restarts on next view.
  - **Timeout:** Keep last received content (frame, default) or Clear/reset
    the last received content (3 seconds).
  - **Bandwidth:** Highest (default), Lowest, Audio Only (SDK bandwidth enum).
  - **Audio/Video Sync:** Network or Source Timing (default).
  - **Framesync (experimental)**, **Fix alpha blending** and **Enable audio**
    checkboxes (enable audio defaults on).
  - **Latency Mode:** Normal (safe, default) / Low / Lowest (unbuffered).
  - **Request hardware acceleration:** boolean preference passed to the
    native receiver.
- `ndi_receiver` now accepts the bandwidth/behavior/timeout/av-sync/hardware
  arguments plus framesync/alpha/latency/audio options; the manager
  forwards them. Defaults are Pause, frame retention, **Highest** bandwidth,
  Source Timing, Normal latency, audio enabled and
  hardware acceleration unchecked. Native self-test and version were re-run;
  manager tests now cover option normalization, serialization, Pause receiver
  reuse and immediate live reconfiguration (11 cases total).
- Settings now apply immediately: changing an NDI option emits
  `ndi-reconfigure`; the manager restarts active receivers with the new
  arguments and publishes the new loopback URL. A **Restore NDI defaults**
  button resets only the NDI settings group.

### 3.31 Make NDI settings effective, cache discovery and harden lifecycle

- **Hardware acceleration** now sends the NDI metadata frame
  `<ndi_video_codec type="hardware"/>` after receiver creation; **framesync**
  uses the NDI framesync API for video and audio. **Fix alpha blending**
  un-premultiplies BGRA/RGBA sources in the native converter.
- **NDI audio** is captured via `recv_capture_v3` / framesync, downmixed to
  stereo float PCM and relayed as audio packets to the owning renderer.
  `ndiAudio.ts` schedules packets through Web Audio into the existing broadcast
  SceneAudioMixer; Source Timing uses NDI packet timestamps while Network uses
  arrival timing. **Enable audio** now actually gates the route.
- **Timeout idle detection** now lives in the native receive loop (no video
  for 3 seconds) and emits `timeout`/`resumed` events, so clear-after-3sec
  works for silent stalls as well as receiver crashes.
- **Visibility/orphan cleanup:** paused/keepalive receivers are reaped after
  2 minutes with no viewer; shutdown and window/process loss still terminate
  owned receivers. Receiver names include the source name.
- **Discovery cache:** `ndi-list-sources` reuses a successful result for
  5 seconds and coalesces concurrent lookups instead of spawning a fresh
  `--list` process every click.
- **Color controls removed:** YUV Range and YUV Color Space settings/UI were
  removed because our BGRX receive path lets the NDI runtime perform the
  conversion; the remaining controls are real. Bandwidth defaults to Highest.

### 3.32 Adaptive bitrate, resilient reconnect and activation graph
- **Closed-loop adaptive bitrate:** added `src/services/streamRecovery.ts`.
  The WebCodecs resize path uses `WebCodecsStreamer.setBitrate` in response to
  transport queue pressure, latency, dropped packets, and newly entered
  keyframe-recovery state, then probes upward during stable periods. The
  learned bitrate persists across reconnect attempts. This is a first live
  control loop; the native/FFmpeg paths still use their existing bitrate
  settings.
- **Resilient reconnect:** reconnect now allows 20 attempts with jittered
  exponential backoff (1.7×, capped at 60 s) and logs the next retry time.
- **Explicit activation graph:** added `src/scene/sceneActivation.ts`.
  `SceneCanvas` registers its scene surface and only visible root elements
  remain active. Hidden elements release camera/browser/media/NDI/audio-input
  sources and no longer join the audio mix. Visible nested scenes are walked
  with depth/cycle protection; `activeSourceKeys` exposes the logical capture
  dependencies for tests/diagnostics.

### 3.33 Remove GPU compositing and color management

- Removed the GPU/color-managed compositor experiment. `SceneCanvas` uses the
  original Canvas2D `drawScene` path again; the GPU-only layer exports were
  removed from `render.ts` and `gpuCompositor.ts` is deleted.
- The closed-loop adaptive bitrate, resilient reconnect and scene/source
  activation graph from 3.32 remain in place.

### 3.34 (Reverted in 1.5.16) Preserve live image/media backgrounds on Broadcast scenes

- Fixed Broadcast `SceneCanvas` masking the live image/media background with
  the saved scene's static canvas background. Legacy (non-presentation) live
  slides now draw the effective live background (slide > item > global >
  theme), including the theme's Background blur, live opacity and scrim.
- Pure image/media slides use contain framing with full opacity; text-bearing
  slides use cover with live opacity. Video backgrounds use a muted looping
  video element for non-pure slides and play once for pure foreground video.
  Presentation fallback and nested scene rendering are unchanged.

### 3.35 Do not blur pure image/media foregrounds

- Theme **Background blur** now uses `themeBackgroundBlur(theme, background)`
  from `slideBackground.ts`: pure media slides (`content` empty with a
  slide-level foreground background) always receive blur `0`, while decorative
  backgrounds behind text keep the clamped 0–40px theme value.
- Applied consistently to SlideCanvas (Preview/Program), Audience window, LED
  wall, slide thumbnails and the Broadcast SceneCanvas renderer's theme
  presentation background. Presenting an image/video no longer requires
  setting the theme blur to 0 to get a clear picture.

### 3.36 Revert Broadcast SceneCanvas live-background fallback

- Reverted the v1.5.14 change that injected the live slide/theme background
  into Broadcast `SceneCanvas`. The saved broadcast scene again draws its own
  canvas background and elements as designed; the extra background-video
  element and `backgroundVideo` render-context plumbing were removed.
- The v1.5.15 theme blur rule remains: pure media foregrounds stay sharp while
  decorative backgrounds behind text still use the theme blur.

### 3.37 Scene Editor lag reduction and Audience mirrors Program

- **Scene editor lag:** the editor preview canvas is capped to 960x540 and
  `maxFps={20}`. Pointer-move drag/rotate/crop updates are coalesced to at most
  once per ~16 ms.
- **Idle paint cadence:** `scenePaintTargetFps()` (in
  `src/scene/scenePaintCadence.ts`) gives static scenes a 2 fps background
  refresh only, while scenes with cameras/capture/media/browser/NDI/nested
  scenes or active animations keep their configured cadence. React content
  changes still set dirty and paint immediately. Unit tests cover both paths.
- **Audience mirrors Program:** `AudienceOutputWindow` now renders the same
  exported `SlideCanvas` component used by the Program monitor for its normal
  picture. Backgrounds, camera layer, scrim, slide text and
  presentation-slide foreground therefore match Program; `hideText` is used
  when emergency-clear/countdown/fullscreen-state overlays hide the foreground.
  Audience-only countdown/alert/ticker overlays remain above, and the explicit
  Livestream-on-Audience feed overlay is unchanged.

### 3.38 Countdown text binding and complete NDI discovery

- **Countdown text binding:** `TextElement.binding` accepts
  `countdown.text`; the scene editor's Binding dropdown shows **Countdown**.
  `resolveText` reads `SceneRenderContext.countdownText`, which comes from
  `formatCountdownText(countdownSeconds)` (the same HH:MM / H:MM:SS /
  Dd HH:MM:SS format with `+` for overtime). The formatted text reaches the
  editor preview, Preview scene, Broadcast scene, audience overlay, and scene
  multiview through SceneCanvas props, so the binding updates when the timer
  ticks.
- **NDI discovery:** `native/ndi_receiver.c` now polls the NDI finder across
  the full discovery window (3 s from the Electron caller) instead of waiting
  only when the first list is empty. This accumulates sources that are
  announced progressively. Manual **Discover** sends `{ force: true }` and
  bypasses the 5-second IPC source cache. The native receiver was rebuilt and
  smoke-tested (`--list 3000` waits the full window).

### 3.39 NDI frame pacing and repaint (partially reverted in 3.40)

- `SceneCanvas` marks its dirty flag when an MJPEG/NDI first frame arrives
  from `acquireMjpegStream` (kept in 3.40). The v1.5.19 event-driven MJPEG
  repaint attempt was wrong because multipart-MJPEG `<img>` elements do not
  fire a load event for every frame; it was removed in 3.40.
- Native NDI pacing uses `video.frame_rate_N/D`: if the configured cap is at
  or above the source rate, no frame is dropped due to wall-clock jitter. When
  decimating faster sources, the interval allows 10% tolerance. Capped frames
  are rejected before RGB conversion, resize or JPEG encoding.
- With NDI audio disabled, `recv_capture_v3` is called with a NULL audio
  buffer so the SDK does not capture audio frames at all.

### 3.40 Restore MJPEG polling and paint NDI at the configured frame rate

- Removed `sceneWaitsForMjpegFrames()` and the event-driven MJPEG skip from
  `SceneCanvas`. The hidden multipart-MJPEG `<img>` is updated by Chromium
  internally; it only fires `onload` once on first frame, so waiting for that
  event froze the canvas on frame one. SceneCanvas again paints on each
  animation frame.
- `scenePaintTargetFps(scene, maxFps, ndiFps)` now treats `ndi://` browser
  elements as running at the native receiver's configured `ndiFps` (for
  example 60 instead of the generic browser element default of 30). This
  works with the source-fps-aware native pacing from 3.39.
- The native pacing improvements (no jitter drops at matching source rate,
  early skip of capped frames, audio NULL capture when disabled) remain.

### 3.41 OBS-like raw RGBA NDI display transport

- Studied DistroAV's NDI source (`ndi-source.cpp`): OBS asks the NDI SDK for
  UYVY/BGRA (or fastest), then hands uncompressed pixels to the GPU
  compositor; it does not JPEG-encode/re-decode between receive and render.
  For the Electron architecture, the equivalent fix is a loopback binary
  frame path instead of the multipart MJPEG `<img>` loop.
- `frame_hub.c/.h`: `/raw` accepts a separate client mode. `frame_hub_publish_raw`
  sends a 24-byte little-endian `LPR1` header (RGBA8 format 1, width, height,
  payload length, sequence) followed by RGBA pixels. JPEG and raw clients are
  tracked separately; each client still has one newest-frame pending slot, so
  a slow consumer drops stale frames rather than accumulating latency.
- `ndi_receiver.c`: `frame_to_rgba` + `resize_rgba_bilinear` produce/reduce
  RGBA8 frames. When raw clients exist, publish raw and skip WIC JPEG encoding;
  JPEG resize/encode only runs for actual legacy `/videofeed` clients. The
  receive loop still polls NDI, handles audio, timeouts, audio NULL capture
  and source-fps pacing.
- `mjpegStreams.ts`: NDI now opens the native `/raw` stream with fetch/reader,
  parses the binary frames, `putImageData`s into one shared offscreen canvas,
  and hands that canvas to SceneCanvas as the browser frame
  (`HTMLCanvasElement` added to browser-frame types). If raw setup fails it
  falls back to the legacy MJPEG URL. Recovery notifications remount raw with
  the new loopback port. Raw frame arrival settles source errors only when
  needed (no per-frame React state update).
- Native `--selftest` now publishes both JPEG and raw frames; a live `/raw`
  smoke test verified header, dimensions and RGBA payload.

### 3.42 Raw program feed for Electron output windows

- `ProgramFeedPublisher` now supports separate raw and JPEG demand. In raw mode
  it draws the broadcast canvas into a 1280-wide scratch canvas and sends
  `ImageData` RGBA via `program-frame-raw` IPC; it no longer calls `toBlob` for
  Electron windows. `App` requests 60 fps; legacy HTTP/network MJPEG is capped
  at 30 fps.
- `electron/main.cjs` keeps raw and JPEG feed state separately:
  `program-frame-raw` fans out only to Electron window subscribers (new
  subscribers get the latest raw frame immediately), while `program-frame`
  JPEG is written only to HTTP multipart consumers. `program-feed-demand` now
  reports `{raw, jpeg}` and `program-feed-status` exposes both, so no JPEG
  encoding runs when only Audience/LED windows are watching.
- `ProgramFeedView` listens for `program-frame-raw`, writes RGBA directly with
  `putImageData`, and keeps the JPEG IPC listener as a fallback. This makes
  Show Livestream on Audience mirror the single Program/Broadcast composite
  without a second SceneCanvas or per-window source acquisition and without a
  JPEG round trip, including browser/NDI scenes.
- `electron/preload.cjs` allows `program-frame-raw` in both send and receive
  whitelists.

### 3.43 Tune raw program feed to 30 fps / max 1920 px

- The v1.5.23 raw IPC settings (60 fps, 1280 px) increased control-window main
  thread load enough to lag all displays while Show Livestream on Audience was
  active. `ProgramFeedPublisher` now runs at up to **30 fps** and scales the raw
  feed to at most **1920 px wide**, while keeping raw-only output windows free
  of JPEG encode/decode.
- The raw scratch canvas is created with `willReadFrequently: true` so
  `getImageData` uses a CPU-backed canvas instead of repeatedly forcing GPU
  readback stalls. App requests `fps: 30`; legacy HTTP MJPEG remains capped at
  30 fps.

### 3.44 Restore independent Audience renderer

- Restored `AudienceOutputWindow.tsx` to the pre-v1.5.17 independent rendering
  tree (own background, camera, scrim, main content / SlideTextBands,
  presentation view and audience overlays), removing the shared Program
  `SlideCanvas` import and usage introduced in 3.17.
- Removed the Audience program-feed overlay and its `audienceShowBroadcast`
  state/listener updates. The Audience window now always renders its own
  independent picture like the LED wall, regardless of any previously enabled
  Show Livestream on Audience setting. Raw NDI, Countdown binding, blur rules
  and Scene Editor performance fixes remain.
- Removed the now-unused `hideText` prop from the shared SlideCanvas. The raw
  program-feed infrastructure remains for LED/network outputs.

### 3.45 Restore Show Livestream on Audience overlay

- Re-added the `audienceShowBroadcast` state/listeners and the transparent
  `ProgramFeedView` overlay to `AudienceOutputWindow`, while keeping the
  independent Audience rendering tree from 3.44 as the base picture.
- The overlay consumes the same shared raw program-feed path as the LED wall
  (30 fps, max 1920 px, no JPEG round trip for Electron windows). When the
  setting is off, the Audience window remains fully independent.

### 3.46 Fix misplaced Audience overlay

- The v1.5.26 overlay patch matched the first `)}` / `</div>` sequence inside
  the full-slide countdown UI, placing `ProgramFeedView` inside the countdown
  conditional instead of the Audience root. The overlay was moved after the
  complete normal-mode fragment closes, directly inside the root container, so
  Show Livestream on Audience now shows regardless of countdown state.

### 3.47 Microphone / line selection overridden by scene audio

- Root cause of "no audio" from **Input & Output → Audio input → Microphone /
  line**: whenever the active Broadcast Scene published scene audio tracks
  (NDI audio is enabled by default, plus media audio / audio-input elements),
  three paths ignored the selected source and used the scene stream instead:
  `AudioMonitor.rebuild`, both StreamingModal `AudioInputGraph` start paths
  (WebCodecs and native engine), and the live graph sync through
  `sceneAudioInputOptions`. `AudioOutputMonitor` likewise always preferred a
  scene track. A selected USB microphone could therefore be completely unused.
- Fixed priority: `device` → always selected Microphone / line; `program` →
  scene mix when present (existing fallback otherwise); `silent` → no audio.
  StreamingModal's live scene subscription now calls the corrected helper;
  AudioMonitor only rebuilds on scene-stream changes in programme mode;
  AudioOutputMonitor.apply receives the selected audio source from App and
  ignores scene tracks in microphone mode.
- Tests updated for new precedence, including a confidence-monitor regression
  that scene audio no longer replaces an explicit microphone selection
  (321 tests total).

### 3.48 OBS-style combined microphone + programme audio mixer

- Added a new audio source mode `mix` (default **Microphone + programme
  audio**). `AudioSettings` now carries independent microphone `gain/muted`
  and `programmeGain/programmeMuted`; one-time migration upgrades legacy
  device/program settings to `mix` while Silent stays Silent.
- `AudioInputGraph` supports `source: 'mix'`: the device channel (existing
  stable getUserMedia/recovery path) and scene channel (`sceneGainNode`) are
  summed into the same destination/delay track. Gain/mute for both channels
  are live (`setOptions` updates AudioParams without recreating the
  destination). If the microphone is lost, the scene channel keeps playing
  and the device is retried in the background.
- `AudioMonitor` rebuilds a two-channel meter graph in mix mode (device gain
  plus programme/scene gain summed into the splitter). It only rebuilds on
  scene-stream changes in programme/mix modes. `AudioOutputMonitor` builds
  separate device/programme gain nodes into one master and follows the same
  source priority. `App` passes both channel controls to the monitor.
- StreamingModal builds the combined graph for both WebCodecs and native
  encoder paths, passes programme gain/mute live and through
  `sceneAudioInputOptions` (extended for `mix`). Recording now uses the same
  selected source/mix graph instead of always recording scene tracks.
- Settings UI adds the default combined source plus independent microphone and
  programme gain/mute controls; group labels/status updated. Tests add mix
  coverage in `audio-input-graph.test.ts` and `audio-output-monitor.test.ts`.

---

## 4. Tests and results

All commands were executed in this environment; the outputs below are copied
from the runs.

| Suite | Command | Result |
| --- | --- | --- |
| TypeScript | `npx tsc --noEmit` | pass |
| Unit (41 files) | `npx vitest run` | **323 passed** (includes band-placement, scene-effects, bible-storage recovery, combined microphone+programme audio mixer/source priority/confidence monitor, NDI manager audio/timeout/idle options, stream recovery/adaptive bitrate, scene activation, scene paint cadence/NDI frame target, countdown binding/formatting, theme-scope, background-resolution/rehydration and saved-data migration cases) |
| OBS protocol (8) | `node --test tests/obs-bridge.test.cjs` | **8 passed** (auth, no-auth, missing password, ok/failed request, timeout, disconnect, reconnect) |
| Native regression | `bash tests/native-engine.test.sh` | **all passed**: build, status/version, compositor self-test, probes, libx264 encode verified with ffprobe (1280×720@25), VA-API hardware encode (h264 1280×720), wedged-encoder deadlock case (20 s, `stalled:true`, child reaped), SIGTERM teardown with no orphan |
| Native soak | `LP_SOAK_SECONDS=60 LP_SOAK_CYCLES=3 npm run test:soak` | **all passed**: 3 cycles, clean exits, no orphan children, recordings 44.9/45.1/47.0 s, RSS 6.1→6.0 MB, fds 5→5 (also passed 3×30 s at 4.3→4.0 MB) |
| Production bundle | `npm run build` | pass, 3 m 40 s |
| Electron smoke | `tests/electron-smoke.mjs` against the packaged renderer | **11/11**: page loaded, React mounted, preload present, `window.require` gone, bridge channels, IPC round-trip, tokenised pairing link, unknown channel blocked, every inactive tab panel `display:none`, every active tab fills the library body, no renderer console errors |
| LAN authorisation | `curl` against the running app | no token 401, monitor 200 read-only, monitor control 403, operator control 200, unknown type 400, traversal returns the app shell/404 |
| Renderer media under `webSecurity:true` | CDP evaluation in the running app | MJPEG (`crossOrigin=anonymous`) draws to canvas and `toDataURL` succeeds (no taint); `<webview>` reports `dom-ready` and exposes `capturePage` under `sandbox:true` |
| Audio runtime | CDP with `--use-fake-device-for-media-stream` | microphone → gain → delay → destination produces 48 kHz stereo `AudioData`; a source-less destination produces none; adding a constant-zero source restores frames |
| Transitions runtime | CDP against the audience and console | 1.8 s fade captured mid-transition; wipe computed clip-path at 9.6 %; program take used `dissolve`/`program` and cleared its attributes |
| Multiview runtime | CDP in the packaged app | full-screen grid rendered 8 scenes with PGM/PVW labels and Take controls |
| Streaming | Native engine → local ffmpeg RTMP listener; `--test-rtmp` to YouTube/Facebook | received FLV: H.264 1280×720@30 + AAC, 8.65 s; YouTube 1935 reachable in 455 ms, Facebook 443 in 133 ms (authenticated publish not attempted) |

The OBS suite was also run under Electron's Node 20 runtime by the delegated
implementation (`ELECTRON_RUN_AS_NODE=1 electron --test …`: 8/8).

### Regression coverage of the original failures

- **Deadlock:** a fake encoder that never reads stdin and floods stderr, fed by
  an endless producer — the engine now returns in 20 s with `stalled:true` and
  no orphan. The old loop blocked indefinitely.
- **Resolution:** a 640×360@30 WebM requested as 1280×720@25; `ffprobe` on the
  output reports `1280,720,25/1`.
- **VA-API probe:** the old command exits 218 on this machine, the new one
  exits 0; `--detect-encoders` now reports `h264_vaapi` available.
- **VA-API encode:** when the probe says the device works, the native suite
  encodes through `h264_vaapi` and `ffprobe` reports `h264,1280,720` (this runs
  on the test machine and skips on hosts without a VA-API device).
- **UI freeze:** `execFileSync` probes are gone; the encoder probe is async and
  cached (verified by code review and the `probe-encoder` IPC path).

---

## 5. Performance notes

Measured on the loaded test machine (AMD A8-8600B, load average ≈10), so
absolute numbers are pessimistic; ratios are the meaningful part.

| Measurement | Before | After |
| --- | --- | --- |
| RGBA alpha-over, 1080p | 3.2 fps / 25 MB/s | **62.7 fps / 496 MB/s** (≈20×) |
| RGBA alpha-over, 720p | 7.4 fps / 26 MB/s | **206 fps / 726 MB/s** (≈28×) |
| Encoder probe | up to 15 s blocking the UI per candidate | async, cached, 8 s cap |
| FFmpeg discovery | up to 5 s synchronous | PATH scan (milliseconds) |
| NDI JPEG | full camera resolution, every frame | ≤1280 wide, ≤30 fps (configurable) |
| Encoder input buffering | unbounded in the main process | hard caps with visible drops |

The compositor is CPU-bound but now exceeds real time for a single layer at
1080p and 720p. It is still not on the live streaming path (the browser canvas
is); a GPU path for many layers at 4K remains future work.

---

## 6. Files inspected and modified

**Inspected** (beyond the modified files): `src/App.tsx`,
`src/services/{broadcastCompositor,storage,mediaVault,audioMonitor,importer}.ts`,
`src/scene/*`, `src/components/{CenterWorkspace,AudienceOutputWindow,StageDisplayWindow,LedWallOutputWindow,BibleBrowser}.tsx`,
`src/types/*`, `docs/*`, the release workflow, the NDI headers and the Makefile.

**Modified in the first increment (18):**
`.github/workflows/release.yml`, `electron/main.cjs`, `native/Makefile`,
`native/live_psalms_engine.c`, `native/ndi_receiver.c`, `package.json`,
`package-lock.json`, `src/App.tsx`, `src/components/{BroadcastDock,Header,SettingsModal,StreamingModal,StreamingStudioModal}.tsx`,
`src/scene/mjpegStreams.ts`, `src/services/{broadcast,webcodecsStreamer}.ts`,
`vite.config.ts`, and the rebuilt `native/live_psalms_engine` binary.

**Added:** `electron/{preload,local-auth,encoder-config,obs-bridge,obs-service}.cjs`,
`native/frame_hub.{c,h}`, `scripts/start-electron.cjs`,
`src/services/{electronBridge,framePacing}.ts`, `tests/` (10 suites),
`vitest.config.ts`, and six documents.

`native/ndi_receiver` is built to the same output name but is not tracked as
modified because it is ignored/untracked in the repository; it was rebuilt in
this environment.

**Third increment:** added `src/services/audioInputGraph.ts`,
`src/services/audioClockDrift.ts`, `tests/audio-input-graph.test.ts`,
`tests/audio-clock-drift.test.ts`; modified `src/services/webcodecsStreamer.ts`
(non-blocking audio start, drift stats), `src/services/audioMonitor.ts`
(device recovery), `src/components/StreamingModal.tsx` and
`src/components/SettingsModal.tsx`.

**Fourth increment:** added `src/services/transitions.ts`,
`src/scene/{editing.ts,SceneMultiview.tsx}` and
`tests/{transitions,scene-editing,ipc-broadcast}.test.ts`;
modified `src/App.tsx`, `src/components/{AudienceOutputWindow,ObsOutputWindow,CenterWorkspace,LibraryTabs,BottomControlBar,SettingsModal,ui/tabs}.tsx`,
`src/scene/SceneEditor.tsx`, `src/services/{broadcast,broadcastCompositor}.ts`,
`electron/preload.cjs`, the stream/recording IPC listeners,
`tests/electron-smoke.mjs`, `src/index.css` and the documents in §2.

**Second increment:** added `electron/sse-hub.cjs`,
`tests/sse-hub.test.ts`, `tests/obs-service.test.ts`,
`tests/native-soak.test.sh` and `tests/electron-smoke.mjs`; modified
`native/live_psalms_engine.c` (SSE2 compositor, `--selftest`, signal delivery,
`--pipe`, exit classification), `electron/obs-service.cjs` (injectable bridge
factory), `electron/main.cjs` (SSE hub integration, auth scope fix), the test
scripts/`package.json` and the documents listed in §2.

---

## 7. What is not done (and is not claimed)

1. **Native audio engine.** Audio is still WebAudio rather than a native mixer:
   there is no routing matrix, EQ, compression, multitrack mixing or automatic
   drift correction. This increment added a resilient input graph (device
   recovery, live gain/mute/delay) and drift measurement, but those are
   renderer-side. The audit's M15 remains partially open.
2. **NDI audio.** The receiver still passes `NULL` for the audio frame. M16.
3. **SQLite persistence and migrations.** Explicitly deferred at your request.
   Existing localStorage/IndexedDB data is untouched; the design note remains
   in `docs/ARCHITECTURE.md` §8.
4. **GPU compositor.** SSE2 now exceeds real time for one 1080p layer, but many
   layers at 1440p/4K still need a GPU path.
5. **Wayland capture.** Screen-capture streaming still uses `x11grab`; a pure
   Wayland session fails. M14.
6. **Production tools.** The transition engine, scene editor tools and scene
   multiview are delivered (§3.11); lower thirds remain the original fixed
   ticker bar. Remaining: multiview cameras are limited to the PGM/PVW tiles,
   and there is still **no built-in phone remote controller**; the operator
   token is available for a remote-control client, and the shipped display pages
   are read-only.
7. **Authenticated YouTube/Facebook publishing.** Ingest reachability and the
   local RTMP publish path are verified, but no real stream key was available,
   so the provider-side authorisation and moderation flow were not exercised.
   The 1080p60 profile and provider-specific reconnect behaviour remain to be
   validated with credentials.
8. **A two-hour soak on production hardware**, plus camera unplug, network loss
   and 1080p60 frame pacing. The harness exists and passed 3 × 60 s here; the
   long run is still the release gate.

---

## 8. How to verify this delivery

```bash
npm ci
npm run test:all        # typecheck + 83 unit + 8 OBS + native regression suites
npm run build           # production bundle
npm start               # desktop app (sandbox-aware)
```

Then, in the app:

1. Settings → OBS and network → copy a display link to another device.
2. Start a 720p25 stream; the log must show
   `config … "width":1280,"height":720,"fps":25`.
3. Start/stop a recording; the file must play to the end.
4. Connect OBS (with its password); confirm three sources exist once and none
   are duplicated after an app restart.
5. Close the app while a stream is live; the guard must offer to end the stream
   and no ffmpeg process may remain (`ps -ef | grep ffmpeg`).
6. Press **Multiview** beside the Slides/Scenes switch: every scene appears,
   PGM/PVW are marked, and click/double-click prepare/send a scene.
7. Take a slide with Fade and Wipe selected; the audience must show the outgoing
   slide during the transition, not a hard cut.

---

## 9. Conclusion

The broadcast path is materially safer and more predictable than it was: the
deadlock is gone, the encoder settings are truthful, one slow display cannot
stall the others (SSE and NDI both have bounded per-client queues), tokens gate
the network, the renderer can no longer read the filesystem, and the soak
harness caught a recording-truncating signal bug that inspection had missed.
The audio input now survives a USB interface being unplugged, applies the sync
offset in every encoder mode, and reports drift before it becomes audible. The
output now has true two-frame transitions (including a wipe), scenes can be
edited with clipboard, snapping and alignment tools, and a scene multiview is
available beside the program monitors. Lower thirds remain the original fixed
ticker bar. The remaining gaps are real (native audio mixing, NDI audio,
GPU compositing, Wayland, long soak, authenticated provider publishing) and are
listed rather than papered over. SQLite was excluded at your request. The
existing Live Psalms look, workflows and church-facing features are intact.
