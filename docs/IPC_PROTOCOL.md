# Live Psalms — IPC and Control Protocol

This document specifies every boundary in the running system:

1. renderer ↔ Electron main (contextBridge IPC)
2. Electron main ↔ native engine / NDI / FFmpeg (process pipes)
3. Electron main ↔ LAN clients (HTTP + SSE)
4. Electron main ↔ OBS Studio (WebSocket v5)
5. the planned engine control socket (Stage 2), with a compatibility plan

Anything marked **planned** is not implemented; do not build against it.

---

## 1. Renderer ↔ Electron main

### 1.1 Transport

The renderer is sandboxed (`contextIsolation: true`, `nodeIntegration: false`).
The only surface is `window.livePsalms.ipc`, exposed by
`electron/preload.cjs`:

```ts
interface ElectronIpc {
  send(channel: string, ...args: unknown[]): void;
  invoke<T>(channel: string, ...args: unknown[]): Promise<T>;
  on(channel: string, listener: (...args: unknown[]) => void): void;
  removeListener(channel: string, listener: (...args: unknown[]) => void): void;
}
```

Rules:

- Only the channels listed below exist. A call to any other channel throws
  (`send`) or rejects (`invoke`) inside the preload.
- Main validates the sender frame for every handler (`registerHandle` /
  `registerOn`); a message from a navigated page or a `<webview>` is ignored.
- Payloads are structured-cloned. Binary media is `Uint8Array`.
- There is no generic `execute(command)` channel and there never should be.

### 1.2 Fire-and-forget (renderer → main)

| Channel | Payload | Notes |
| --- | --- | --- |
| `broadcast-payload` | `BroadcastPayload` | relayed to every window and SSE client |
| `streaming-state` | `boolean` | arms the "stream is live, close?" guard |
| `open-audience-window` | `{ displayId?: string }` | creates or repositions the window |
| `open-stage-window` | `{ displayId?: string }` | |
| `open-led-window` | `{ displayId?: string }` | |
| `close-audience-window` / `close-stage-window` / `close-led-window` | — | |
| `move-output-window` | `{ outputType: 'audience'\|'stage'\|'led', displayId }` | |
| `write-obs-files` | `{ title, content, subtitle, ticker, isBlack?, isClear? }` | Read-from-file sources |
| `stream-data` | `Uint8Array` (WebM chunk) | legacy compatibility; active path uses invoke |
| `stream-video-chunk` | `Uint8Array`, `boolean` (keyframe), optional timing | legacy compatibility; active path uses invoke with timing |
| `stream-audio-chunk` | `Uint8Array`, optional timing | legacy compatibility; active path uses invoke with timing |
| `recording-data` | `Uint8Array` (WebM chunk) | legacy compatibility; active path uses invoke |
| `broadcast-diagnostics-report` | `{ kind: 'stream'\|'recording', webcodecs?: WebCodecsStats, transports?: Record<string, MediaTransportSenderStats>, mimeType?, codec?, audioCodec?, engine? }` | renderer-side telemetry for the active owner's session |
| `mjpeg-stop` | `{ key: string }` | releases this renderer's reference; the last owner stops the native MJPEG bridge or NDI receiver |
| `ndi-reconfigure` | `{ options: NdiReceiverOptions }` | restarts active NDI receivers with new settings; unchanged receivers stay running |

### 1.3 Request/response (renderer → main → renderer)

| Channel | Request | Response |
| --- | --- | --- |
| `get-connected-displays` | — | `DisplayInfo[]` |
| `get-network-ip` | — | `string[]` |
| `get-network-port` | — | `number` |
| `get-pairing-info` | — | `{ baseUrl, port, expiresAt, displays:{audience,stage,led}, remoteControl }` |
| `regenerate-pairing-tokens` | — | same shape, new tokens |
| `get-window-status` | — | `{ audience: boolean, stage: boolean, led: boolean }` |
| `get-obs-output-dir` | — | `string` |
| `get-obs-status` | — | `{ connected, state, error?, url }` |
| `obs-connect` | `{ url?, password? }` | `{ connected, error? }`; omitted URL uses the configured endpoint |
| `obs-disconnect` | — | `{ connected: false }` |
| `obs-set-enabled` | `boolean` | `{ connected, enabled, state, error?, url }` |
| `obs-sync` | `{ title, content, subtitle, ticker, isBlack, isClear }` | `{ ok, obsConnected, error? }` |
| `check-ffmpeg` | — | `{ found, path?, version? }` |
| `browse-ffmpeg` | — | `{ path? }` (native dialog) |
| `browse-lut` | — | `{ path? }` |
| `get-desktop-sources` | `'screen' \| 'window'` | capture source list |
| `get-native-media-devices` | — | `{ video: [], audio: [] }` |
| `get-native-engine-status` | — | `{ available, version, cores, capabilities, … }` |
| `detect-encoders` | — | `string[]` (available names, native first, ffmpeg fallback) |
| `probe-encoder` | `{ encoder }` | `{ encoder, available, hardware, reason }` |
| `benchmark-native-engine` | `{ width, height, frames }` | RGBA compositor benchmark |
| `test-stream-target` / `test-rtmp-connection` | `{ url }` | `{ success, message?, error? }` |
| `start-stream` | see below | `{ success, engine?, error?, port?, mode? }` |
| `stream-data` | `Uint8Array` (WebM chunk) | `{ accepted, sequence }` or a transport error |
| `stream-video-chunk` | `Uint8Array`, `boolean` (keyframe), `{ timestampUs, durationUs }` (WebCodecs timing) | `{ accepted, bytes?, dropped?, needKeyframe? }` or a transport error |
| `stream-audio-chunk` | `Uint8Array` (AAC ADTS), `{ timestampUs, durationUs }` (WebCodecs timing) | `{ accepted, bytes? }` or a transport error |
| `recording-data` | `Uint8Array` (WebM chunk) | `{ accepted, sequence }` or a transport error |
| `stop-stream` | `{ error?: string }` | `{ success, error?, media? }` (awaits transport flush and process exit) |
| `start-recording` | `{ recordingDir?, format?, resolution, fps, bitrate, audioBitrate }` | `{ success, filePath?, engine?, error? }` |
| `stop-recording` | `{ error?: string }` | `{ success, error?, media? }` (awaits transport flush and finalisation) |
| `get-default-recording-dir` | — | `string` |
| `get-system-stats` | — | `{ rssMb, usedMemPct, load1m, cpuCount }` |
| `get-broadcast-diagnostics` | — | recent diagnostics records (bounded, newest first) |
| `ndi-list-sources` | — | `{ ok, available, sources: [{name,url}], error? }` |
| `mjpeg-start` | `{ urls, key, options?: { quality, fps, maxWidth, ...NDI settings } }` | `{ native, engine, streamUrl, error? }`; NDI options become native receiver arguments |

`start-stream` payload:

```json
{
  "rtmpUrl": "rtmps://a.rtmp.youtube.com/live2/KEY",
  "resolution": "1920x1080",
  "fps": 30,
  "bitrate": 6000,
  "mode": "native-c | scene | webcodecs | undefined",
  "encoder": "libx264",
  "hardwareEncoder": "auto | h264_nvenc | h264_qsv | h264_vaapi | h264_amf | libx264",
  "codec": "vp8 | vp9 | h264",
  "reencode": false,
  "lut": "/path/to/look.cube",
  "audio": { "source": "device|program|silent", "device": "name", "gain": 1, "muted": false, "delayMs": 0, "hasAudio": true }
}
```

Validation happens before any process starts. `resolution` must parse as
`WxH` within 320×180…7680×4320 (even dimensions), `fps` 1–120, `bitrate`
400–80000 kbps; otherwise the promise resolves with `{ success: false, error }`
and no child process is created.

Media is sent with one `invoke` per lane (WebM, video, audio, recording) and
never more than one packet in flight. Main acknowledges after the bounded
transport has written the packet and observed Node.js `drain` when required;
this is the renderer's backpressure. WebM/audio overflow rejects the promise
and stops with an explicit error. Video congestion returns
`{ dropped: true, needKeyframe: true }` until the next accepted keyframe.
For WebCodecs, both video and audio carry the encoder presentation timing in
microseconds on the `MediaClock` session origin. Main wraps them in MPEG-TS
(PTS/PCR) and writes one timestamped stream to ffmpeg's stdin; `start-stream`
returns once that stdin transport is attached. It no longer waits for raw
H.264/AAC TCP sockets. `audio.delayMs` is sent to main and applied by FFmpeg's
`aresample=async=1,adelay=...` chain; the renderer capture graph uses a zero
delay to avoid doubling it.

### 1.4 Main → renderer events

| Channel | Payload |
| --- | --- |
| `broadcast-payload` | `BroadcastPayload` (slide, theme, countdown, lower third, media, stage, alerts) |
| `displays-changed` | `DisplayInfo[]` |
| `stream-state` | `{ state: 'connecting'\|'live'\|'ended'\|'error', error?, engine?, code? }` |
| `stream-stats` | `{ frames, fps, bitrateKbps, dropped, speed, timeSeconds, diagnostics?: BroadcastDiagnosticsSnapshot }` (renderer also stores `webcodecs?: WebCodecsStats` from `onStats`) |
| `stream-log` | `string` |
| `stream-ended` | — |
| `recording-ended` | `{ filePath, code?, error?, success: boolean }`; `success` is false whenever `error` is present |
| `ndi-receiver-state` | `{ key, source, state: 'recovering'\|'error'\|'ready'\|'timeout'\|'audio', error?, attempt?, maxAttempts?, streamUrl?, recovered?, timeoutResumed?, sampleRate?, channels?, samples?, timestamp?, timecode?, pcm? }` |

`ndi-receiver-state` is sent to renderer windows for NDI lifecycle changes.
`recovering` carries the failed attempt and budget; `error` means the budget was
exhausted; `ready` with `recovered:true` carries the new loopback stream URL.
The `mjpeg-start` success response is the initial ready notification. `timeout`
means no video arrived for three seconds with clear-after-3s selected; a later
`ready` event with `timeoutResumed:true` announces that video resumed. Audio
events carry base64 stereo float32 PCM and are delivered only to owner windows.

`BroadcastDiagnosticsSnapshot` includes `sessionId`, `kind`, owner/renderer and
encoder `processIds`, `createdAt`/`startedAt`/`firstLiveAt` with `startupMs` and
`readinessMs`, `codec`/`audioCodec`/`mimeType`, encoder queue sizes
(video + audio), `droppedFrames`/`droppedAudioFrames`/`droppedPackets`/
`droppedBytes`, transport queue/outstanding bytes and acknowledgement latency
(last/average/max/samples), audio drift (`audioDriftMs`, peak, rate,
discontinuities), `avSyncOffsetMs`/`avSyncPeakOffsetMs`, bounded
`ffmpegErrors`, and `recordingFinalization` (`status`, `success`, `filePath`,
`error`, `code`, times). `stream-stats` is enriched on every emit by the main
registry wrapper; `broadcast-diagnostics-report` updates it from the renderer
and triggers a fresh enriched `stream-stats` snapshot for streams.

---

## 2. Main ↔ native engine

### 2.1 Commands

The engine is a CLI; main spawns it with `argv` (never a shell) and talks
binary on stdin, JSON lines on stdout.

```
live_psalms_engine --status
live_psalms_engine --version
live_psalms_engine --list-devices
live_psalms_engine --detect-encoders <ffmpeg_path>
live_psalms_engine --probe-encoder <ffmpeg_path> <encoder>
live_psalms_engine --test-rtmp <url>
live_psalms_engine --stream-scene <ffmpeg> <dest> <WxH> <fps> <kbps> <encoder> <copy 0|1> <audio_delay_ms> [lut]
live_psalms_engine --record <ffmpeg> <file> <WxH> <fps> <kbps> <audio_kbps> <ext>
live_psalms_engine --mjpeg-http <url>…
live_psalms_engine --mjpeg-proxy <url>
live_psalms_engine --pipe <W> <H> <fps> <target> <kbps> <format>
live_psalms_engine --benchmark <W> <H> <frames>
```

### 2.2 stdout JSONL events

Every line is a complete JSON object. Unknown fields must be ignored by
consumers; unknown `event` values must be ignored (forward compatibility).

| Event | Fields | Meaning |
| --- | --- | --- |
| `config` | `engine, version, encoder, encoderRequested, fallbackReason, width, height, fps, bitrateKbps, copyVideo, resolutionApplied, audioDelayMs, filter` | what was actually started |
| `state` | `state: connecting\|live\|ended\|error, pid?, code?, signal?, signaled?, exited?, error?, startupFailed?, stalled?, reaped?, forced?, shutdownExpected?, shutdownReason?, drainTimeout?, relayLost?, exitWatchdog?, bytesFromProducer?, bytesToEncoder?` | lifecycle |
| `stats` | `frames, fps, bitrateKbps, dropped, speed, timeSeconds, source?` | every ~0.5 s while encoding |
| `log` | `message` | FFmpeg/engine diagnostics |
| `ready` | `url, source` (NDI) | NDI receive started |
| `video` | `width, height, fourcc` (NDI) | NDI format change |

`state:"live"` means the muxer is accepting and producing frames; it is not
emitted merely because the process started.

### 2.3 Shutdown contract

- Closing the engine's stdin or sending SIGTERM/SIGINT is an expected shutdown:
  the engine stops reading new input, drains its bounded relay to FFmpeg, closes
  FFmpeg stdin gracefully (EOF), and waits for FFmpeg to exit.
- Independent watchdogs: startup (no bytes reach FFmpeg for 20 s), input drain
  (8 s window during expected shutdown), and process exit (8 s after stdin
  closes). Escalation is SIGINT to the child process group, 2.5 s, SIGKILL, 2 s,
  then a bounded final reap.
- Any signal other than the SIGINT/SIGKILL the supervisor sent, or any exit code
  other than 0/255 after its SIGINT, is reported as an error. Forced SIGKILL is
  reported with `forced:true` and an error state.
- Electron's native-engine stop windows are 25 s (EOF), 25 s (terminate) and
  3 s (kill), exceeding the native supervisor's worst-case sequence.

---

## 3. LAN clients (HTTP + SSE)

Base URL: `http://<host-ip>:<port>` (default port 8080, candidates 8080–8090).
Token: `X-LP-Token` header, or `?token=` for `EventSource`.

### 3.1 Authentication

| Role | Read events/state | Change slides | Configure |
| --- | --- | --- | --- |
| `monitor` | yes | no | no |
| `operator` | yes | yes | no |
| `admin` | yes | yes | yes |

- 256-bit random tokens, constant-time-equivalent lookup, 24 h TTL, rotated on
  app start and by `regenerate-pairing-tokens`.
- Per-IP rate limit: 120 API requests/min, 60 control requests/min.
- Missing/invalid token → `401`; valid but insufficient role → `403`.

### 3.2 Endpoints

| Method + path | Role | Notes |
| --- | --- | --- |
| `GET /` and static assets | none | app shell only; confined to `dist/` |
| `GET /api/events` | monitor | SSE; replays cached state on connect, keepalive every 15 s |
| `POST /api/broadcast` | operator | body ≤ 512 KiB, `type` must be in the allowlist |
| `GET /api/obs/state` | monitor | last slide as JSON (Read-from-file parity) |
| `GET /api/obs/info` | monitor | `{ obsOutputDir, networkIps, obsConnected, obsState, obsError }` |
| `POST /api/obs/connect` | operator | `{ url, password }` |
| `POST /api/obs/disconnect` | operator | |
| `POST /api/obs/sync` | operator | writes OBS text files and pushes over WebSocket |

SSE frame:

```
data: {"type":"LIVE_SLIDE_CHANGE","liveSlide":{…},"_msgId":"…"}\n\n
```

`type` values and their required role live in
`electron/local-auth.cjs` (`BROADCAST_MESSAGE_ROLES`). Adding a message type
without adding it there is rejected by design.

### 3.3 Errors

```json
{ "ok": false, "error": "Missing or expired display token. …" }
```

| Status | Cause |
| --- | --- |
| 400 | invalid JSON, unknown message type |
| 401 | missing/invalid/expired token |
| 403 | token lacks the role for this command |
| 413 | body over the limit |
| 429 | rate limit exceeded |
| 503 | OBS bridge unavailable |

---

## 4. Main ↔ OBS Studio

`electron/obs-bridge.cjs` implements OBS WebSocket v5 over a minimal RFC 6455
client (no npm dependency; Electron's Node 20 has no reliable global
WebSocket).

- Hello (op 0) → Identify (op 1) with
  `authentication = base64(sha256(base64(sha256(password + salt)) + challenge))`.
- Requests (op 6) carry a unique `requestId`; responses (op 7) are matched and
  validated (`requestStatus.result`). Non-zero results reject with the OBS code
  and comment; every request has a timeout (default 5 s).
- Reconnect: 1 s, 2 s, 4 s … capped at 30 s, jittered, stopped by an explicit
  disconnect. Missing-password and invalid-URL errors do not retry.
- Provisioning uses `GetInputList` before `CreateInput` (no duplicates) and
  reuses an existing browser source for the overlay.
- `ObsService` removes the previous bridge's `state`/`error`/`log` listeners
  before attaching a new bridge; `disconnect()` also invalidates a pending
  connect and clears its promise.  A bridge auto-reconnect (`state: connected`)
  re-runs provisioning and replays the last `push()` payload.
- The startup probe, main IPC defaults and Vite dev middleware use
  `ObsService.url` (the saved configured `ws://` or `wss://` endpoint), not a
  hard-coded loopback address.
- Connection settings are stored in `<userData>/obs-connection.json` with mode
  `0600`; the dev server uses `~/.live-psalms/obs-connection-dev.json`.

---

## 5. Planned: native engine control socket (Stage 2)

Today the engine's lifetime is tied to its parent's pipes. The target is a
versioned control socket so the engine can outlive a renderer reload and accept
commands from a supervisor:

- Linux/macOS: Unix domain socket at `$XDG_RUNTIME_DIR/live-psalms/engine.sock`
  (mode 0600, `SO_PEERCRED` check).
- Windows: named pipe `\\.\pipe\live-psalms-engine-<user>`.

Envelope:

```json
{ "id": "command-001", "protocol": 1, "command": "START_STREAM",
  "timestamp": "2026-12-05T14:00:00.000Z",
  "payload": { "resolution": "1920x1080", "fps": 30, "bitrate": 6000, "encoder": "auto" } }
```

Response:

```json
{ "id": "command-001", "status": "ok", "payload": { "encoder": "h264_vaapi", "width": 1920 } }
{ "id": "command-001", "status": "error", "error": { "code": "ENCODER_UNAVAILABLE", "message": "…" } }
```

Events (unsolicited):

```json
{ "event": "STREAM_STARTED", "seq": 42, "timestamp": "…", "payload": { … } }
```

Commands: `CREATE_SCENE`, `UPDATE_SCENE`, `DELETE_SCENE`, `ADD_SOURCE`,
`REMOVE_SOURCE`, `UPDATE_SOURCE`, `SWITCH_SCENE`, `START_STREAM`,
`STOP_STREAM`, `START_RECORDING`, `STOP_RECORDING`, `SET_AUDIO_VOLUME`,
`SET_AUDIO_MUTE`, `GET_ENGINE_STATUS`, `GET_ENCODER_CAPABILITIES`,
`GET_CONNECTED_DEVICES`, `SUBSCRIBE`.

Events: `ENGINE_READY`, `ENGINE_ERROR`, `SCENE_UPDATED`, `SCENE_SWITCHED`,
`STREAM_STARTED`, `STREAM_STOPPED`, `STREAM_ERROR`, `RECORDING_STARTED`,
`RECORDING_COMPLETED`, `ENCODER_STATS`, `DEVICE_CONNECTED`,
`DEVICE_DISCONNECTED`, `AUDIO_LEVEL_CHANGED`.

Versioning and compatibility:

- `protocol` is an integer; unknown commands return `UNSUPPORTED_COMMAND`
  rather than being ignored.
- Adding fields is backward compatible; changing meaning requires a new
  command name or a protocol bump.
- The renderer never connects to this socket directly; only the Electron main
  process does, and it exposes named IPC verbs (the tables in §1).
- The existing CLI and JSONL events remain supported during the transition, so
  a mixed deployment keeps working.
