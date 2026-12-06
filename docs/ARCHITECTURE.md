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
| Broadcast compositor | `src/services/broadcastCompositor.ts` | 2D canvas render of a broadcast scene |
| WebCodecs | `src/services/{webcodecsStreamer,framePacing}.ts` | renderer-side H.264/AAC, pacing, drop policy |
| Storage | `src/services/{storage,mediaVault,broadcastStudioStorage}.ts` | localStorage documents, IndexedDB media |
| Audio | `src/services/audioMonitor*.ts` | device metering and monitoring (renderer) |

---

## 4. Media paths

### 4.1 Scene → RTMP (native path, Linux)

```
Canvas (broadcast scene, 2D compositor)
  → canvas.captureStream(fps) → MediaRecorder (VP8/VP9 + Opus in WebM)
  → IPC 'stream-data' chunks → bounded writer (8 MiB)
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
Canvas → VideoFrame (fixed CFR grid) → VideoEncoder (H.264 Annex-B)
        audio track → AudioEncoder (AAC ADTS)
  → IPC 'stream-video-chunk' / 'stream-audio-chunk'
  → loopback TCP listeners in main → ffmpeg muxes to FLV
```

Frame drops are decided in the renderer (`encodeQueueSize >= 3`), audio is
capped at 50 queued packets, and the socket writer keeps a last-resort cap.

### 4.3 Recording

`live_psalms_engine --record` receives the same WebM stream, writes a
fragmented MP4/MKV/FLV with an explicit `-f webm` input format. Main drains the
engine's stdout (the previous code did not, which could block the engine once
telemetry filled the 64 KiB pipe), bounds stdin, and escalates SIGINT→SIGKILL
on stop so the container trailer is written.

### 4.4 NDI input

`ndi_receiver --serve "Name"` loads the NDI runtime dynamically, receives
BGRX/UYVY, converts to RGB, optionally downscales to `--max-width` (default
1280), caps the publish rate at `--fps` (default 30), JPEG-encodes, and
publishes into a `frame_hub`. The renderer reads it like any MJPEG source
(`<img crossOrigin=anonymous>`), so preview, program and audience share one
decoded stream.

### 4.5 Compositor

`composite_rgba_over()` is the CPU alpha-over path used by the `--benchmark`
and `--pipe` diagnostics. It dispatches to an SSE2 implementation (four pixels
per iteration, 16-bit lanes, exact divide-by-255) with a scalar reference and
tail. `--selftest` proves the two produce the same image (maximum channel
difference 0 on the randomized suite). A GPU renderer is not implemented.

### 4.6 Audio input (renderer)

```
Scene audio tracks or microphone
  → AudioInputGraph: source → gain/mute → DelayNode → MediaStreamAudioDestination
  → stable destination track → AudioEncoder (AAC) in the WebCodecs path
```

The destination track is created once and never replaced. A device loss swaps
the source node and reconnects it to the same gain/delay/destination chain, so
the encoder continues without a stream restart. The MediaRecorder/native path
uses the same graph with `delayMs: 0` because the native engine applies
`adelay` to the encoded output. Gain and mute are applied live;
the A/V delay (0–5000 ms) matches the native engine's `adelay`. `audioMonitor`
meters the same class of input and rebuilds on `devicechange`/track end.
`AudioClockDrift` compares the audio packet clock with the wall clock and feeds
`audioDriftMs` to the diagnostics. A native mixer/routing/EQ chain is not
implemented; the native engine still receives one mixed AAC stream.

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
| WebCodecs video socket | 2 MiB | drop non-keyframes |
| WebCodecs audio socket | 512 KiB | drop |
| OBS requests | 5 s timeout each | reject, surface the request status |
| LAN `/api/broadcast` body | 512 KiB | HTTP 413 |
| LAN SSE per client | 1 MiB / 256 messages | coalesce by type, drop oldest non-critical, disconnect if authoritative state cannot fit |
| LAN SSE replay cache | 512 KiB / 64 entries | high-frequency frame types are never cached |

---

## 6. Lifecycle and failure isolation

- **Encoder start** is validated before a process exists. A failure returns a
  message to the dialog and leaves no child behind.
- **Encoder stop** is awaited: stdin EOF → SIGINT → SIGKILL, with a reaping
  wait and a structured `state:"ended"` event.
- **Renderer reload** does not stop the native encoder by itself; the encoder
  stops only when the explicit stop path runs or the app quits (the close guard
  warns while live).
- **OBS** reconnects with exponential backoff in the main process; provisioning
  is idempotent and never creates duplicate inputs.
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
