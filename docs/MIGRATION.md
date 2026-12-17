# Migration Guide — Live Psalms 1.0.0 → 1.1.0

This release is a stability and security release. The operator workflow and the
visual design are unchanged, but four behaviours change in ways an operator can
notice. Each section says what changes, why, and what to do.

---

## 1. User data

**Nothing is deleted or rewritten.**

| Store | Key / database | Status |
| --- | --- | --- |
| Settings | `localStorage['live_psalms_app_settings_v1']` | unchanged |
| Service / playlist | existing `live_psalms_*` keys | unchanged |
| Songs, themes, quick pins | existing `live_psalms_*` keys | unchanged |
| Media | IndexedDB `live_psalms_media_vault_v1` / `media_blobs` | unchanged |
| Broadcast studio | `live_psalms_broadcast_studio_v1` | unchanged |
| OBS text files | `<Documents>/LivePsalms-OBS/*.txt` | unchanged |
| OBS connection | **new** `<userData>/obs-connection.json` | created on first successful OBS connect, mode `0600` |

Downgrading to 1.0.0 is safe for data: the old version reads the same keys and
ignores the new OBS file. The security fixes are of course lost on downgrade.

A SQLite migration is **not** part of this release; the plan is in
`docs/ARCHITECTURE.md` §8.

---

## 2. LAN displays and remote control now require a token

**Why:** the old server accepted slide changes from any device on the network
(`0.0.0.0:8080`, no auth, `Access-Control-Allow-Origin: *`). A phone on the
venue Wi-Fi could take over the projector.

**What changes:**

- `GET /api/events`, `GET /api/obs/state`, `POST /api/broadcast` and the OBS
  endpoints return `401` without a valid token (and `403` when the token's role
  is too low).
- Display and remote-control URLs contain `?token=…`.
- Tokens are 256-bit, expire after 24 hours, and **rotate every time the app
  starts**. There is no unauthenticated fallback.
- Roles: `monitor` (read-only display), `operator` (can change slides),
  `admin`.

**What to do:**

1. Open **Settings → OBS and network**.
2. Copy the **Audience / Stage / LED wall** links to the display devices.
3. If you use a remote-control client, give it the **operator token**. The
   built-in display pages are read-only; there is no built-in phone controller
   in this release.
4. If a link leaked, press **Regenerate links**; every outstanding link stops
   working immediately.

Old bookmarks without a token will show the app shell and an explanatory `401`
for its data requests. Replace them with the current links.

The OBS browser-source URL is updated automatically when the OBS service
connects; it includes a display token.

---

## 3. OBS Studio integration

**Why:** there were three competing OBS clients. The server-side one had no
authentication, never validated responses and created duplicate sources on
every connect; the packaged app served none of its HTTP endpoints.

**What changes:**

- One connection, owned by the Electron main process, with OBS v5
  challenge/response authentication, request validation and exponential
  backoff reconnection.
- The password is stored server-side in `<userData>/obs-connection.json` with
  mode `0600`. It is no longer read from `localStorage` on every sync.
- Sources `LivePsalms_Title`, `LivePsalms_Slide` and `LivePsalms_Ticker` are
  created **once** if missing, hidden by default. Existing sources with those
  names are reused, not duplicated.
- An existing browser source is reused for the transparent overlay instead of
  creating `Browser 2` unconditionally.
- Text files in `<Documents>/LivePsalms-OBS/` are still written on every slide
  change, so "Read from file" sources keep working unchanged.

**What to do:**

- If OBS has authentication enabled (the default in recent versions), enter the
  password once in Settings → OBS. The error message now says explicitly when a
  password is required.
- If you previously created the three text sources manually, keep them: they
  are reused by name.

---

## 4. Streaming behaviour

| Before | After |
| --- | --- |
| Selected resolution was passed to the engine but ignored (`(void)res;`), so the output could be the source size | The native engine applies `scale`/`pad` to the chosen geometry and reports `resolutionApplied` |
| Frame rate was a hint | `fps` is validated (1–120) and enforced by the filter and `-r` |
| Bitrate silently clamped to 4500 when below 500 | Settings are validated; an invalid value returns an error and starts nothing |
| `auto` encoder picked the first of NVENC/QSV/VAAPI/AMF without a reliable check | `auto` probes each candidate with a real encode, with a timeout, and reports the reason |
| VA-API could never be selected (probe lacked a device and `hwupload`) | VA-API is probed correctly; on this machine it is detected as available |
| “Direct copy” was offered for WebM, although H.264-in-WebM is not a valid MediaRecorder combination | Still present, but it cannot rescale; the UI/engine reports `copyVideo: true` and does not claim the resolution was applied |

If a stream used to work only because the encoder rescaled implicitly, set the
desired resolution explicitly; the output will now match it (with padding for a
different aspect ratio).

### WebCodecs

The renderer now drops frames when the encoder queue is deep instead of growing
memory, flushes on stop, and timestamps frames on a fixed CFR grid. A restart
creates a new session; an old timer cannot write into it.

Encoded H.264/AAC packets go through an acknowledged bounded transport and
carry their WebCodecs presentation timestamps through IPC. Video timestamps
are preserved relative to a common session origin; audio timestamps are
mapped through the measured audio-clock drift and re-anchored after a
discontinuity. Main muxes both into one timestamped MPEG-TS stream for
FFmpeg's stdin instead of feeding two timestamp-less raw TCP sockets. FFmpeg
copies the WebCodecs H.264 (so the selected encoder and bitrate setting are
the ones actually used), re-encodes audio through
`aresample=async=1[,adelay]`, and applies the configured sync offset there
once. The renderer capture graph no longer applies a second audio delay.

The renderer keeps one IPC packet in flight per lane and waits for Node
`write()`/`drain` acknowledgement in main. If video transport congestion loses
packets, the transport enters awaiting-keyframe state, asks the encoder for a
keyframe, and drops non-key frames until the next IDR is accepted. Dropped
video frames and recovered encoders also request a keyframe. `setBitrate`
validates the change with `VideoEncoder.isConfigSupported` against the actual
resolved configuration before reconfiguring. Encoder errors are routed to
`BroadcastManager`: transient video/audio failures are recreated up to three
times per 30 s, and an unrecoverable failure stops the entire session so the
normal broadcast reconnect loop can restart it.

### Recording

- Stop waits for the container trailer (up to ~8 s) instead of killing the
  encoder after 800 ms, so the file is finalised.
- If the encoder falls more than 16 MiB behind, the recording stops with an
  error instead of silently dropping media.
- The engine's stdout is now drained; a long recording no longer risks blocking
  on telemetry.
- Stop waits for MediaRecorder's final chunks to be acknowledged and for the
  recording transport to flush before asking main to finalise the file; the
  stop response includes the transport finalization statistics.

### Native FFmpeg supervision

- Expected stop (producer EOF or SIGTERM/SIGINT) now stops new input, drains
  the bounded relay, closes FFmpeg stdin to send EOF, and waits for FFmpeg to
  exit. SIGINT then SIGKILL are delivered to the child's process group.
- Startup, input-drain and process-exit watchdogs are independent. Continued
  FFmpeg logging no longer masks a stalled relay or extends the exit watchdog.
- Exit classification separates expected shutdown from crashes: unexpected
  signals and nonzero exits (except FFmpeg's conventional 255 after the
  supervisor's SIGINT) are errors. Forced SIGKILL is reported with
  `forced:true` and an error state; state events carry exit code, signal,
  shutdown reason and watchdog flags.
- Electron's native-engine shutdown windows are now above the supervisor's
  worst-case shutdown sequence, so Electron does not escalate while FFmpeg is
  still draining/finalising.

---

## 4a. Audio behaviour

- The **Sync offset** setting now applies to the WebCodecs encoder as well as
  the native engine. Before, only the native path honoured it, so the same
  setting could appear to do nothing depending on the selected engine.
- If a USB interface or microphone is unplugged while streaming, the audio
  input is reacquired automatically (0.5 s, 1 s, 2 s, then every 5 s) and the
  stream keeps running. This applies to both the WebCodecs encoder and the
  MediaRecorder/native-engine path. The log reports the loss and the recovery.
  If the saved device is gone, the system default input is used.
- If no input is available when a stream starts, the stream starts with silence
  and recovers when a device appears; it no longer waits forever or refuses to
  start.
- The audio meter rebuilds after a device change instead of staying flat.
- A warning is logged when the audio clock drifts more than 150 ms relative to
  video over time. The WebCodecs path now automatically resamples audio with
  `aresample=async=1` to keep the common timestamp timeline; the native path
  uses the same filter in its audio encoder settings.

No stored data changes.

## 4b. Production tools

- **Transitions.** A **Wipe** option is now available next to Cut, Fade,
  Dissolve, Slide and Zoom in the footer and Settings. Fade now goes through
  black and Dissolve is a true crossfade, because both frames are captured
  rather than only animating the incoming slide. Durations are clamped to
  50–5000 ms. A Take animates the operator Program monitor as well as the
  audience output; other slides (keyboard next/previous) still use the selected
  transition on the audience output.
- **Scene editor.** Ctrl+C / Ctrl+X / Ctrl+V copy, cut and paste an element;
  the toolbar also has Copy/Paste. Elements snap to the canvas and to sibling
  edges/centres, and the Properties panel has align-left/center/right/top/
  middle/bottom plus 16:9, 9:16, 1:1 and 4:3 canvas presets. Locked elements can
  no longer be dragged, resized, rotated or nudged (unlock to edit).
- **Multiview.** A **Multiview** button beside Slides/Scenes opens a full-screen
  grid of every scene. Click previews, double-click (or Take) broadcasts,
  PGM/PVW are marked, and cameras are live only on the PGM/PVW tiles. Escape
  closes it.
- **IPC delivery.** Output windows now receive broadcast commands and stream
  telemetry over the preload IPC channel as well as localStorage/
  BroadcastChannel. No configuration changes; if you had a custom client relying
  on the old no-op IPC path, it will now see messages.

## 5. Native engine protocol

`live_psalms_engine --status` now reports `version: 2.1.0` and
`protocolVersion: 1`. The CLI is backward compatible with the previous
arguments; new JSON fields may appear, and consumers must ignore unknown
fields. `--probe-encoder <ffmpeg> <name>` is new.

`--detect-encoders` still returns an `encoders` array of available names (so
old readers keep working) and adds `encoderDetails`, `ffmpeg` and `supported`.

---

## 6. Verification after upgrading

1. Launch the app; confirm the main window renders (no blank window).
2. Settings → OBS and network: copy a display link, open it on another device,
   confirm the current slide appears.
3. Press **Regenerate links**; confirm the old tab stops updating within a few
   seconds and the new link works.
4. From a remote-control link, send one slide change.
5. Start a 720p25 stream to a test destination; confirm the log shows
   `config … width:1280, height:720, fps:25` and ffprobe (or YouTube Studio)
   agrees.
6. Start and stop a recording; confirm the file plays to the end.
7. If OBS is used: connect, confirm the three sources exist once, then restart
   the app and confirm no duplicates were created.
