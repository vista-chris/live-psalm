# Live Psalms — Target Architecture

Status: **as built in this session**, with an explicit section (§10) on what is
still renderer-dependent and planned. The UI design is unchanged; this document
is about where code lives and who owns a live broadcast.

---

## 1. Principles

1. **The UI is not the broadcast.** A React re-render, a settings dialog or a
   renderer crash must not stop an encoder that is already publishing.
2. **Every queue is bounded.** Encoders, sockets and frame paths have a stated
   limit and a stated policy (block, drop frame, or disconnect the client).
3. **No unbounded synchronous work on the UI thread.** Probes, filesystem scans
   and process control are asynchronous or short.
4. **One owner per resource.** One OBS connection, one FFmpeg supervisor, one
   token authority, one frame hub implementation.
5. **Preserve the operator's visual language.** Neutral surfaces, state-only
   colour, shadcn/Radix primitives (`docs/design-system.md`).
6. **Fail loudly with a message the operator can act on.** No silent
   substitution of resolution, bitrate or encoder.

---

## 2. Process and thread topology

```
┌──────────────────────────────────────────────────────────────────────────┐
│ Electron main  (electron/main.cjs)                                      │
│                                                                          │
│  • window/display management        • IPC allowlist + sender validation  │
│  • ffmpeg/native child supervision  • LAN HTTP/SSE server + tokens       │
│  • OBS service (one connection)     • ffmpeg discovery + probes (async)  │
└───────┬───────────────────────┬───────────────────────┬──────────────────┘
        │ contextBridge IPC     │ child stdin/stdout    │ HTTP + SSE
        ▼                       ▼                       ▼
┌──────────────────┐   ┌────────────────────┐   ┌────────────────────────┐
│ Renderer         │   │ live_psalms_engine │   │ LAN clients            │
│ (sandboxed)      │   │  (C, one process)  │   │ · audience/stage/LED   │
│                  │   │                    │   │ · OBS browser source   │
│ React UI         │   │ poll() supervisor  │   │ · remote control       │
│ Scene compositor │   │ frame_hub threads  │   └────────────────────────┘
│ WebCodecs        │   │    │               │
│ MediaRecorder    │   │    └── ffmpeg child (own process group)
└────────┬─────────┘   └────────────────────┘
         │ getUserMedia / captureStream
         ▼
   Cameras, screens, microphones

┌────────────────────┐
│ ndi_receiver (C)   │  --serve "Source" --fps 30 --max-width 1280
│  NDI runtime (dl)  │  → frame_hub (per-client sender threads) → <img>
└────────────────────┘
```

Windows and macOS do not build the C engine today; they use the FFmpeg paths in
`electron/main.cjs`. NDI input is Linux-only. `docs/BUILD_AND_RELEASE.md` has
the matrix.

---

## 3. Module inventory

| Module | File | Owns |
| --- | --- | --- |
| Desktop lifecycle | `electron/main.cjs` | windows, displays, IPC, LAN server, child processes, OBS service |
| Preload bridge | `electron/preload.cjs` | the only renderer→main surface (allowlists) |
| LAN auth | `electron/local-auth.cjs` | roles, tokens, expiry, rate limits, broadcast allowlist |
| Encoder config | `electron/encoder-config.cjs` | resolution/fps/bitrate validation, FFmpeg argument tables |
| OBS protocol | `electron/obs-bridge.cjs` | RFC 6455 + OBS v5 client, auth, backoff, requests |
| OBS service | `electron/obs-service.cjs` | provisioning (no duplicates), slide push, persistence |
| Native engine | `native/live_psalms_engine.c` | device enumeration, encoder probing, FFmpeg supervision, recording, MJPEG bridge |
| Frame fan-out | `native/frame_hub.c` | bounded per-client MJPEG queues, latest-frame drop |
| NDI receiver | `native/ndi_receiver.c` | NDI discovery/receive, RGB conversion, downscale, fan-out |
| Operator state | `src/App.tsx` | service, songs, media, themes, live/preview |
| Broadcast bus | `src/services/broadcast.ts` | BroadcastChannel + IPC + SSE fan-out |
| Scene model | `src/scene/{types,store,sources,render,SceneCanvas}.ts` | source model, rendering, editor state |
| GPU compositor | `src/scene/gpuCompositor.ts` | WebGL2 linear-light layer compositor with cached Canvas2D content layers and Canvas2D fallback |
| Scene activation | `src/scene/sceneActivation.ts` | explicit visible-scene/element/source dependency graph across render surfaces |
| Broadcast compositor | `src/services/broadcastCompositor.ts` | 2D canvas render of a broadcast scene |
| WebCodecs | `src/services/{webcodecsStreamer,framePacing,mediaClock,audioClockDrift,broadcastManager,mediaTransportSender}.ts` | renderer-side H.264/AAC, common clock, pacing, recovery and error routing |
| Stream recovery | `src/services/streamRecovery.ts` | closed-loop adaptive bitrate controller and jittered reconnect backoff |
| Storage | `src/services/{storage,mediaVault,broadcastStudioStorage}.ts` | localStorage documents, IndexedDB media |
| Audio | `src/services/audioMonitor*.ts` | device metering and monitoring (renderer) |

---

## 4. Media paths

### 4.1 Scene → RTMP (native path, Linux)

```
Canvas (broadcast scene, 2D compositor)
  → canvas.captureStream(fps) → MediaRecorder (VP8/VP9 + Opus in WebM)
  → IPC invoke 'stream-data' (one packet in flight) → MediaTransport (8 MiB queue)
      → Node stream write() + 'drain' before the next acknowledgement
  → live_psalms_engine --stream-scene
      stdin → 4 MiB relay → ffmpeg (scaled/padded to the chosen WxH, CBR)
      stderr → parsed into JSON stats/log events (always drained)
  → RTMP/RTMPS
```

The engine validates the geometry, probes the requested encoder (hardware
first when `auto`), falls back to libx264 with a reason, and publishes an
`event:"config"` document describing what it actually started.

### 4.2 Scene → RTMP (WebCodecs path)

```
Canvas → VideoFrame (fixed CFR grid, encoder timestamp preserved) → VideoEncoder (H.264 Annex-B)
        audio track → AudioEncoder (AAC ADTS, timestamped on the session clock)
  → IPC invoke 'stream-video-chunk' / 'stream-audio-chunk' with timing { timestampUs, durationUs }
  → bounded MediaTransport lanes (video 4 MiB, audio 512 KiB; wait for 'drain')
  → main WebCodecsInput → MpegTsMuxer (PTS, PCR, PAT/PMT) → one MPEG-TS stream to ffmpeg stdin
  → ffmpeg: -c:v copy; audio → aresample=async=1[,adelay] → AAC; FLV/RTMP
```

Both encoders use one `MediaClock` origin. Video PTS is the encoder timestamp
minus that origin; it is never rebuilt from packet arrival. Audio timestamps
are anchored to the same origin, smoothed against the measured audio/wall
clock rate, and re-anchored to the current session time after a gap or
backwards jump. The resulting timestamps travel with the chunks through IPC
and into MPEG-TS PES packets, so FFmpeg does not invent timing with
`-use_wallclock_as_timestamps` or separate raw TCP sockets anymore.

Audio is clock-drift corrected and resampled by FFmpeg's
`aresample=async=1`; `adelay` applies the configured audio offset (0–5000 ms)
once, in the muxer. The renderer capture graph uses `delayMs: 0` for both
engine paths to avoid double-delaying audio. Video is copied as encoded by the
WebCodecs encoder, so an adaptive bitrate change is applied to the actual
selected encoder configuration and is not silently replaced by FFmpeg's
libx264.

Frame drops are decided in the renderer (`encodeQueueSize >= 3`), audio is
capped at 50 queued packets, and the renderer transport queues are bounded.
Under video congestion the renderer and transport switch to "awaiting
keyframe": queued/incoming non-keyframes are dropped, a keyframe is requested,
and normal frames resume only after the next IDR packet is accepted. Dropped
video frames also request an IDR for the next encoded frame. Any transport
overflow or unexpected input failure is reported as an explicit stream error.
Stop waits for the final encoder output, drains the MPEG-TS transport and
returns a finalization acknowledgement.

`WebCodecsStreamer` reports structured encoder errors to `BroadcastManager`.
Recoverable video/audio encoder errors are recreated (up to three attempts per
30 seconds); video recovery skips the missed CFR slots and requests a
keyframe. If recovery is exhausted, or the transport fails, the manager stops
the entire main session with the error text. The existing `stream-state`
error handler then stops local capture and runs the broadcast reconnect loop,
so video, audio and FFmpeg are never left running independently.

For WebCodecs, `streamRecovery.ts` supplies a closed-loop bitrate controller:
the 1-second telemetry callback evaluates transport queue pressure, latency,
dropped packets and keyframe-recovery state; congestion steps the live encoder
down via `WebCodecsStreamer.setBitrate`, and stable periods probe upward. The
last applied bitrate is retained across reconnects. Reconnect uses up to 20
jittered exponential-backoff attempts (1.7×, capped at 60 s) instead of five
attempts ending after about 31 seconds.

### 4.2a GPU/color-managed scene compositing and source activation

When WebGL2 is available, full-size `SceneCanvas` surfaces use
`GpuSceneCompositor`. Camera, capture, video-device, media and browser/NDI
layers are uploaded directly as textures and transformed/masked/blended in
linear light (`EXT_color_buffer_float` RGBA16F when available, RGBA8 linear
fallback target). Text, shapes, slides and nested scenes are rendered through
the existing `drawSceneElement` code into cached transparent layer canvases;
the GPU composites those too. The final pass converts linear light to sRGB.
Small multiview tiles stay on the Canvas2D path to limit WebGL contexts.
Setting `localStorage.live_psalms_disable_webgl_compositor='1'` forces the
Canvas2D fallback. HDR output is intentionally not enabled yet.

`SceneActivationGraph` registers each render surface's root scene and walks
only visible elements (plus visible nested scenes, with depth/cycle guards).
SceneCanvas's camera/media/browser/NDI/audio acquisition and media-audio mixing
are gated by the resulting active element ids, so hidden elements release
devices/streams and do not contribute audio. `activeSourceKeys` is the logical
source dependency set for diagnostics/tests.

### 4.3 Recording

`live_psalms_engine --record` receives the same WebM stream, writes a
fragmented MP4/MKV/FLV with an explicit `-f webm` input format. Main drains the
engine's stdout (the previous code did not, which could block the engine once
telemetry filled the 64 KiB pipe), routes stdin through a 16 MiB ordered
transport that waits for `drain`, and escalates SIGINT→SIGKILL on stop so the
container trailer is written. The renderer waits for the final MediaRecorder
chunk to receive its IPC acknowledgement before calling stop-recording.

### 4.3a FFmpeg supervisor shutdown

`native/live_psalms_engine.c` runs one non-blocking `poll()` supervisor for the
relay (our stdin → child stdin), FFmpeg stderr and child exit. It has three
independent watchdogs:

- **startup**: no bytes reach FFmpeg within 20 s (stderr output cannot suppress
  it);
- **input drain**: during expected shutdown, queued relay bytes get 8 s to
  reach FFmpeg before stdin may be closed;
- **process exit**: after FFmpeg stdin is closed, FFmpeg gets 8 s to exit (its
  continued logging does not reset this window).

An expected stop (producer EOF or SIGTERM/SIGINT to the engine) stops reading
new input, drains the relay, closes FFmpeg stdin to send a graceful EOF, and
waits for exit. It then escalates once to the child's process group: SIGINT,
2.5 s, SIGKILL, 2 s, then a bounded final reap attempt. The supervisor
distinguishes expected shutdown from a crash: exit codes other than 0/255 or
signals other than the SIGINT/SIGKILL it sent are errors; a forced SIGKILL is
reported with `forced:true`. Structured `state` events include exit code,
signal, `shutdownExpected`, `shutdownReason`, `forced`, `drainTimeout`,
`relayLost` and `exitWatchdog`.

All FFmpeg forks also join their own process group from the parent immediately
after `fork()`, closing the setpgid race; termination always targets that group
so nested children cannot be orphaned. Electron's native-session windows
(25 s EOF / 25 s terminate / 3 s kill) exceed the supervisor's worst-case
shutdown sequence (~22.5 s), so Electron never escalates while FFmpeg is still
draining/finalising.

### 4.4 NDI input

`ndi_receiver --serve "Name"` loads the NDI runtime dynamically, receives
BGRX/UYVY, converts to RGB, optionally downscales to `--max-width` (default
1280), caps the publish rate at `--fps` (default 30), JPEG-encodes, and
publishes into a `frame_hub`. The renderer reads it like any MJPEG source
(`<img crossOrigin=anonymous>`), so preview, program and audience share one
decoded stream.

`electron/ndi-receiver-manager.cjs` owns each receiver child process. It
shares one process per `ndi://` source key, counts references per owning
Electron `webContents`, and releases them on `mjpeg-stop`, renderer crash,
navigation or app quit. A stop before the receiver's `ready` event clears the
startup timer and terminates the child. NDI quality, frame rate, max width and
the OBS-style source options are passed when a receiver starts:
`--quality`, `--fps`, `--max-width`, `--bandwidth`
(`highest`/`lowest`/`audio_only`), `--behavior`
(`pause`/`keepalive`/`reset`), `--timeout` (`frame`/`clear3s`), `--av-sync`
(`source_timing`/`network`), optional `--framesync`,
`--hardware-acceleration`, `--fix-alpha-blending`,
`--latency-mode` (`normal`/`low`/`lowest`) and
`--enable-audio`/`--disable-audio`. Changing an NDI setting sends
`ndi-reconfigure` from the control window; the manager restarts active
receivers with the new arguments and emits a new ready URL, while paused
entries are dropped so the next acquire uses the new settings. Reset stops the
receiver after the last viewer leaves; Pause/Keepalive keep it alive (paused
state) for the next acquire. Keepalive keeps encoding even with no viewers,
while Pause uses the native idle skip. Timeout retention is handled by the
renderer's MJPEG stream registry; Bandwidth maps to the NDI SDK receive
bandwidth enumeration. Hardware acceleration is requested by sending the NDI
`<ndi_video_codec type="hardware"/>` metadata frame. Framesync uses
`framesync_create` plus `framesync_capture_audio_v2`/`framesync_capture_video`.
NDI audio is downmixed to stereo float PCM and relayed to the owning renderer
through the existing main-process event channel; `src/scene/ndiAudio.ts`
schedules it into the broadcast scene-audio mixer using the selected
source-timing/network mode. The receiver reports `timeout`/`resumed` JSON lines
when no video arrives for 3 seconds (and again when it resumes). Pause/Keepalive
entries are reaped after 2 minutes without viewers, and receiver names include
the source name. Discovery results are cached in main for 5 seconds. After a
crash or native source-disconnected error the
manager restarts it with exponential backoff (three attempts per 30-second
stability window), notifies renderer windows over `ndi-receiver-state`, and
publishes the new loopback URL when recovery succeeds. The native receiver
still polls NDI with no viewers but skips RGB conversion, downscaling and JPEG
encoding until a frame-hub client connects.

### 4.5 Compositor

`composite_rgba_over()` is the CPU alpha-over path used by the `--benchmark`
and `--pipe` diagnostics. It dispatches to an SSE2 implementation (four pixels
per iteration, 16-bit lanes, exact divide-by-255) with a scalar reference and
tail. `--selftest` proves the two produce the same image (maximum channel
difference 0 on the randomized suite). A GPU renderer is not implemented.

### 4.6 Audio input (renderer)

```
Scene audio tracks or microphone
  → AudioInputGraph: source → gain/mute → MediaStreamAudioDestination
  → stable destination track → AudioEncoder (AAC) in the WebCodecs path
```

The destination track is created once and never replaced. A device loss swaps
the source node and reconnects it to the same gain/destination chain, so the
encoder continues without a stream restart. Both encoder paths use
`delayMs: 0`: the native engine applies `adelay` to its encoded output and the
WebCodecs path's timestamped FFmpeg input applies `aresample=async=1` plus
`adelay` in the main process. Gain and mute are applied live. `audioMonitor`
meters the same class of input and rebuilds on `devicechange`/track end.
`AudioClockDrift` now exposes the smoothed clock offset/rate used by
`MediaClock` to map audio timestamps and drive audio resampling. A native
mixer/routing/EQ chain is not implemented; the native engine still receives
one mixed AAC stream.

### 4.7 MJPEG bridge

`live_psalms_engine --mjpeg-http URL…` pulls one upstream MJPEG camera and
re-serves it on a loopback `frame_hub`, so Preview, Program and the audience
output do not each open a TCP connection to the camera.

---

### 4.8 Program transitions

Slide changes are wrapped in Chromium's same-document View Transitions API
(`src/services/transitions.ts`). The browser snapshots the outgoing frame, the
state update runs inside `flushSync`, and the incoming snapshot animates in.
Six types are mapped to CSS keyframes: cut, fade (through black), dissolve,
wipe, slide and zoom. The audience window uses the document root; the operator
Program monitor carries `view-transition-name: lp-program`, so a Take animates
only that monitor. If the API is unavailable, a transition is already running,
or the type is a cut, the update is applied directly — the live path never
waits for an animation. Duration is clamped to 50–5000 ms.

The native engine receives the already-composed frames and has no transition
logic of its own; scene-material transitions in the legacy studio still use a
canvas snapshot crossfade.

### 4.9 Lower-third announcements

The Ticker library stores announcement text (title, subtitle, crawl message and
speed). Triggering one posts `LOWER_THIRD_TRIGGER`; the audience, OBS overlay and
broadcast compositor draw the same fixed lower-third crawl bar at the bottom of
the frame. The bar's colour, type and badge are not user-designed — the theme
still controls the projected slide, but the ticker bar keeps its neutral
dark/amber treatment.

### 4.10 Scene multiview

`src/scene/SceneMultiview.tsx` renders every `SceneDocument` through the real
`SceneCanvas`, including media, browser and nested scene sources. PGM and PVW
are marked, clicking prepares a scene and double-clicking (or Take) sends it to
broadcast. Cameras are acquired only for the PGM/PVW tiles so a wall of scenes
does not open duplicate device streams; the other tiles render the rest of the
scene. Escape closes the full-screen surface.

### 4.11 Broadcast diagnostics

`electron/broadcast-diagnostics.cjs` keeps one JSON record per broadcast
session and is driven by `BroadcastSessionRegistry` callbacks plus the registry's
emit wrapper in `main.cjs`. The record joins session/owner/encoder process IDs,
startup and readiness timestamps, actual encoder codec, negotiated MediaRecorder
MIME type, encoder queues, dropped frames/packets/bytes, transport queue/latency
figures, audio clock drift, A/V timestamp offset, bounded FFmpeg errors and
recording finalization status. `stream-stats` events carry a `diagnostics`
snapshot; `get-broadcast-diagnostics` returns recent records. The renderer's
`WebCodecsStats` is reported through `broadcast-diagnostics-report` and also
merged into `src/services/streamStatus.ts`, the shared monitoring store.
`electron/renderer-lifecycle.cjs` owns the actual main-process crash/reload
guards and releases a document's broadcast sessions and NDI receivers.

### 4.12 Scene audio routing

The active Broadcast `SceneCanvas` (`enableAudio`) owns a `SceneAudioMixer`:
enabled media elements and scene audio-input devices feed gain nodes into one
`MediaStreamAudioDestinationNode`. Preview/editor canvases stay silent. The
destination track is published through `sceneAudio.ts`; `StreamingModal`'s
`AudioInputGraph` selects it when present and falls back to the selected
microphone when no scene source is audible. The same stream feeds
`audioMonitor`, so the broadcast meters show what is on air. Volume/enable
changes only retarget gain nodes; they never recreate `MediaElementSourceNode`s.
`AudioInputGraph` tracks stream ownership and only stops microphone streams it
captured, because a new `MediaStream` wrapper often carries the same scene
destination track and stopping it would permanently silence the broadcast.

The confidence **Monitor** (`audioMonitorOut.ts`) follows the same scene track
when it is available and falls back to the selected microphone otherwise. It
never stops scene-owned tracks, only microphone streams it opened itself.

### 4.13 Bible passage presentations

The Bible browser exposes Old Testament, New Testament and **All books** tabs.
**Make presentation** on a selected chapter or verse builds the passage slides
through the normal Bible storage path and converts them with
`presentation/biblePresentation.ts`: one `PresentationSlide` per verse, each
with editable reference and Scripture text objects, in a normal
`PresentationDocument`. The document is saved to the presentation library and
opened in the standard Presentation Editor; it is not a separate slide type.

## 5. Bounded queues and backpressure

| Queue | Bound | Policy when full |
| --- | --- | --- |
| Engine stdin relay | 4 MiB | stop reading producer (pipe backpressure); keep draining stderr |
| `frame_hub` per client | 1 frame + 1 in flight | replace pending with newest, count a drop |
| `frame_hub` client send | 4 s per frame | disconnect that client |
| WebCodecs video | 3 frames queued | drop the frame, advance the CFR timestamp |
| WebCodecs audio | 50 packets | drop the audio packet |
| IPC stream writer | 8 MiB | drop and log (stream path) |
| Recording writer | 16 MiB | stop recording with an error (never corrupt silently) |
| WebCodecs video IPC lane | 4 MiB / 256 packets | drop non-keyframes until next IDR |
| WebCodecs audio IPC lane | 512 KiB / 1024 packets | fatal, no silent audio loss |
| WebCodecs MPEG-TS output | 8 MiB / 4096 packets | fatal, stop/reconnect the whole session |
| OBS requests | 5 s timeout each | reject, surface the request status |
| LAN `/api/broadcast` body | 512 KiB | HTTP 413 |
| LAN SSE per client | 1 MiB / 256 messages | coalesce by type, drop oldest non-critical, disconnect if authoritative state cannot fit |
| LAN SSE replay cache | 512 KiB / 64 entries | high-frequency frame types are never cached |

---

## 6. Lifecycle and failure isolation

- **Encoder start** is validated before a process exists. A failure returns a
  message to the dialog and leaves no child behind.
- **Encoder stop** is awaited: stdin EOF, drain, SIGINT → SIGKILL against the
  child process group, with a reaping wait. Normal expected shutdown emits
  `state:"ended"`; unexpected signals, nonzero exits and force-killed shutdown
  are classified as errors with exit/signal diagnostics.
- **Renderer reload** does not stop the native encoder by itself; the encoder
  stops only when the explicit stop path runs or the app quits (the close guard
  warns while live).
- **OBS** reconnects with exponential backoff in the main process; provisioning
  is idempotent and never creates duplicate inputs. Every successful reconnect
  clears the input cache, re-provisions and replays the last program state.
  Bridge listeners are removed on disconnect, pending connects are invalidated
  by a generation token, and the startup probe plus main/Vite defaults use the
  operator's configured WebSocket URL.
- **LAN clients** are independent: one stalled display cannot block others or
  the producer.
- **App restart** rotates LAN tokens, so a leaked link expires with the session.

---

## 7. Security model

| Boundary | Trust | Enforcement |
| --- | --- | --- |
| Renderer → main | semi-trusted (our code) | preload allowlist + `isTrustedSender` per handler |
| Renderer DOM → network | untrusted content possible | `contextIsolation`, `sandbox`, `webSecurity`, no Node, webview forced to http(s) |
| LAN client → app | untrusted | 256-bit role token, expiry, rate limit, message allowlist, body cap |
| App → OBS | local service | password over loopback WebSocket, stored `0600` in userData |
| App → encoder | local process | argv only (no shell), LUT path existence + quote check |
| Static files | untrusted request | confined to `dist/`, explicit containment check |

The Chromium OS sandbox is kept where the host allows it. The only fallback is
detected and logged (Ubuntu AppArmor restriction / non-setuid dev helper), and
`scripts/start-electron.cjs` is what adds `--no-sandbox` in that case.

---

## 8. Storage

Current: `localStorage` for songs/service/themes/settings (with versioned keys
such as `live_psalms_app_settings_v1`) and IndexedDB for media blobs.
`StorageService`/`BroadcastStudioStorage` are thin JSON document stores.

Target: SQLite for structured data (scenes, sources, presentations, songs,
Bible preferences, templates, broadcast profiles, schedules) with schema
migrations, plus filesystem media with references. This is **not implemented**;
`docs/MIGRATION.md` describes the path and the compatibility rule: existing
localStorage keys are read once, imported, and never destroyed.

---

## 9. Recommended folder structure (incremental)

```
electron/
  main.cjs                 shell + composition root
  preload.cjs              IPC allowlist
  local-auth.cjs           LAN sessions
  encoder-config.cjs       validated encoder settings
  obs-bridge.cjs           protocol
  obs-service.cjs          app-level OBS behaviour
  ipc/                     (next) split handlers by domain
  media/                   (next) stream/record controllers
native/
  live_psalms_engine.c     CLI entry + supervisor
  frame_hub.{c,h}          bounded fan-out
  ndi_receiver.c           NDI input
src/
  services/                bus, storage, streaming, bridge
  scene/                   model, renderer, editor
  components/              existing design system, unchanged
tests/                     vitest + node:test + native shell suite
docs/                      audit, architecture, protocol, build, migration
```

Splitting `electron/main.cjs` (2,300 lines) into `ipc/` and `media/` modules is
recommended next; it is deliberately deferred so this change set stays
reviewable.

---

## 10. What is still renderer-dependent (honest status)

- **Scene compositing and encoding run in the renderer** (canvas 2D +
  MediaRecorder/WebCodecs). The native engine encodes/muxes but does not own
  the scene graph or camera capture yet. A renderer crash therefore still stops
  the *input* to a stream; the encoder itself exits cleanly and reports why.
- **Audio** is WebAudio/microphone streams in the renderer. The input graph is
  now resilient (device recovery, live gain/mute/delay) and drift is measured,
  but there is still no native mixer, routing matrix, EQ, compression or
  automatic drift correction.
- **NDI audio** is not captured (`recv_capture_v2(..., NULL, …)`).
- **Persistence** is still localStorage/IndexedDB, not SQLite.
- **Preview/Program transitions** are renderer-side View Transitions snapshots;
  the native side has no transition engine or GPU compositor. The canvas scene
  compositor still uses a snapshot crossfade for scene takes.
- **Confidence monitor / stage display** are independent windows fed by the
  broadcast bus; they are not yet a separate render target in the engine.

These are the Stage 2–3 items of the plan; section 8 of `docs/AUDIT.md` gives
the priority order.

---

## 11. Roadmap mapping

| Stage | State |
| --- | --- |
| 1. Audit + stabilization | done (this session): engine deadlock, security, encoder validation, bounded queues, tests |
| 2. Native engine foundation | partial: supervisor, framing, fan-out, probes; IPC socket protocol still planned |
| 3. Broadcasting engine | partial: resolution/fps, encoder selection, recording reliability, NDI fan-out, resilient audio input and drift monitoring; native A/V mixer and NDI audio pending |
| 4. Scene production | partial: true preview/program transitions (incl. wipe), scene editor tools and multiview delivered; multi-select/grouping remain |
| 5. Church production features | existing features preserved; scheduling/automation/SQLite pending |
| 6. Optimization + release | build/CI/tests added; soak harness (`npm run test:soak`) and SSE/compositor backpressure done; two-hour runs and platform builds pending |
