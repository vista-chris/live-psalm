# Live Psalms — Codebase Audit

**Date:** 2026-12-05
**Scope:** the whole repository at `main` (`d009728`), with emphasis on the
broadcast path: native engine, NDI receiver, Electron main/preload, renderer
streaming, OBS integration, LAN server and persistence.
**Method:** every finding below was read in the source before it was recorded.
Where a runtime claim could be checked on this machine (Linux, ffmpeg 8.0.1,
4 cores, VA-API render node) it was checked, and the command/output is quoted.
Nothing in this document is inferred from the README or from filenames.

The audit is also the change log for this session: each finding carries a
**Status** (`fixed`, `partially fixed`, `open`) and the test that now covers it.

---

## 1. What the application is, as built

| Layer | Technology | Size at audit |
| --- | --- | --- |
| Desktop shell | Electron 32, `electron/main.cjs` | ~2,035 lines, single file |
| Renderer | React 18 + TypeScript 5.6, Vite 5, Tailwind 3.4, shadcn-style Radix primitives | ~42,000 lines across `src/` |
| Operator app | `src/App.tsx` owns service state | 2,858 lines |
| Scene model | `src/scene/*` (types, store, canvas renderer, editor) | ~3,000 lines |
| Broadcast bus | `BroadcastChannel` + IPC + SSE, `src/services/broadcast.ts` | 777 lines |
| Native engine | C, `native/live_psalms_engine.c` + `native/frame_hub.c` | 2,000+ lines |
| NDI input | C, dynamically loads the NDI runtime, MJPEG fan-out | 740 lines |
| Streaming | ffmpeg child process, WebCodecs in the renderer, MediaRecorder→WebM relay | 4 paths |
| Persistence | `localStorage` (songs, service, settings) + IndexedDB (media blobs) | no SQLite |
| Dev OBS bridge | Vite middleware in `vite.config.ts` | dev only |

The UI is a deliberate, documented design (`docs/design-system.md`: neutral
graphite, colour used only for program state). **The existing visual design and
workflow were preserved**; this session touched behaviour, not identity.

---

## 2. Executive summary

The application's feature surface is large and the operator UI is coherent, but
the broadcast path had the classic failure modes of a prototype that grew into
a production tool:

1. **A two-pipe deadlock** in the native engine supervisor could freeze a live
   stream whenever the encoder fell behind.
2. **The LAN output server was completely unauthenticated** on `0.0.0.0:8080`
   and accepted slide changes from any device on the network.
3. **The renderer ran with `nodeIntegration: true`, `contextIsolation: false`
   and `webSecurity: false`**, so any content in the app (including remote
   browser sources) had filesystem and process access.
4. **Encoder probing could hang forever** (`waitpid` without a timeout) or
   block the whole desktop for 15 s per candidate (`execFileSync`), and the
   VA-API probe could never succeed on a machine where VA-API works.
5. **The native engine ignored the selected output resolution** (`(void)res;`),
   so the UI could report 1080p while the encoder produced the source geometry.
6. **WebCodecs had unbounded encoder queues and no lifecycle**, which is a
   latency and memory failure that grows with every minute on air.
7. **The NDI receiver fan-out was serialised behind one mutex**, so one slow
   tablet stalled frame reception for everyone.
8. **OBS had three competing implementations**; the packaged app did not serve
   the server-side endpoints at all, and the dev bridge had no authentication.

Most of these are fixed in this session and covered by tests (section 7). The
remaining gaps are listed in section 8 — chiefly NDI audio, SQLite persistence
and the Wayland screen-capture path, none of which can be honestly claimed as
done.

---

## 3. Finding register

Severity is impact on a live service, not code aesthetics.

| ID | Severity | Area | Summary | Status |
| --- | --- | --- | --- | --- |
| C1 | Critical | Native engine | FFmpeg stdin write + stderr drain can deadlock the relay | fixed |
| C2 | Critical | Electron | LAN server unauthenticated, unrestricted CORS, bound to `0.0.0.0` | fixed |
| C3 | Critical | Electron | Renderer had Node integration, no context isolation, no web security | fixed |
| C4 | Critical | Recording | Native recorder stdout was never drained; stdin unbounded | fixed |
| C5 | High | Native engine | Selected resolution silently ignored | fixed |
| C6 | High | Native engine | Encoder probe can block forever; VA-API always "unavailable" | fixed |
| C7 | High | Electron | Synchronous encoder probes freeze the whole UI up to 15 s each | fixed |
| C8 | High | WebCodecs | Unbounded encoder/frame queues, no flush, restart races, wall-clock timestamps | fixed |
| C9 | High | NDI | One mutex serialises all clients; slow client stalls capture | fixed |
| C10 | High | NDI | Full-resolution JPEG encode per frame at camera rate | fixed |
| C11 | High | Streaming | `stopActiveStream` fire-and-forget; no SIGKILL escalation | fixed |
| C12 | High | Streaming | Encoder stdin writes ignored backpressure (unbounded buffering) | fixed |
| C13 | High | Electron | No IPC sender validation; webviews could call privileged IPC | fixed |
| C14 | High | OBS | Server bridge only in Vite; no auth; duplicate source creation | fixed |
| C15 | High | Native engine | Duplicate SIGINT delivery made FFmpeg hard-exit and truncated recordings | fixed |
| C17 | High | Native engine | Supervisor conflated expected stops with crashes, shared one progress deadline, signalled before draining, and had a setpgid race | fixed |
| C18 | High | WebCodecs | Timestamp-less H.264/AAC sockets forced wall-clock/arrival timing, FFmpeg re-encoded and masked encoder bitrate, and encoder failures did not recover or stop the session | fixed |
| C19 | High | NDI / OBS | NDI receiver startup refs, crashes, idle encoding and quality settings were unmanaged; OBS pending connects/listeners, reconnects, replay and configured endpoint were unreliable | fixed |
| C20 | Medium | Diagnostics / tests | Broadcast telemetry omitted process/session identities, queue/drop/latency/drift/AV-offset/error/finalization fields; recording failure could be reported as success; long-duration soak was outside the test workflow | fixed |
| H12 | High | IPC | Preload forwards payloads without Electron's event, but renderer listeners expected `(event, payload)`, so output windows ignored IPC broadcast commands and stream telemetry | fixed |
| M1 | Medium | Native engine | `libx264` claimed without checking ffmpeg; capability list lied | fixed |
| M2 | Medium | Native engine | Recording input format not declared; weak validation | fixed |
| M3 | Medium | Electron | `findFfmpegOnPath` spawned a process synchronously (5 s freeze) | fixed |
| M4 | Medium | Electron | Static file path not explicitly contained to `dist/` | fixed |
| M5 | Medium | Electron | Permission handler granted every permission to every origin | fixed |
| M6 | Medium | Electron | `/api/broadcast` body silently truncated at 256 KiB | fixed |
| M7 | Medium | OBS | Vite bridge accepted arbitrary WebSocket URLs (dev SSRF) | fixed |
| M8 | Medium | Renderer | SSE/POST had no token concept; LAN links had no pairing | fixed |
| M9 | Medium | Native engine | MJPEG fan-out used a producer-blocking loop | fixed |
| M10 | Medium | Recording | Stop did not wait for the muxer to finalise the file | fixed |
| M11 | Medium | NDI | Finder failure reported as "source not found" | fixed |
| M12 | Medium | Build | No automated tests of any kind | fixed |
| M13 | Medium | Persistence | No schema, migrations, validation or backup verification | open |
| M14 | Medium | Capture | Screen-capture streaming uses `x11grab`; Wayland unsupported | open |
| M15 | Medium | Audio | No native audio engine, routing, delay compensation or mixer | partially fixed (delay, device recovery, clock-drift monitoring; native mixer/routing/EQ open) |
| M16 | Medium | NDI | No NDI audio capture | open |
| M17 | Medium | SSE | Unbounded SSE client list / buffered writes | fixed |
| M18 | Medium | Streaming | "Direct copy" mode is effectively unusable (H.264-in-WebM) | open |
| M19 | Medium | Native engine | RGBA compositor did three integer divisions per pixel: 3.2 fps at 1080p | fixed (SSE2: 62.7 fps at 1080p) |
| M20 | Medium | Native engine | `--pipe` used a blocking stdin write and an unbounded `waitpid` | fixed |
| M21 | Medium | Library UI | Inactive Bible tab's `flex` class overrode `hidden`, so a hidden panel occupied layout and halved every library pane | fixed |
| M22 | Medium | Projection | Program transitions animated only the incoming slide; wipe was missing and fade/dissolve were indistinguishable | fixed (true A/B snapshots, six types) |
| L1 | Low | Native engine | `-O3` build with no debug info | fixed |
| L2 | Low | Docs | `scene-architecture.md` still describes a proposal | open |
| L3 | Low | CORS | `onHeadersReceived` injects `Access-Control-Allow-Origin: *` for private IPs | open (documented) |

---

## 4. Critical findings

### C1 — Two-pipe deadlock in the FFmpeg supervisor

**File:** `native/live_psalms_engine.c`, old `supervise_ffmpeg_process()`.
**Condition:** the encoder stops consuming stdin (slow x264, congested RTMP
socket, full muxing queue) while it is also producing stderr output.

The old loop did this:

1. `select()` on stdin and the child's stderr.
2. read up to 256 KiB from stdin, then `write_exact(child_stdin_fd, …)` — a
   **blocking** write.
3. only then read stderr.

When the child's stdin pipe is full, step 2 blocks. The child keeps writing
stderr; when *its* stderr pipe is full it blocks too. Neither side can make
progress: the broadcast freezes, `SIGINT` cannot be processed because the loop
is inside `write()`, and the only recovery is killing the app.

**Fix:** `supervise_ffmpeg_process()` is now one `poll()` loop over three
descriptors with a bounded relay buffer (`RELAY_BUFFER_BYTES`, 4 MiB):

- stdin is read only while the relay has room; when it is full the producer
  sees ordinary pipe backpressure and stderr keeps draining;
- child stdin is `O_NONBLOCK` and written only when `POLLOUT`;
- startup and stall detection have deadlines (20 s), and shutdown escalates
  SIGINT → SIGKILL with a reaping wait at each step;
- the child is placed in its own process group (`setpgid`) and terminated with
  `kill(-pid, …)`, so a nested `sleep`/helper cannot be orphaned;
- every phase reports structured telemetry (`config`, `state`, `stats`,
  backpressure logs) and the exit reason.

**Verification:** `tests/native-engine.test.sh` runs a deliberately wedged
encoder that never reads stdin and floods stderr, with a producer (`yes`) that
never stops. Result on this machine:

```
engine returned without hanging (20s)
stall detected within the bounded timeout
stall is reported as an error        {"stalled":true, …}
backpressure is logged
wedged encoder was reaped
```

Before the fix this case blocked indefinitely.

### C2 — Unauthenticated LAN server

**File:** `electron/main.cjs`, `startLocalNetworkServer()`.

The server listened on `0.0.0.0:8080`, answered every request with
`Access-Control-Allow-Origin: *`, and:

- `GET /api/events` streamed the live slide, stage notes and announcements to
  anyone;
- `POST /api/broadcast` forwarded **any** message to all windows and SSE
  clients — including `LIVE_SLIDE_CHANGE`, `EMERGENCY_STATE_CHANGE` and
  `MEDIA_CMD_PLAY`.

Any phone on the venue Wi-Fi could take over the projector. The body limit was
also a silent truncation (`if (body.length < 256 * 1024) body += …`), which
turns an oversized payload into invalid JSON rather than an error.

**Fix:** `electron/local-auth.cjs` issues 256-bit role tokens (`monitor`,
`operator`, `admin`) that expire after 24 h and rotate when the app restarts.
Every `/api/*` request must present `X-LP-Token` (or `?token=` for
`EventSource`); `/api/broadcast` additionally requires `operator`, a per-IP
rate limit and a message-type allowlist (`BROADCAST_MESSAGE_ROLES`). Bodies are
capped at 512 KiB with a proper `413`, and the static path is confined to
`dist/`.

**Verification:** `tests/local-auth.test.ts` (role hierarchy, expiry, rotation,
revocation, rate limits, token extraction, message roles). 14 tests.

### C3 — Renderer had full Node privileges

**File:** `electron/main.cjs`, `createMainWindow()` and
`createOutputDisplayWindow()` set `nodeIntegration: true`,
`contextIsolation: false`, `webSecurity: false`, and a `setWindowOpenHandler`
that allowed arbitrary popup windows with the same privileges.

**Impact:** remote content in a browser-source `<webview>`, or any injected
script, could `require('fs')` and read or write anything the user can. The
same window also rendered all output displays.

**Fix:**

- `electron/preload.cjs` exposes exactly one object, `window.livePsalms.ipc`,
  with explicit allowlists for send/invoke/receive channels; it runs with
  `sandbox: true` and has no Node runtime.
- Every window now uses `contextIsolation: true`, `nodeIntegration: false`,
  `sandbox: true`, `webSecurity: true`, `allowRunningInsecureContent: false`.
- `window.open` is denied; external `http(s)` links go to the OS browser.
- `will-navigate` and `will-attach-webview` are guarded; webviews are forced
  into `http(s)` with node/preload removed.
- Every IPC handler validates the sender frame (`isTrustedSender`) through
  `registerHandle`/`registerOn`.
- The renderer's eight `window.require('electron')` call sites were migrated
  to `src/services/electronBridge.ts`.

**Verification:** `npm run build` (typecheck + bundle) and an Electron smoke
run (section 7).

---

## 5. High findings

### C4 — Native recorder stdout was never drained

**File:** `electron/main.cjs`, `start-recording()`.

`activeRecordProcess` was spawned with piped stdout, but nothing read it. The
engine writes JSON telemetry (`connecting`, `state`, `stats`, `log`) to stdout;
the recording path writes a `stats` event on every FFmpeg progress report. Once
the 64 KiB pipe filled, the engine's next `printf` blocked, which stopped its
supervision loop, which stopped reading the renderer's chunks, and the
recording froze with no error. The same path also wrote renderer chunks to
stdin without respecting backpressure.

**Fix:** stdout is parsed and discarded (state errors are kept), stderr keeps a
2 KiB tail for the completion message, `writeEncoderChunk()` enforces a 16 MiB
ceiling, `stop-recording` waits for the muxer trailer with SIGINT/SIGKILL
escalation, and `recording-ended` carries the exit code and error text.

**Verification:** code path reviewed; the bounded-writer behaviour is shared
with the stream path. A full 2-hour recording test is still open (section 8).

### C5 — Output resolution was ignored

`cmd_stream_scene()` parsed `res` and then wrote `(void)res;`. The ffmpeg
command had no scale/pad filter unless a LUT was supplied, so a 640×360 scene
sent as "1920×1080" produced a 640×360 stream while the UI said 1080p.

**Fix:** the engine validates `WxH` (even, 320×180 … 7680×4320), builds
`scale=…pad=…setsar=1,fps=…` (plus `format=nv12,hwupload` for VA-API), and
emits an `event:"config"` document with the encoder, geometry and filter it
actually applied. Frame rate and bitrate are validated instead of clamped.

**Verification:** the native test encodes a 640×360@30 WebM as
`1280x720 25` and asserts with `ffprobe`:

```
{"event":"config",…,"width":1280,"height":720,"fps":25,…}
file is actually 1280x720 at 25 fps
```

### C6 — Encoder probing hangs or lies

Old code:

```c
if (!encoder || strcmp(encoder, "libx264") == 0) return 1;   /* no ffmpeg check */
…
pid_t pid = fork(); … waitpid(pid, &status, 0);              /* no timeout */
…
"-f","lavfi","-i","color=…","-c:v","h264_vaapi"               /* no device/hwupload */
```

- A broken GPU driver makes `waitpid` block forever; the UI waits on JSON that
  never arrives.
- `h264_vaapi` needs `-vaapi_device` and a `format=nv12,hwupload` chain before
  the encoder, otherwise it always fails. On this machine the old command exits
  **218** and the corrected command exits **0**:

```
old_style_exit=218
new_style_exit=0
```

**Fix:** `probe_encoder()` runs a real encode with a hard timeout, kills the
process group on expiry, and returns a human-readable reason. VA-API locates a
render node first and uploads frames. `--detect-encoders` returns
`encoderDetails[]` with `available`, `tested`, `hardware`, `reason`, the ffmpeg
version, and the supported resolution/fps sets.

**Verification:** native test asserts libx264 available, unavailable hardware
has a reason, and detection lists per-encoder detail. On this machine the new
detector correctly reports `h264_vaapi` available (the old code could not).

### C7 — Synchronous probes froze the UI

`encoderUsable()` used `execFileSync(..., { timeout: 15000 })` and was called
inside the `start-stream` IPC handler, up to four times (explicit encoder plus
three `auto` candidates): the main process — and therefore every window — could
block for a minute. `findFfmpegOnPath()` had the same problem with a 5 s
`where/which` subprocess.

**Fix:** both are asynchronous now; the encoder probe is cached for 5 minutes,
uses an 8 s timeout and reports through a callback. PATH is scanned directly
with `fs.stat` instead of spawning a shell utility.

### C8 — WebCodecs lifecycle and queues

`src/services/webcodecsStreamer.ts` at audit:

- `setInterval(() => encodeFrame(), 1000/fps)` with no queue check;
- `new VideoFrame(canvas)` from a canvas that may have been resized;
- timestamps from `performance.now()` (no CFR grid, no duration);
- `stop()` synchronously closed the encoder without `flush()`, then nulled the
  canvas; a restart could race the previous timer;
- the scratch canvas was only created when the canvas size happened to differ
  at `start()`.

**Fix:** a session generation counter, one session at a time, a fixed-size
scratch canvas for every frame, `encodeQueueSize`-based frame dropping,
keyframes every two seconds of stream time (not wall time), exact
`timestamp`/`duration` on a CFR grid, audio queue caps, an awaitable
`stop()` that flushes with a timeout, and live `onStats`.

**Verification:** `tests/frame-pacing.test.ts` covers the grid, drift-free
timestamps across dropped frames, the drop threshold and keyframe cadence
(9 tests).

### C9/C10 — NDI fan-out and JPEG cost

`native/ndi_receiver.c` held `hub->mu` while `send_nonblock_all()` retried each
client for up to 50 ms, and encoded a full-resolution JPEG for every received
frame (up to 60 per second). One tablet that stopped reading could stall the
NDI receive loop until the NDI runtime's queue overflowed.

**Fix:** the fan-out is now `native/frame_hub.c`, shared with the engine's
`--mjpeg-http` bridge. Each client has its own sender thread, a single
"newest frame" slot (dropping older frames under congestion) and a 4 s send
deadline; the producer only swaps a pointer. The receiver accepts `--fps` (cap)
and `--max-width` (default 1280) and downscales with bilinear sampling before
JPEG encoding.

**Verification:** manual hub test — a stalled client connected while a fast
client received 74 frames in 2.5 s with no producer stall; `ndi_receiver`
builds and reports a missing NDI runtime cleanly. NDI audio remains **open**
(see section 8).

### C11/C12 — Stop and backpressure in the Electron encoder path

- `stopActiveStream()` sent `SIGINT` and immediately dropped the reference: a
  wedged encoder could outlive the app and keep the RTMP key open.
- `stream-data`, `stream-video-chunk` and `recording-data` wrote to stdin
  without respecting the write result, so a slow encoder buffered in the main
  process without limit.

**Fix:** `stopActiveStream()` is awaitable and escalates SIGINT → SIGKILL with
a reaping wait; `stop-stream` and `stop-recording` await it. Media now flows
through `electron/media-transport.cjs` (main) and
`src/services/mediaTransportSender.ts` (renderer): one packet in flight per
lane, bounded byte/packet queues, Node `write()` + `'drain'` backpressure,
readiness gates, explicit overflow/disconnect errors and keyframe recovery
for WebCodecs video. Stream/recording stop waits for final MediaRecorder and
encoder output, drains the transports, and returns a media finalization
acknowledgement before closing the encoder input.

Tests: `tests/media-transport.test.ts` (queue overflow, slow consumer, drain
ordering, disconnect, video IDR recovery, readiness, shutdown),
`tests/media-transport-sender.test.ts` (one in-flight ordering, WebM overflow,
keyframe gating, receiver drops, rejection) and the transport-finalization
cases in `tests/broadcast-session.test.ts`.

### C13 — IPC had no sender validation

Any frame with `nodeIntegration` could call `ipcRenderer.invoke` on every
channel, and `broadcast-payload` from a webview would be relayed to all
windows. **Fix:** `registerHandle`/`registerOn` reject untrusted frames based
on `event.senderFrame.url`; the preload allowlists channels; webviews cannot
reach the bridge.

### C14 — OBS: three implementations, none complete

At audit:

- `vite.config.ts` contained the only *server-side* OBS client. It sent
  `Identify` **without** the challenge response, so authentication-enabled OBS
  refused it; it ignored `requestStatus`, created six text inputs
  unconditionally (both `text_ft2` and `text_gdiplus`, three names each) on
  every connect, and had no reconnection.
- `electron/main.cjs` served **none** of `/api/obs/connect`, `/api/obs/sync`
  or `/api/obs/info` (verified by grep), so the packaged app could not use
  them.
- `src/services/broadcast.ts` had a *third* client in the renderer with its own
  auth, competing with the server bridge.

**Fix:**

- `electron/obs-bridge.cjs` — dependency-free RFC 6455 + OBS v5 client:
  challenge/response auth, request correlation and status validation,
  per-request timeouts, exponential backoff with jitter, clean teardown.
- `electron/obs-service.cjs` — one service used by **both** the Electron main
  process and the Vite dev middleware: it provisions with `GetInputList` (so
  existing sources are never duplicated), reuses an existing browser source,
  and pushes text updates only to inputs that exist.
- `electron/main.cjs` now serves `/api/obs/{connect,disconnect,sync,info}` and
  IPC `obs-connect/obs-disconnect/obs-sync/get-obs-status`. The renderer uses
  IPC in the desktop app and the HTTP bridge only in a browser.
- `vite.config.ts` keeps a thin middleware that calls the same service.

**Verification:** `tests/obs-bridge.test.cjs` — 8 node:test cases against a fake
OBS server on 127.0.0.1 (no password, password challenge, missing password,
request success/failure, timeout, disconnect, reconnect). All pass, including
under Electron's Node 20.

---

### C15 — Duplicate SIGINT delivery truncated recordings

**File:** `native/live_psalms_engine.c`, `handle_sigterm()` and the supervisor.

Found by the new soak harness, not by inspection. On a user stop the engine
sent SIGINT to both the child's process group **and** the pid in the signal
handler, then the supervisor sent the same pair again. FFmpeg received four
signals and printed:

```
Received > 3 system signals, hard exiting
```

It exited without writing the FLV trailer/metadata. The output file was
21,495,808 bytes (video data was there) but `ffprobe` reported duration
`0.000000`; sometimes the partial file was still readable, which is why the
failure was intermittent and why a normal test had passed.

**Fix:** one helper delivers a single signal to the process group, falling back
to the pid only when the group does not exist yet (the setpgid race). During
supervised FFmpeg the handler only records the stop request; the supervisor
sends exactly one SIGINT as part of its drain/EOF/exit shutdown. The parent now
also joins the child's process group immediately after `fork()`, narrowing that
race to the child's own `setpgid` call.

**Verification:** a 22 s cycle now ends with `Exiting normally, received signal
2`, exit 0, and `ffprobe` duration 17.669 s; the 3 × 60 s soak passes with
recordings of 44.9 / 45.1 / 47.0 s and flat RSS.

### C17 — Native supervisor failure classification and shutdown

The supervisor's old shutdown path used one `last_progress` timestamp for
startup, backpressure, EOF drain and child exit, suppressed the startup
watchdog whenever FFmpeg wrote anything to stderr, and sent SIGINT immediately
from the signal handler. A stop could therefore cut off queued relay bytes
before stdin was closed, while a child terminated by an unexpected signal (or
by a nonzero crash code) during an operator stop was treated as success. The
child was also only placed in its own process group inside the child, leaving
a window where the parent's `kill(-pid)` fell back to the pid.

**Fix:** the supervisor now has independent startup, input-drain and
process-exit watchdogs and an explicit shutdown sequence:

1. expected stop (producer EOF or deferred SIGTERM/SIGINT) stops new input and
   drains the bounded relay;
2. FFmpeg stdin is closed only after the relay is empty, then the supervisor
   waits for FFmpeg to exit;
3. escalation targets the process group with SIGINT → SIGKILL and a bounded
   final reap; parent and child both establish the group immediately after
   `fork()`.

Exit classification distinguishes expected shutdown from unexpected
termination: exit 0 or 255 after the supervisor's SIGINT is expected; an
unexpected signal, another nonzero exit code, a failed reap, a poll error or an
unexpectedly closed child stdin is an error. Forced SIGKILL is reported as an
error with `forced:true`; all state events carry exit code, signal,
`shutdownExpected`, `shutdownReason`, `drainTimeout`, `relayLost` and
`exitWatchdog`. Electron's native-engine stop windows were raised to 25 s /
25 s / 3 s, above the native worst-case shutdown sequence.

**Verification:** `tests/native-supervisor.test.sh` covers normal termination
(stream and recording), FFmpeg crash, OOM/unexpected signal, stalled input,
closed stdin with a live child, queued media during shutdown, and forced
termination. It uses deterministic fake encoders; the real FFmpeg path remains
covered by `tests/native-engine.test.sh`.

### C18 — WebCodecs timing, drift, encoder validation and recovery

The old WebCodecs path encoded timestamps in the renderer and then threw them
away: raw H.264 and ADTS went over two loopback sockets with no timing, FFmpeg
used `-use_wallclock_as_timestamps 1` for video and sample counts for audio,
and it re-encoded the video with libx264. Audio delay was applied only in the
capture graph, `setBitrate` blindly reconfigured a guessed config, and an
encoder error merely logged a message while the rest of the session kept
running (audio failure could leave a video-only stream on air).

**Fix:** the renderer carries original video timestamps and mapped audio
timestamps through `MediaClock` (one session origin, smoothed drift,
discontinuity re-anchor) and acknowledged IPC; main muxes the chunks into one
MPEG-TS stream with PTS/PCR/PAT/PMT and sends it to FFmpeg stdin. FFmpeg copies
the H.264 as encoded and re-encodes AAC through
`aresample=async=1[,adelay]`; the configured audio delay moves to that FFmpeg
stage and the capture graph uses zero delay. `setBitrate` validates via
`VideoEncoder.isConfigSupported` against the actual resolved config before
reconfiguring. Transient video/audio encoder failures are recreated from the
stored config (three attempts per 30 s) and request a keyframe; missed video
slots are skipped. Structured errors go to `BroadcastManager`, whose fatal
path stops the entire main session so `stream-state` drives the reconnect
loop.

**Verification:** `tests/media-clock.test.ts`, `tests/webcodecs-muxer.test.ts`,
`tests/webcodecs-streamer-recovery.test.ts`, `tests/broadcast-manager.test.ts`
plus `tests/webcodecs-ffmpeg-sync.test.ts`, which uses real FFmpeg-generated
flash/beep markers and measures the decoded A/V offset for normal timing,
500 ms delay, 1 % audio-clock drift and a 0.5 s timestamp discontinuity.

### C19 — NDI receiver lifecycle and OBS reconnection reliability

`ndi_receiver` children were only entered in the main map after `ready`: a
second acquire during startup spawned a duplicate, a stop before readiness had
nothing to clean up, a crash after readiness was silent, quality options were
never passed, and the receiver converted/scaled/JPEG-encoded frames even with
no viewers. OBS `pendingConnect` could remain assigned after a thrown
handshake or outlive a manual disconnect; bridge event listeners were not
removed deterministically; the bridge's automatic reconnect only updated the
state string (no re-provision or program replay); and the startup probe and
dev server forced localhost:4455 instead of `ObsService.url`. App quit did not
wait for the OBS WebSocket to disconnect.

**Fix:** added `electron/ndi-receiver-manager.cjs` with per-source manager
entries, per-`webContents` ownership/refcounts, startup and recovery timers,
crash detection (including the native source-disconnected line), bounded
exponential recovery, renderer state notifications and configured quality/fps/
max-width args. Main releases owners on window destruction/navigation/renderer
loss and shuts down all NDI receivers on quit; the renderer remounts its image
from the recovered URL. `ndi_receiver.c` skips RGB conversion, scaling and JPEG
encoding while its hub has zero clients. `ObsService` now uses a connect
generation, clears pending state in `finally`, detaches listeners before
reattaching, re-provisions and replays the latest program payload on bridge
auto-reconnect, and uses the saved endpoint in the main probe, IPC defaults
and Vite middleware. The before-quit sequence disconnects OBS before exit.

**Verification:** `tests/ndi-receiver-manager.test.ts` (8 cases: shared
startup/refcounts, quality args, stop before ready, startup failure, owner
release, crash detection/recovery, source-disconnected handling, bounded
recovery and shutdown) and `tests/obs-service.test.ts` (22 cases including
failed/thrown handshake, pending-state clearing, listener counts, automatic
reconnect re-provision/replay, configured endpoint and shutdown). The existing
OBS protocol tests still cover real socket failure, disconnect and reconnect.

### C20 — Broadcast diagnostics and test workflow

Broadcast telemetry was split between ffmpeg progress numbers in the renderer
store and optional WebCodecs counters that were never connected to it. There
was no per-session record of process IDs, startup/readiness timing, encoder
queues, transport latency, dropped packets/bytes, audio drift, A/V offset,
FFmpeg errors, codec/MIME or recording finalization; a non-zero encoder exit
during stop could still return `success:true`; and the long native soak script
was not part of `test:all` or CI.

**Fix:** added `electron/broadcast-diagnostics.cjs` on the actual
`BroadcastSessionRegistry` callbacks/emit wrapper in `main.cjs`. It records
session/process IDs and timings, enriches `stream-stats` with snapshots, and
exposes recent records via `get-broadcast-diagnostics`. Renderer reports over
`broadcast-diagnostics-report` carry `WebCodecsStats` (including new audio
queue/AV-sync fields from `MediaClock`), sender queue/drop/ack-latency stats,
and negotiated MediaRecorder MIME. `WebCodecsStats` is also merged into the
active `streamStatus` monitoring store. `recording-ended` and session stop
results now report `success:false` with the error. Renderer crash/reload hooks
live in `electron/renderer-lifecycle.cjs`, exercised by tests and still
attached by main. The native soak is now in `test:all` and the Ubuntu CI job.

**Verification:** `tests/broadcast-diagnostics.test.ts` (6), `tests/renderer-lifecycle.test.ts`
(4), `tests/stream-status.test.ts` (2), plus expanded `broadcast-session`,
`media-clock`, and `media-transport-sender` tests; full `vitest run`: 320 tests
in 41 files passed. Native/soak commands require the Linux toolchain and were
not run on this Windows host this phase; the existing native suites and new
CI soak step run them on Ubuntu.

### H12 — IPC payloads were dropped by every output listener

**Files:** `electron/preload.cjs`, `src/services/broadcast.ts`,
`StreamingModal.tsx`, `StreamingStudioModal.tsx`, `BroadcastDock.tsx`.

The security refactor moved the renderer onto a preload bridge. Its `on()`
wrapper deliberately strips Electron's event object and calls
`listener(...payloadArgs)`, but the renderer listeners were written for the old
`ipcRenderer.on` shape and read the payload from their **second** argument:

```ts
ipcHandler = (_evt, data) => { if (data) dispatchOnce(data); };
```

`data` was always `undefined`, so output windows and stream panels ignored every
IPC message. They appeared to work only because `BroadcastService` also mirrors
non-high-frequency messages through `localStorage` and `BroadcastChannel`; the
stream telemetry and `recording-ended` events had no fallback and never updated
the UI.

**Fix:** all listeners take the payload directly (`(data) => …`, `(stats) => …`,
`(msg) => …`), and the preload comment records the contract. The channels stay
allow-listed.

**Verification:** an IPC `LIVE_SLIDE_CHANGE` now changes the audience and starts
its view transition; the raw listener count and the rendered slide agree.

## 6. Medium and low findings (short form)

| ID | Evidence | Disposition |
| --- | --- | --- |
| M1 | `capabilities` advertised `stream-webcodecs` but no C command exists | capability list corrected |
| M2 | `cmd_record` did not declare `-f webm`, so ffmpeg had to probe a pipe | `-f webm`, `-progress`, validated geometry |
| M3 | `findFfmpegOnPath` used `execFileSync` (5 s) | replaced with PATH scan |
| M4 | static path joined `dist` with the raw pathname | explicit `path.relative` containment |
| M5 | `setPermissionRequestHandler` returned `true` for every branch; check handler returned `true` | app-origin + capability allowlist |
| M6 | `/api/broadcast` truncated bodies at 256 KiB | 512 KiB cap with `413` |
| M7 | dev `/api/obs/connect` accepted any `ws://` URL, rewriting only `192.168.*` | same loopback policy as production; password forwarded once |
| M8 | LAN links in Settings had no token; `EventSource` had no header path | token in URL, `X-LP-Token` on POST, pairing links + rotate button |
| M9 | MJPEG fan-out sent under a producer-held mutex | `frame_hub` per-client queues |
| M10 | `stop-recording` SIGINT after 800 ms with no wait | ends stdin, SIGINT after 1.2 s, SIGKILL at 8 s, awaits close |
| M11 | `find_source()` returned 2 for "finder failed" but callers printed "source not found" | distinct message |
| M12 | no test runner, no tests | vitest + node:test + native shell suite |
| M13 | localStorage/IndexedDB only; no schema version, migration or backup validation | **deferred by request** — excluded from this work |
| M14 | `getStreamCaptureRegion` + `x11grab`; Wayland has no X11 display | **open** — document; PipeWire portal capture is the planned path |
| M15 | audio was WebAudio tracks with no delay in the WebCodecs path, no device-loss recovery and no sync measurement | **partially fixed** — `AudioInputGraph` applies gain/mute/delay and swaps the input while keeping the encoder's track stable; `AudioClockDrift` detects drift. No native mixer/routing/EQ/compression yet |
| M16 | `recv_capture_v2(receiver, &video, NULL, NULL, …)` discards NDI audio | **open** |
| M17 | `sseClients` was unbounded; `res.write` could buffer for a dead peer | **fixed** — `electron/sse-hub.cjs` with per-client bounded queues, type coalescing and replay cache |
| M18 | `MediaRecorder.isTypeSupported('video/webm;codecs=h264')` is false in Chromium, so `copy_video` never engages for WebM | **open** — relabel or implement H.264-in-MP4 relay |
| M19 | compositor used three integer divides per pixel (3.2 fps at 1080p) | **fixed** — SSE2 path (62.7 fps), `--selftest` compares it with the scalar reference |
| M20 | `--pipe` used a blocking write and an unbounded `waitpid` | **fixed** |
| M21 | the inactive Bible panel carried `flex`, which beat Radix's `hidden` attribute, so a hidden panel occupied layout and halved every library pane | **fixed** — `data-[state=inactive]:!hidden` in the Tabs primitive |
| M22 | each slide change ran an entrance animation on the new slide only; the old slide vanished, so "fade" and "dissolve" looked the same and wipe did not exist | **fixed** — `runViewTransition` snapshots both frames; cut/fade/dissolve/wipe/slide/zoom; wipe verified by computed clip-path |
| L1 | `-O3 -Wall -Wextra` with no `-g` | `-O2 -g`, warnings kept |
| L2 | `docs/scene-architecture.md` still describes an unimplemented proposal | **open** |
| L3 | `onHeadersReceived` adds `ACAO: *` to private-IP responses so MJPEG can be drawn to canvas | kept for compatibility; documented; should be removed when cameras send CORS |

---

## 7. Verification performed in this session

| Check | Command | Result |
| --- | --- | --- |
| TypeScript | `npx tsc --noEmit` | pass |
| Unit tests | `npx vitest run` | 320 tests, 41 files, pass |
| OBS protocol tests | `node --test tests/obs-bridge.test.cjs` | 8 tests pass (also under Electron's Node 20) |
| Native build | `make -C native` | no warnings, both binaries |
| Native regression | `bash tests/native-engine.test.sh` | all pass (build, probes, real encode + ffprobe, deadlock, SIGTERM/no orphan) |
| Native supervisor | `bash tests/native-supervisor.test.sh` | normal/record termination, crash, OOM/signal, stalled input, live child after stdin close, queued-media drain, forced SIGKILL/reap; fake encoders |
| Production bundle | `npm run build` | pass (3m40s) |
| Compositor benchmark | `--benchmark 1920 1080 120` | 3.2 → 62.7 fps at 1080p (SSE2), 26 → 496 MB/s |
| Compositor self-test | `--selftest` | SSE2 vs scalar, 24 trials × 4099 px: max channel diff 0 |
| SSE hub | `tests/sse-hub.test.ts` | 9 tests: fan-out, coalescing, byte cap, critical overflow, high-frequency drop, replay, stats |
| OBS service | `tests/obs-service.test.ts` | 22 tests: create-once, no duplicates on reconnect, browser reuse, missing scene, auth failure, push/blackout, failed handshake, pending-state clearing, listener cleanup, reconnect re-provision/replay, configured endpoint, shutdown |
| NDI receiver manager | `tests/ndi-receiver-manager.test.ts` | 13 tests: shared startup/refcounts, quality/source options, pause reuse, idle reaping, live reconfiguration, audio/timeout relay, stop before ready, startup failure, owner release, crash recovery, source-disconnected handling, bounded recovery and shutdown |
| Stream recovery | `tests/stream-recovery.test.ts` | 4 tests: exponential jittered reconnect backoff, adaptive bitrate step-down/hold/up-probe, dropped/keyframe-recovery triggers, floor and failed-reconfigure behavior |
| Scene activation | `tests/scene-activation.test.ts` | 4 tests: visibility filtering, source key exposure, nested scenes/cycles, shared surfaces and release |
| Scene paint cadence | `tests/scene-paint-cadence.test.ts` | 3 tests: static 2 fps refresh, dynamic source/animation cadence, editor cap and hidden-source handling, event-driven MJPEG repaint selection |
| Countdown binding | `tests/countdown-binding.test.ts` | 2 tests: active countdown text resolution, missing fallback, timer/overtime formatting |
| Broadcast diagnostics | `tests/broadcast-diagnostics.test.ts` | 6 tests: session/process IDs, startup/readiness timings, WebCodecs/sender aggregation, drift/AV offset, codec/MIME, failed/successful finalization |
| Renderer lifecycle | `tests/renderer-lifecycle.test.ts` | 4 tests: navigation/reload cleanup, renderer crash cleanup, crash reload budget, destroyed-document cleanup |
| Monitoring store | `tests/stream-status.test.ts` | 2 tests: WebCodecsStats + diagnostics snapshot merge, reset on new broadcast |
| VA-API probe evidence | `ffmpeg … h264_vaapi` old vs new | old exit 218, new exit 0 |
| VA-API encode | native suite, conditional on the probe | h264, 1280×720 |
| Deadlock evidence | wedged encoder + infinite producer | returns in 20 s, `stalled:true`, child reaped |
| Stop finalisation | 22 s cycle, SIGTERM, ffprobe | `Exiting normally`, exit 0, duration 17.669 s |
| Soak | `LP_SOAK_SECONDS=60 LP_SOAK_CYCLES=3 npm run test:soak` | 3 cycles pass, RSS 6.1 → 6.0 MB, fds 5 stable, recordings 44.9 / 45.1 / 47.0 s |
| Audio input graph | `tests/audio-input-graph.test.ts` | 13 tests: wiring, live gain/mute/delay, device loss recovery, fallback device, retry, scene ownership, dispose |
| Audio drift | `tests/audio-clock-drift.test.ts` | 5 tests: zero drift, fast clock, jitter smoothing, reset, origin independence |
| Audio runtime | fake-device CDP check in Electron | mic → gain → delay → destination produces 48 kHz stereo `AudioData`; a source-less destination produces none; a constant-zero source restores frames |
| Media transport | `tests/media-transport.test.ts` | 6 tests: readiness, byte-stream overflow, slow consumer drain/ordering, video keyframe recovery, disconnect, shutdown flush |
| Renderer media sender | `tests/media-transport-sender.test.ts` | 5 tests: one in-flight ordering, WebM overflow, keyframe gating, receiver-dropped recovery, rejection |
| Transport finalization | `tests/broadcast-session.test.ts` | flushes transports before stdin closes, reports finalization failure/stop error as `stream-state: error`, returns media acknowledgement |
| Transitions | CDP in the audience and console | 1.8 s fade captured mid-transition (old frame fading through black); wipe computed `clip-path: inset(0px 97.6% 0px 0px)` at 9.6 %; program take reported `surface=program`, `type=dissolve` |
| Multiview | CDP in the packaged app | full-screen grid rendered 8 scenes with PGM/PVW labels and Take controls |
| Streaming | Native engine to a local ffmpeg RTMP listener; `--test-rtmp` | receiver wrote 8.65 s H.264 1280×720@30 + AAC; YouTube 1935 reachable (455 ms), Facebook 443 reachable (133 ms); authenticated publish not attempted |
| Library tabs layout | `tests/electron-smoke.mjs` | 5/5 tabs: every inactive panel `display:none`, every active panel fills the 752 px body (Ticker/Media/Themes screenshots checked) |
| Renderer isolation | CDP: MJPEG canvas + `<webview>` under `webSecurity:true`/`sandbox:true` | canvas untainted; webview `dom-ready`, `capturePage` present |

Not yet verified on this machine: Windows/macOS builds, real NDI hardware, a
real RTMP ingest server, a two-hour soak. Those are called out as open in
`docs/BUILD_AND_RELEASE.md` and the final report.

---

## 8. Remaining risks and recommended next work

Ordered by production impact:

1. **Long soak on production hardware.** The harness now exists
   (`npm run test:soak`) and passed 3 × 60 s here with flat RSS and descriptors.
   A two-hour 1080p30 run, a 1080p60 frame-pacing run, camera unplug and network
   loss are still the release gate.
2. **NDI audio (M16) and a native audio engine (M15).** The renderer now has a
   resilient audio input graph (device recovery, live gain/mute/delay, clock
   drift monitoring), but audio is still WebAudio rather than a native mixer,
   and there is no routing matrix, EQ, compression or multitrack mixing.
3. **Wayland capture (M14).** `x11grab` fails under a pure Wayland session;
   PipeWire portal capture is the correct path.
4. **GPU compositor.** SSE2 now exceeds real time for one 1080p layer, but many
   layers at 1440p/4K still need a GPU path.
5. **Preview/Program transitions, advanced scene editor, multiview.** Delivered
   in this round; the existing interface was deliberately kept.
6. **Windows/macOS native engine and packaging.** The C engine and NDI
   receiver are Linux-only today; the Windows build streams through the FFmpeg
   paths and must not advertise NDI or native capture.
7. **SQLite persistence** (M13). Explicitly deferred for this work. The current
   localStorage/IndexedDB stores are unchanged, and the migration path is
   described in `docs/ARCHITECTURE.md` §8 for when it is picked up.

---

## 9. Files inspected

`package.json`, `tsconfig.json`, `vite.config.ts`, `tailwind.config.js`,
`README.md`, `docs/*`, `.github/workflows/*`,
`electron/main.cjs`, `native/live_psalms_engine.c`, `native/ndi_receiver.c`,
`native/Makefile`, `native/ndi/include/*` (headers only),
`src/App.tsx`, `src/services/{broadcast,broadcastCompositor,webcodecsStreamer,storage,mediaVault,audioMonitor,importer}.ts`,
`src/scene/*`, `src/components/{SettingsModal,StreamingModal,StreamingStudioModal,BroadcastDock,Header,CenterWorkspace,AudienceOutputWindow,StageDisplayWindow,LedWallOutputWindow,BibleBrowser}.tsx`,
`src/types/*`, `src/utils/*`.

`node_modules`, `dist`, `dist_electron` and generated Bible JSON were excluded
from the audit (build output / data).
